use std::cmp::min;
use std::collections::HashMap;
use std::iter::FusedIterator;
use std::mem::DropGuard;
use std::ops::{Deref, Range};
use std::path::{Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, Result};
use jiff::Timestamp;
use module::Merge;
use module::types::{Ordered, Overridable};
use rusqlite::fallible_streaming_iterator::FallibleStreamingIterator;
use rusqlite::{Connection, OptionalExtension, Rows, Statement};
use serde::Deserialize;

use crate::btrfs::Btrfs;
use crate::util::*;

mod migrations;

///////////////////////////////////////////////////////////////////////////////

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
        let name = escape_path(
            x.name
                .as_ref()
                .map(Overridable::as_ref)
                .unwrap_or(&name)
                .as_bytes(),
        )
        .to_string();

        try2!({
            Result::<_>::Ok(Self {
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
    pub fn open(&self) -> Result<OpenVolume<'_>> {
        let base_dir = self.path().join(".b2");
        io_ok_if(
            io::ErrorKind::AlreadyExists,
            Btrfs::default().subvolume(&base_dir).create().finish(),
        )?;

        let snapshots_dir = base_dir.join("snapshots");
        io_ok_if(io::ErrorKind::AlreadyExists, fs::create_dir(&snapshots_dir))?;

        let db = Connection::open_with_flags(
            base_dir.join("volume.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                | rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .context("cannot open volume database")?;

        db_migrate(&db, migrations::MIGRATIONS).context("cannot upgrade volume database")?;

        Ok(OpenVolume { volume: self, db })
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct OpenVolume<'a> {
    volume: &'a Volume,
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
    pub fn snapshot(&self, mut level: snapshot::Level) -> Result<Snapshot<'_>> {
        use snapshot::*;

        let last_level: Option<Level> = self
            .db
            .query_one(
                "SELECT level FROM snapshots WHERE state = ?1 ORDER BY ts DESC LIMIT 1",
                [State::Secured],
                |row| row.get(0),
            )
            .optional()?;

        let new_level = match last_level {
            Some(last_level) => min(last_level.succ(), level),
            None => Level::root(),
        };

        if new_level != level {
            warn!("promoting snapshot to level {new_level} as no suitable parent was found");
            level = new_level;
        }

        let parent: Option<i64> = if level > Level::root() {
            self
            .db
            .query_one(
                "SELECT id FROM snapshots WHERE state = ?1 AND level = ?2 ORDER BY ts DESC LIMIT 1",
                (State::Secured, level.pred()),
                |row| row.get(0),
            )
            .optional()?
        } else {
            None
        };

        self.db.execute(
            "INSERT INTO snapshots (level, state, parent) VALUES (?1, ?2, ?3)",
            (level, State::New, parent),
        )?;

        let id = self.db.last_insert_rowid();

        let fail_guard = DropGuard::new((), |()| {
            let _ = self.db.execute(
                "UPDATE snapshots SET state = ?2 WHERE id = ?1",
                (id, State::Failed),
            );
        });

        let (ts,): (String,) =
            self.db
                .query_one("SELECT ts FROM snapshots WHERE id = ?1", [id], |row| {
                    Ok((row.get_unwrap(0),))
                })?;

        let mut snapshot = Snapshot::from_row((id, level, ts, State::New, parent), self);

        Btrfs::default()
            .subvolume(self.path())
            .snapshot(snapshot.path())
            .read_only(true)
            .finish()?;

        self.db.execute(
            "UPDATE snapshots SET state = ?2 WHERE id = ?1",
            (id, State::Taken),
        )?;

        snapshot.meta.state = State::Taken;
        DropGuard::dismiss(fail_guard);
        Ok(snapshot)
    }
}

///////////////////////////////////////////////////////////////////////////////

impl OpenVolume<'_> {
    pub fn list(&self) -> List<'_> {
        List {
            volume: self,
            stmt: None,
        }
    }
}

#[derive(Debug)]
pub struct List<'a> {
    volume: &'a OpenVolume<'a>,
    stmt: Option<Statement<'a>>,
}

impl List<'_> {
    pub fn finish(&mut self) -> Result<Snapshots<'_>> {
        let stmt = self.stmt.insert(
            self.volume
                .db
                .prepare("SELECT * FROM snapshots ORDER BY ts")
                .context("cannot prepare statement")?,
        );

        let rows = stmt.query([]).context("cannot execute query")?;

        Ok(Snapshots {
            volume: self.volume,
            rows,
        })
    }
}

pub struct Snapshots<'a> {
    volume: &'a OpenVolume<'a>,
    rows: Rows<'a>,
}

impl<'a> Iterator for Snapshots<'a> {
    type Item = Result<Snapshot<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        let row = match self.rows.next().transpose()? {
            Ok(x) => x,
            Err(e) => return Some(Err(e.into())),
        };

        let id = row.get_unwrap(0);
        let level = row.get_unwrap(1);
        let ts = row.get_unwrap(2);
        let state = row.get_unwrap(3);
        let parent = row.get_unwrap(4);

        let snapshot = Snapshot::from_row((id, level, ts, state, parent), self.volume);
        Some(Ok(snapshot))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.rows.size_hint()
    }
}

impl FusedIterator for Snapshots<'_> {}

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

    pub fn finish(&mut self) -> Result<Deleted<'_>> {
        let stmt = self.stmt.insert(self.volume.db.prepare(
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
        )?);

        let rows = stmt.query((self.when.start.to_string(), self.when.end.to_string()))?;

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
    type Item = Result<snapshot::Metadata>;

    fn next(&mut self) -> Option<Self::Item> {
        let row = match self.rows.next().transpose()? {
            Ok(x) => x,
            Err(e) => return Some(Err(e.into())),
        };

        let id = row.get_unwrap(0);
        let level = row.get_unwrap(1);
        let ts = row.get_unwrap(2);
        let state = row.get_unwrap(3);
        let parent = row.get_unwrap(4);

        let metadata = snapshot::Metadata::from_row((id, level, ts, state, parent), self.volume);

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
