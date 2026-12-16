use std::cmp::min;
use std::collections::{HashMap, VecDeque};
use std::mem::DropGuard;
use std::ops::{Deref, Range};
use std::path::{Path, PathBuf};
use std::{fs, io};

use arrayvec::ArrayVec;
use jiff::Timestamp;
use module::Merge;
use module::types::{Ordered, Overridable};
use rusqlite::{Connection, OptionalExtension, Rows, Statement};
use serde::Deserialize;

use crate::btrfs::Btrfs;
use crate::util::*;
use crate::volume::error::OpenError;

mod migrations;

///////////////////////////////////////////////////////////////////////////////

pub mod error;
pub use self::error::{SnapshotError, VolumeError};

pub mod snapshot;
pub use self::snapshot::Snapshot;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Volume {
    name: String,
    path: PathBuf,
    remotes: Vec<String>,
    attributes: HashMap<String, String>,
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Deserialize, Merge)]
#[serde(rename_all = "kebab-case")]
pub struct Config {
    pub name: Option<Overridable<String>>,
    pub path: Option<Overridable<PathBuf>>,
    pub remotes: Option<Overridable<Ordered<Vec<String>>>>,
    pub attributes: Option<Overridable<HashMap<String, Overridable<String>>>>,
}

impl TryFrom<(String, Config)> for Volume {
    type Error = anyhow::Error;

    fn try_from((name, x): (String, Config)) -> Result<Self, Self::Error> {
        use anyhow::Context;

        let name = escape_path(
            x.name
                .as_ref()
                .map(Overridable::as_ref)
                .unwrap_or(&name)
                .as_bytes(),
        )
        .to_string();

        try2!({
            Result::<Self, Self::Error>::Ok(Self {
                name: name.clone(),

                path: x
                    .path
                    .map(Overridable::into_value)
                    .context("missing 'path'")?,

                remotes: x
                    .remotes
                    .map(Overridable::into_value)
                    .map(Ordered::into_value)
                    .context("missing 'remotes'")?,

                attributes: x
                    .attributes
                    .map(Overridable::into_value)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(k, v)| (k, v.into_value()))
                    .collect(),
            })
        })
        .with_context(|| format!("volume '{name}'"))
    }
}

///////////////////////////////////////////////////////////////////////////////

impl Volume {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn remotes(&self) -> &[String] {
        &self.remotes
    }

    pub fn attributes(&self) -> &HashMap<String, String> {
        &self.attributes
    }
}

///////////////////////////////////////////////////////////////////////////////

impl Volume {
    pub fn open(&self) -> Result<OpenVolume<'_>, OpenError> {
        let base_dir = self.path().join(".b2");
        io_ok_if(
            io::ErrorKind::AlreadyExists,
            Btrfs::default().subvolume(&base_dir).create().finish(),
        )
        .map_err(VolumeError::filesystem)
        .map_err(OpenError::Volume)?;

        let snapshots_dir = base_dir.join("snapshots");
        io_ok_if(io::ErrorKind::AlreadyExists, fs::create_dir(&snapshots_dir))
            .map_err(VolumeError::filesystem)
            .map_err(OpenError::Volume)?;

        let Some(lock) = Lockfile::try_exclusive(base_dir.join(".lock"))
            .map_err(VolumeError::filesystem)
            .map_err(OpenError::Volume)?
        else {
            return Err(OpenError::Locked);
        };

        let db = Connection::open_with_flags(
            base_dir.join("volume.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                | rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(VolumeError::database)
        .map_err(OpenError::Volume)?;

        db_migrate(&db, migrations::MIGRATIONS)
            .map_err(VolumeError::database)
            .map_err(OpenError::Volume)?;

        Ok(OpenVolume {
            volume: self,
            lock,
            db,
        })
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct OpenVolume<'a> {
    volume: &'a Volume,
    lock: Lockfile,
    db: Connection,
}

impl Deref for OpenVolume<'_> {
    type Target = Volume;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.volume
    }
}

