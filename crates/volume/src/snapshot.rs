use std::fmt::{self, Write};
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::marker::PhantomData;
use std::ops::Deref;
use std::path::{Path, PathBuf};

use btrfs::{self, Btrfs};
use common::fs::PathExt;
use jiff::Timestamp;
use rusqlite::OptionalExtension;
use serde::Deserialize;

use crate::Volume;
use crate::error::VolumeError;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub struct Level(u32);

impl Level {
    #[must_use]
    pub fn from_raw(x: u32) -> Self {
        Self(x)
    }

    #[must_use]
    pub fn as_raw(self) -> u32 {
        self.0
    }

    #[must_use]
    pub fn root() -> Self {
        Self(0)
    }

    #[must_use]
    pub fn pred(self) -> Self {
        Self(self.0.saturating_sub(1))
    }

    #[must_use]
    pub fn succ(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl rusqlite::types::FromSql for Level {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        u32::column_result(value).map(Self)
    }
}

impl rusqlite::types::ToSql for Level {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    New,
    Taken,
    Secured,
    Failed,
}

impl State {
    #[must_use]
    pub fn is_new(&self) -> bool {
        matches!(self, Self::New)
    }

    #[must_use]
    pub fn is_taken(&self) -> bool {
        matches!(self, Self::Taken)
    }

    #[must_use]
    pub fn is_secured(&self) -> bool {
        matches!(self, Self::Secured)
    }

    #[must_use]
    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed)
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_char(match self {
            Self::New => 'N',
            Self::Taken => 'T',
            Self::Secured => 'S',
            Self::Failed => 'F',
        })
    }
}

impl rusqlite::types::FromSql for State {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        let repr = String::column_result(value)?;
        match repr.as_str() {
            "N" => Ok(Self::New),
            "T" => Ok(Self::Taken),
            "S" => Ok(Self::Secured),
            "F" => Ok(Self::Failed),
            _ => Err(rusqlite::types::FromSqlError::InvalidType),
        }
    }
}

impl rusqlite::types::ToSql for State {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        match self {
            Self::New => "N",
            Self::Taken => "T",
            Self::Secured => "S",
            Self::Failed => "F",
        }
        .to_sql()
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone)]
pub struct Metadata {
    pub(super) id: i64,
    pub(super) level: Level,
    pub(super) ts: Timestamp,
    pub(super) state: State,
    pub(super) parent: Option<i64>,
    pub(super) name: String,
    pub(super) path: PathBuf,
}

pub(super) type MetadataRow = (i64, Level, String, State, Option<i64>);

impl Metadata {
    pub(super) fn from_row((id, level, ts, state, parent): MetadataRow, volume: &Volume) -> Self {
        let ts = ts.parse().expect("invalid timestamp");

        let name = format!("{}.{}.l{}", volume.path.escape(), ts, level.as_raw());
        let path = volume.path().joins([".b2", "snapshots", &name]);

        Self {
            id,
            level,
            ts,
            state,
            parent,
            name,
            path,
        }
    }

    #[must_use]
    pub fn level(&self) -> Level {
        self.level
    }

    #[must_use]
    pub fn ts(&self) -> Timestamp {
        self.ts
    }

    #[must_use]
    pub fn state(&self) -> State {
        self.state
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl PartialEq for Metadata {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Metadata {}

impl Hash for Metadata {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Snapshot<'a> {
    pub(super) volume: &'a Volume,
    pub(super) meta: Metadata,
}

impl Deref for Snapshot<'_> {
    type Target = Metadata;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl<'a> Snapshot<'a> {
    pub(super) fn from_row(row: MetadataRow, volume: &'a Volume) -> Self {
        Self {
            volume,
            meta: Metadata::from_row(row, volume),
        }
    }

    #[must_use]
    pub fn volume(&self) -> &Volume {
        self.volume
    }

    pub fn parent(&self) -> Result<Option<Snapshot<'_>>, VolumeError> {
        let Some(id) = self.parent else {
            return Ok(None);
        };

        let row = self
            .volume
            .db
            .query_one(
                "
                SELECT level, ts, state, parent
                FROM snapshots
                WHERE id = ?1
                ",
                (id,),
                |row| {
                    Ok((
                        row.get_unwrap(0),
                        row.get_unwrap(1),
                        row.get_unwrap(2),
                        row.get_unwrap(3),
                    ))
                },
            )
            .optional()
            .map_err(VolumeError::database)?;

        Ok(row.map(|(level, ts, state, parent)| Self {
            volume: self.volume,
            meta: Metadata::from_row((id, level, ts, state, parent), self.volume),
        }))
    }

    pub fn secured(&mut self) -> Result<(), VolumeError> {
        self.volume
            .db
            .execute(
                "UPDATE snapshots SET state = ?2 WHERE id = ?1",
                (self.id, State::Secured),
            )
            .map_err(VolumeError::database)?;

        self.meta.state = State::Secured;
        Ok(())
    }

    pub fn delete(self) -> Result<(), VolumeError> {
        self.volume
            .db
            .execute(
                "
            WITH RECURSIVE subtree AS (
                SELECT *
                FROM snapshots
                WHERE id = ?1

                UNION ALL

                SELECT c.*
                FROM snapshots c
                JOIN subtree p
                  ON c.parent = p.id
            )

            DELETE FROM snapshots
            WHERE id IN (SELECT id FROM subtree)
            ",
                (self.id,),
            )
            .map_err(VolumeError::database)?;

        let _ = Btrfs::default().subvolume(self.path()).delete().finish();
        Ok(())
    }

    #[must_use]
    pub fn stream(&self) -> StreamBuilder<'_> {
        StreamBuilder {
            snapshot: self,
            incremental: true,
        }
    }
}

#[derive(Debug)]
pub struct StreamBuilder<'a> {
    snapshot: &'a Snapshot<'a>,
    pub incremental: bool,
}

impl<'a> StreamBuilder<'a> {
    #[must_use]
    pub fn incremental(mut self, yes: bool) -> Self {
        self.incremental = yes;
        self
    }

    pub fn finish(self) -> io::Result<Stream<'a>> {
        let parent = self
            .incremental
            .then(|| self.snapshot.parent())
            .transpose()
            .map_err(io::Error::other)?
            .flatten();

        let inner = Btrfs::default()
            .subvolume(self.snapshot.path())
            .send()
            .parent(parent.as_ref().map(|x| x.path()))
            .open()?;

        Ok(Stream(inner, PhantomData))
    }
}

#[derive(Debug)]
pub struct Stream<'a>(btrfs::Stream, PhantomData<&'a ()>);

impl Read for Stream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}
