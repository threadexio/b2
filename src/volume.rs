use std::cmp::min;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt::Write;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::{fmt, fs, io};

use anyhow::{Context, Result};
use module::Merge;
use module::types::{Ordered, Overridable};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Volume {
    name: String,
    path: PathBuf,
    remotes: Vec<String>,
    attributes: HashMap<String, String>,
}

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
        Ok(Self {
            name: x.name.map(Overridable::into_value).unwrap_or(name),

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
    }
}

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

    pub fn open(&self) -> Result<OpenVolume<'_>> {
        let base_dir = self.path().join(".b2");
        ok_if(io::ErrorKind::AlreadyExists, fs::create_dir(&base_dir))?;

        let snapshots_dir = base_dir.join("snapshots");
        ok_if(io::ErrorKind::AlreadyExists, fs::create_dir(&snapshots_dir))?;

        let db = rusqlite::Connection::open_with_flags(
            base_dir.join("volume.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                | rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .context("cannot open volume database")?;

        const DB_VERSION: u32 = 0;

        let db_version: u32 = db
            .query_one("PRAGMA user_version", [], |row| row.get(0))
            .context("cannot fetch volume database version")?;

        if db_version != DB_VERSION {
            // TODO: run migrations from a static map

            db.execute("PRAGMA user_version = ?1", [DB_VERSION])
                .context("cannot update volume database version")?;
        }

        // TODO: move this file
        db.execute_batch(include_str!("../create.sql"))
            .context("cannot initialize volume database")?;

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

impl OpenVolume<'_> {
    pub fn snapshot(&self, mut level: SnapshotLevel) -> Result<SnapshotBuilder<'_>> {
        let last_level: Option<SnapshotLevel> = self
            .db
            .query_one(
                "SELECT level FROM snapshots WHERE state = 'S' ORDER BY ts DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .context("cannot find last snapshot level")?;

        let new_level = match last_level {
            Some(last_level) => min(last_level.succ(), level),
            None => SnapshotLevel::root(),
        };

        if new_level != level {
            warn!("promoting snapshot to level {new_level} as no suitable parent was found");
            level = new_level;
        }

        let state = SnapshotState::New;

        self.db
            .execute(
                "INSERT INTO snapshots (level, state) VALUES (?1, ?2)",
                (level, state),
            )
            .context("cannot insert new snapshot entry")?;

        let id = self.db.last_insert_rowid();

        let (ts,): (String,) = self
            .db
            .query_one("SELECT ts FROM snapshots WHERE id = ?1", [id], |row| {
                Ok((row.get(0)?,))
            })
            .context("cannot fetch snapshot info")?;

        Ok(SnapshotBuilder {
            inner: Snapshot {
                volume: self,
                meta: SnapshotMetadata::from_row((id, level, ts), self),
            },
            state,
        })
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct SnapshotBuilder<'a> {
    inner: Snapshot<'a>,
    state: SnapshotState,
}

impl<'a> Deref for SnapshotBuilder<'a> {
    type Target = Snapshot<'a>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<'a> SnapshotBuilder<'a> {
    pub fn taken(&mut self) -> Result<()> {
        assert!(self.state != SnapshotState::New);
        self.set_state(SnapshotState::Taken)
    }

    pub fn secured(&mut self) -> Result<()> {
        assert!(self.state != SnapshotState::Taken);
        self.set_state(SnapshotState::Secure)
    }

    fn set_state(&mut self, state: SnapshotState) -> Result<()> {
        self.inner.volume.db.execute(
            "UPDATE snapshots SET state = ?2 WHERE id = ?1",
            (self.id, state),
        )?;

        self.state = state;
        Ok(())
    }
}

impl Drop for SnapshotBuilder<'_> {
    fn drop(&mut self) {
        if self.state != SnapshotState::Secure {
            let _ = self.set_state(SnapshotState::Failed);
        }
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Snapshot<'a> {
    volume: &'a OpenVolume<'a>,
    meta: SnapshotMetadata,
}

impl<'a> Deref for Snapshot<'a> {
    type Target = SnapshotMetadata;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl<'a> Snapshot<'a> {
    pub fn volume(&self) -> &OpenVolume<'a> {
        self.volume
    }

    pub fn parent(&self) -> Result<Option<Snapshot<'_>>> {
        let row = self.volume.db.query_one("SELECT id, level, ts FROM snapshots WHERE level < ?1 AND ts < ?2 AND state = ?3 ORDER BY ts DESC LIMIT 1", (self.id, self.level, &self.ts, SnapshotState::Secure), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        }) .optional().context("volume database")?;

        Ok(row.map(|x| Self {
            volume: self.volume,
            meta: SnapshotMetadata::from_row(x, self.volume),
        }))
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone)]
pub struct SnapshotMetadata {
    id: i64,
    level: SnapshotLevel,
    ts: String,
    name: String,
    path: PathBuf,
}