///////////////////////////////////////////////////////////////////////////////

impl OpenVolume<'_> {
    pub fn snapshot(&mut self, level: snapshot::Level) -> Result<Snapshot<'_>, SnapshotError> {
        use snapshot::*;

        let last_level: Option<Level> = self
            .db
            .query_one(
                "SELECT level FROM snapshots WHERE state = ?1 ORDER BY ts DESC LIMIT 1",
                [State::Secured],
                |row| row.get(0),
            )
            .optional()
            .map_err(VolumeError::database)
            .map_err(SnapshotError::Volume)?;

        let new_level = match last_level {
            Some(last_level) => min(last_level.succ(), level),
            None => Level::root(),
        };

        if new_level != level {
            return Err(SnapshotError::Promote(new_level));
        }

        let parent: Option<i64> = if level > Level::root() {
            self
            .db
            .query_one(
                "SELECT id FROM snapshots WHERE state = ?1 AND level = ?2 ORDER BY ts DESC LIMIT 1",
                (State::Secured, level.pred()),
                |row| row.get(0),
            )
            .optional().map_err(VolumeError::database)
            .map_err(SnapshotError::Volume)?
        } else {
            None
        };

        self.db
            .execute(
                "INSERT INTO snapshots (level, state, parent) VALUES (?1, ?2, ?3)",
                (level, State::New, parent),
            )
            .map_err(VolumeError::database)
            .map_err(SnapshotError::Volume)?;

        let id = self.db.last_insert_rowid();

        let fail_guard = DropGuard::new((), |()| {
            let _ = self.db.execute(
                "UPDATE snapshots SET state = ?2 WHERE id = ?1",
                (id, State::Failed),
            );
        });

        let (ts,): (String,) = self
            .db
            .query_one("SELECT ts FROM snapshots WHERE id = ?1", [id], |row| {
                Ok((row.get_unwrap(0),))
            })
            .map_err(VolumeError::database)
            .map_err(SnapshotError::Volume)?;

        let mut snapshot = Snapshot::from_row((id, level, ts, State::New, parent), self);

        Btrfs::default()
            .subvolume(self.path())
            .snapshot(snapshot.path())
            .read_only(true)
            .finish()
            .map_err(VolumeError::filesystem)
            .map_err(SnapshotError::Volume)?;

        self.db
            .execute(
                "UPDATE snapshots SET state = ?2 WHERE id = ?1",
                (id, State::Taken),
            )
            .map_err(VolumeError::database)
            .map_err(SnapshotError::Volume)?;

        snapshot.meta.state = State::Taken;
        DropGuard::dismiss(fail_guard);
        Ok(snapshot)
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Default, Clone)]
pub enum Selector {
    #[default]
    All,
    Time(Range<Timestamp>),
}

impl OpenVolume<'_> {
    pub fn snapshots(&self, selector: Selector) -> Result<Snapshots<'_>, VolumeError> {
        let sql_query = format!(
            "SELECT * FROM snapshots WHERE id > :last_id AND {} ORDER BY id LIMIT :limit",
            match selector {
                Selector::All => "1 = 1",
                Selector::Time(_) => ":start <= ts AND ts < :end",
            }
        );

        let stmt = self.db.prepare(&sql_query).map_err(VolumeError::database)?;

        Ok(Snapshots {
            volume: self,
            stmt,
            selector,
            last_id: 0,
            buf: VecDeque::new(),
            done: false,
        })
    }
}

#[derive(Debug)]
pub struct Snapshots<'a> {
    volume: &'a OpenVolume<'a>,
    stmt: Statement<'a>,
    selector: Selector,
    last_id: i64,
    buf: VecDeque<snapshot::MetadataRow>,
    done: bool,
}

