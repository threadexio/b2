use std::cmp::{Ordering, min};
use std::mem::DropGuard;
use std::path::{Path, PathBuf};
use std::{fs, io};

use btrfs::Btrfs;
use common::fs::Lockfile;
use common::io::io_ok_if;
use rusqlite::{Connection, OptionalExtension};

use crate::error::OpenError;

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
    path: PathBuf,
    lock: Lockfile,
    db: Connection,
}

impl Volume {
    pub fn open<P>(path: P) -> Result<Self, OpenError>
    where
        P: Into<PathBuf>,
    {
        fn _open(path: PathBuf) -> Result<Volume, OpenError> {
            let base_dir = path.join(".b2");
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

            Ok(Volume { path, lock, db })
        }

        _open(path.into())
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

///////////////////////////////////////////////////////////////////////////////

impl Volume {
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

///////////////////////////////////////////////////////////////////////////////

fn db_migrate(db: &Connection, migrations: &[&str]) -> rusqlite::Result<()> {
    loop {
        let version: usize = db
            .query_one("PRAGMA user_version", [], |row| row.get(0))
            .map(|x: u32| x as usize)?;

        match version.cmp(&migrations.len()) {
            Ordering::Less => {}
            Ordering::Equal => break,
            Ordering::Greater => return Err(rusqlite::Error::InvalidDatabaseIndex(version)),
        }

        let query = format!(
            "
BEGIN;
{body}
PRAGMA user_version = {new_version};
COMMIT;
",
            body = migrations.get(version).expect("checked above"),
            new_version = version + 1,
        );

        db.execute_batch(&query)?;
    }

    Ok(())
}