impl SnapshotMetadata {
    fn from_row((id, level, ts): (i64, SnapshotLevel, String), volume: &Volume) -> Self {
        let name = format_snapshot_file_name(volume, level, &ts);
        let path = make_snapshot_path(volume, &name);

        Self {
            id,
            level,
            ts,
            name,
            path,
        }
    }

    pub fn level(&self) -> SnapshotLevel {
        self.level
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }
}

///////////////////////////////////////////////////////////////////////////////

// STATES:
//
// N -> T -> S
// |    |
// v    v
// `-------> F
//
// N (New): the db entry was created
// T (Taken): the snapshot was taken
// S (Secure): the snapshot has been secured to the remote
// F (Failed): something failed fatally
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapshotState {
    New,
    Taken,
    Secure,
    Failed,
}

impl rusqlite::types::FromSql for SnapshotState {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        let repr = String::column_result(value)?;
        match repr.as_str() {
            "N" => Ok(Self::New),
            "T" => Ok(Self::Taken),
            "S" => Ok(Self::Secure),
            "F" => Ok(Self::Failed),
            _ => Err(rusqlite::types::FromSqlError::InvalidType),
        }
    }
}

impl rusqlite::types::ToSql for SnapshotState {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        match self {
            Self::New => "N",
            Self::Taken => "T",
            Self::Secure => "S",
            Self::Failed => "F",
        }
        .to_sql()
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub struct SnapshotLevel(u32);

impl SnapshotLevel {
    pub fn from_raw(x: u32) -> Self {
        Self(x)
    }

    pub fn as_raw(self) -> u32 {
        self.0
    }

    pub fn root() -> Self {
        Self(0)
    }

    pub fn pred(self) -> Self {
        Self(self.0.saturating_sub(1))
    }

    pub fn succ(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

impl fmt::Display for SnapshotLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl rusqlite::types::FromSql for SnapshotLevel {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        u32::column_result(value).map(Self)
    }
}

impl rusqlite::types::ToSql for SnapshotLevel {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

///////////////////////////////////////////////////////////////////////////////

// TODO: maybe inline these?
fn format_snapshot_file_name(volume: &Volume, level: SnapshotLevel, ts: &str) -> String {
    format!(
        "{}.{}.l{}",
        escape_path(volume.path().as_os_str()),
        ts,
        level.as_raw()
    )
}

struct escape_path<'a>(&'a OsStr);

impl fmt::Display for escape_path<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.0.as_encoded_bytes().iter().copied();

        let mut prev = None;
        for c in bytes {
            match c {
                b'/' => {
                    if prev.is_some_and(|x| x != b'/') {
                        f.write_char('-')?;
                    } else {
                        // skip
                    }
                }

                b'.' if prev.is_none() => {
                    write!(f, "\\x{c:02x}")?;
                }

                _ => {
                    if c.is_ascii_alphanumeric() || c == b':' || c == b'_' || c == b'.' {
                        f.write_char(c as char)?;
                    } else {
                        write!(f, "\\x{c:02x}")?
                    }
                }
            }

            prev = Some(c);
        }

        Ok(())
    }
}

// fn escape_path(x: &OsStr) -> String {
//     let mut out = String::with_capacity(x.len());
//     let bytes = x.as_encoded_bytes().iter().copied();

//     let mut prev = None;
//     for c in bytes {
//         match c {
//             b'/' => {
//                 if prev.is_some_and(|x| x != b'/') {
//                     out.push('-');
//                 } else {
//                     // skip
//                 }
//             }

//             b'.' if prev.is_none() => {
//                 write!(&mut out, "\\x{c:02x}").expect("String never fails");
//             }

//             _ => {
//                 if c.is_ascii_alphanumeric() || c == b':' || c == b'_' || c == b'.' {
//                     out.push(c as char);
//                 } else {
//                     write!(&mut out, "\\x{c:02x}").expect("String never fails");
//                 }
//             }
//         }

//         prev = Some(c);
//     }

//     out
// }

fn make_snapshot_path(volume: &Volume, name: &str) -> PathBuf {
    let mut out = volume.path().to_path_buf();
    out.push(".b2");
    out.push("snapshots");
    out.push(name);
    out
}

fn ok_if(kind: io::ErrorKind, r: io::Result<()>) -> io::Result<()> {
    match r {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == kind => Ok(()),
        Err(e) => Err(e),
    }
}