impl<'a> Iterator for Snapshots<'a> {
    type Item = Result<Snapshot<'a>, VolumeError>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Err(e) = self.fill_buf() {
            return Some(Err(e));
        }

        self.buf
            .pop_front()
            .map(|row| Ok(Snapshot::from_row(row, self.volume)))
    }
}

impl Snapshots<'_> {
    fn fill_buf(&mut self) -> Result<(), VolumeError> {
        if !self.buf.is_empty() || self.done {
            return Ok(());
        }

        use rusqlite::types::Value;

        let mut params: ArrayVec<(&str, Value), 4> = ArrayVec::new();
        params.push((":last_id", Value::Integer(self.last_id)));
        params.push((":limit", Value::Integer(256)));

        match self.selector {
            Selector::All => {}
            Selector::Time(ref range) => {
                params.push((":start", Value::Text(range.start.to_string())));
                params.push((":end", Value::Text(range.end.to_string())));
            }
        }

        let mut rows = self
            .stmt
            .query(params.as_slice())
            .map_err(VolumeError::database)?;

        let mut n = 0;
        while let Some(row) = rows.next().map_err(VolumeError::database)? {
            let row = (
                row.get_unwrap(0),
                row.get_unwrap(1),
                row.get_unwrap(2),
                row.get_unwrap(3),
                row.get_unwrap(4),
            );

            self.last_id = row.0;
            self.buf.push_back(row);
            n += 1;
        }

        if n == 0 {
            self.done = true;
        }

        Ok(())
    }
}

///////////////////////////////////////////////////////////////////////////////

impl OpenVolume<'_> {
    pub fn delete(&self) -> Delete<'_> {
        Delete {
            volume: self,
            stmt: None,
            when: Timestamp::MIN..Timestamp::MIN,
        }
    }
}

#[derive(Debug)]
pub struct Delete<'a> {
    volume: &'a OpenVolume<'a>,
    stmt: Option<Statement<'a>>,
    pub when: Range<Timestamp>,
}

impl Delete<'_> {
    pub fn when(mut self, range: Range<Timestamp>) -> Self {
        self.when = range;
        self
    }

    pub fn finish(&mut self) -> Result<Deleted<'_>, VolumeError> {
        let stmt = self.stmt.insert(
            self.volume
                .db
                .prepare(
                    "
            WITH RECURSIVE subtree AS (
                SELECT *
                FROM snapshots
                WHERE ?1 <= ts AND ts < ?2

                UNION ALL

                SELECT c.*
                FROM snapshots c
                JOIN subtree p
                  ON c.parent = p.id
            )

            DELETE FROM snapshots
            WHERE id IN (SELECT id FROM subtree)
            RETURNING id, level, ts, state, parent
            ",
                )
                .map_err(VolumeError::database)?,
        );

        let rows = stmt
            .query((self.when.start.to_string(), self.when.end.to_string()))
            .map_err(VolumeError::database)?;

        Ok(Deleted {
            volume: self.volume,
            rows,
        })
    }
}

pub struct Deleted<'a> {
    volume: &'a OpenVolume<'a>,
    rows: Rows<'a>,
}

impl Iterator for Deleted<'_> {
    type Item = Result<snapshot::Metadata, VolumeError>;

    fn next(&mut self) -> Option<Self::Item> {
        let row = match self.rows.next().transpose()?.map_err(VolumeError::database) {
            Ok(row) => (
                row.get_unwrap(0),
                row.get_unwrap(1),
                row.get_unwrap(2),
                row.get_unwrap(3),
                row.get_unwrap(4),
            ),
            Err(e) => return Some(Err(e)),
        };

        let metadata = snapshot::Metadata::from_row(row, self.volume);

        let _ = Btrfs::default()
            .subvolume(metadata.path())
            .delete()
            .finish();

        Some(Ok(metadata))
    }
}

impl Drop for Deleted<'_> {
    fn drop(&mut self) {
        self.by_ref().for_each(drop)
    }
}
