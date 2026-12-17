use std::cmp::min;
use std::collections::HashMap;
use std::mem::DropGuard;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::{fs, io};

use module::Merge;
use module::types::{Ordered, Overridable};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;

use crate::btrfs::Btrfs;
use crate::util::*;
use crate::volume::error::OpenError;

mod migrations;

///////////////////////////////////////////////////////////////////////////////

pub mod ql;
pub use self::ql::Snapshots;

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

impl TryFrom<Config> for Volume {
    type Error = anyhow::Error;

    fn try_from(x: Config) -> Result<Self, Self::Error> {
        use anyhow::Context;

        let path = x
            .path
            .map(Overridable::into_value)
            .context("missing 'path'")?;

        let name = escape_path(
            x.name
                .as_ref()
                .map(Overridable::as_ref)
                .map(String::as_bytes)
                .unwrap_or_else(|| path.as_os_str().as_encoded_bytes()),
        )
        .to_string();

        try2!({
            Result::<Self, Self::Error>::Ok(Self {
                name: name.clone(),

                path,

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
    pub fn snapshot(&self, level: snapshot::Level) -> Result<Snapshot<'_>, SnapshotError> {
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
