use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::{fmt, ptr};

use anyhow::{Context, Result};
use rusqlite::OptionalExtension;
use serde::Deserialize;

use crate::util::*;

use super::OpenVolume;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub struct Level(u32);

impl Level {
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
    id: i64,
    level: Level,
    ts: String,
    state: State,
    name: String,
    path: PathBuf,
}

pub(super) type MetadataRow = (i64, Level, String, State);

impl Metadata {
    pub(super) fn from_row((id, level, ts, state): MetadataRow, volume: &super::Volume) -> Self {
        let name = format!("{}.{}.l{}", volume.name(), ts, level.as_raw());

        let path = path_joins([
            volume.path(),
            Path::new(".b2"),
            Path::new("snapshots"),
            Path::new(&name),
        ]);

        Self {
            id,
            level,
            ts,
            state,
            name,
            path,
        }
    }

    pub fn level(&self) -> Level {
        self.level
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Snapshot<'a> {
    volume: &'a OpenVolume<'a>,
    meta: Metadata,
}

impl<'a> Deref for Snapshot<'a> {
    type Target = Metadata;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl<'a> Snapshot<'a> {
    pub(super) fn from_row(row: MetadataRow, volume: &'a OpenVolume<'a>) -> Self {
        Self {
            volume,
            meta: Metadata::from_row(row, volume),
        }
    }

    pub fn volume(&self) -> &OpenVolume<'a> {
        self.volume
    }

    pub fn parent(&self) -> Result<Option<Snapshot<'_>>> {
        let row = self
            .volume
            .db
            .query_one(
                "
                SELECT id, level, ts, state
                FROM snapshots
                WHERE level < ?1
                  AND ts < ?2
                  AND state = ?3
                ORDER BY ts DESC
                LIMIT 1
                ",
                (self.level, &self.ts, State::Secured),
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
            .context("volume database")?;

        Ok(row.map(|x| Self {
            volume: self.volume,
            meta: Metadata::from_row(x, self.volume),
        }))
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Builder<'a, S>
where
    S: builder::State,
{
    inner: Snapshot<'a>,
    state: S,
}

impl<S> Drop for Builder<'_, S>
where
    S: builder::State,
{
    fn drop(&mut self) {
        S::__drop(self)
    }
}

impl<'a, S> Deref for Builder<'a, S>
where
    S: builder::State,
{
    type Target = Snapshot<'a>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<'a, S> Builder<'a, S>
where
    S: builder::State,
{
    fn set_state(&mut self, state: State) -> Result<()> {
        self.inner.volume.db.execute(
            "UPDATE snapshots SET state = ?2 WHERE id = ?1",
            (self.id, state),
        )?;

        Ok(())
    }

    fn transition<T, F>(self, f: F) -> Builder<'a, T>
    where
        T: builder::State,
        F: FnOnce(S) -> T,
    {
        let me = ManuallyDrop::new(self);

        Builder {
            inner: unsafe { ptr::read(&me.inner) },
            state: f(unsafe { ptr::read(&me.state) }),
        }
    }
}

pub mod builder {
    use super::*;

    #[derive(Debug)]
    pub struct New {}

    impl State for New {
        fn __drop(me: &mut Builder<'_, Self>) {
            let _ = me.set_state(super::State::Failed);
        }
    }

    #[derive(Debug)]
    pub struct Taken {}

    impl State for Taken {
        fn __drop(me: &mut Builder<'_, Self>) {
            let _ = me.set_state(super::State::Failed);
        }
    }

    #[derive(Debug)]
    pub struct Secured {}

    impl State for Secured {
        fn __drop(_: &mut Builder<'_, Self>) {}
    }

    pub trait State: Sized {
        #[doc(hidden)]
        fn __drop(me: &mut Builder<'_, Self>);
    }
}

impl<'a> Builder<'a, builder::New> {
    pub(super) fn new(inner: Snapshot<'a>) -> Self {
        Self {
            inner,
            state: builder::New {},
        }
    }

    pub fn taken(mut self) -> Result<Builder<'a, builder::Taken>> {
        self.set_state(State::Taken)?;
        Ok(self.transition(|_| builder::Taken {}))
    }
}

impl<'a> Builder<'a, builder::Taken> {
    pub fn secured(mut self) -> Result<Builder<'a, builder::Secured>> {
        self.set_state(State::Secured)?;
        Ok(self.transition(|_| builder::Secured {}))
    }
}

///////////////////////////////////////////////////////////////////////////////
