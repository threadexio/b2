use std::cmp::min;
use std::collections::HashMap;
use std::iter::FusedIterator;
use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::{fmt, fs, io, ptr};

use anyhow::{Context, Result};
use module::Merge;
use module::types::{Ordered, Overridable};
use rusqlite::fallible_streaming_iterator::FallibleStreamingIterator;
use rusqlite::{Connection, OptionalExtension, Rows, Statement};
use serde::Deserialize;

use crate::private::Sealed;
use crate::util::*;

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
            name: escape_path(
                x.name
                    .as_ref()
                    .map(Overridable::as_ref)
                    .unwrap_or(&name)
                    .as_bytes(),
            )
            .to_string(),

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
        io_ok_if(io::ErrorKind::AlreadyExists, fs::create_dir(&base_dir))?;

        let snapshots_dir = base_dir.join("snapshots");
        io_ok_if(io::ErrorKind::AlreadyExists, fs::create_dir(&snapshots_dir))?;

        let db = rusqlite::Connection::open_with_flags(
            base_dir.join("volume.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                | rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .context("cannot open volume database")?;

        db_migrate(&db, DB_MIGRATIONS).context("cannot upgrade volume database")?;

        Ok(OpenVolume { volume: self, db })
    }
}

static DB_MIGRATIONS: &[&str] = &[r#"
CREATE TABLE IF NOT EXISTS snapshots (
    id INTEGER NOT NULL PRIMARY KEY,
    level INTEGER NOT NULL CHECK (level >= 0),
    ts CHARACTER(20) NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    state CHARACTER(1) NOT NULL
);
"#];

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
    pub fn snapshot(
        &self,
        mut level: snapshot::Level,
    ) -> Result<snapshot::Builder<'_, snapshot::New>> {
        let last_level: Option<snapshot::Level> = self
            .db
            .query_one(
                "SELECT level FROM snapshots WHERE state = ?1 ORDER BY ts DESC LIMIT 1",
                [snapshot::State::Secured],
                |row| row.get(0),
            )
            .optional()
            .context("cannot find last snapshot level")?;

        let new_level = match last_level {
            Some(last_level) => min(last_level.succ(), level),
            None => snapshot::Level::root(),
        };

        if new_level != level {
            warn!("promoting snapshot to level {new_level} as no suitable parent was found");
            level = new_level;
        }

        self.db
            .execute(
                "INSERT INTO snapshots (level, state) VALUES (?1, ?2)",
                (level, snapshot::State::New),
            )
            .context("cannot insert new snapshot entry")?;

        let id = self.db.last_insert_rowid();

        let (ts, state): (String, snapshot::State) = self
            .db
            .query_one("SELECT ts FROM snapshots WHERE id = ?1", [id], |row| {
                Ok((row.get_unwrap(0), row.get_unwrap(1)))
            })
            .context("cannot fetch snapshot info")?;

        Ok(snapshot::Builder::new(Snapshot::from_row(
            (id, level, ts, state),
            self,
        )))
    }
}

pub mod snapshot {
    use super::*;

    ///////////////////////////////////////////////////////////////////////////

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
        fn column_result(
            value: rusqlite::types::ValueRef<'_>,
        ) -> rusqlite::types::FromSqlResult<Self> {
            u32::column_result(value).map(Self)
        }
    }

    impl rusqlite::types::ToSql for Level {
        fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
            self.0.to_sql()
        }
    }

    ///////////////////////////////////////////////////////////////////////////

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
        pub(super) fn from_row((id, level, ts, state): MetadataRow, volume: &Volume) -> Self {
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

    ///////////////////////////////////////////////////////////////////////////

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

    ///////////////////////////////////////////////////////////////////////////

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
        fn column_result(
            value: rusqlite::types::ValueRef<'_>,
        ) -> rusqlite::types::FromSqlResult<Self> {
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

    ///////////////////////////////////////////////////////////////////////////

    pub trait BuilderState: Sealed + Sized {
        #[doc(hidden)]
        fn __drop(me: &mut Builder<'_, Self>);
    }

    #[derive(Debug)]
    pub struct Builder<'a, S>
    where
        S: BuilderState,
    {
        inner: Snapshot<'a>,
        state: S,
    }

    pub struct New;
    impl Sealed for New {}
    impl BuilderState for New {
        fn __drop(me: &mut Builder<'_, Self>) {
            let _ = me.set_state(State::Failed);
        }
    }

    pub struct Taken;
    impl Sealed for Taken {}
    impl BuilderState for Taken {
        fn __drop(me: &mut Builder<'_, Self>) {
            let _ = me.set_state(State::Failed);
        }
    }

    pub struct Secured;
    impl Sealed for Secured {}
    impl BuilderState for Secured {
        fn __drop(_: &mut Builder<'_, Self>) {}
    }

    impl<'a, S> Deref for Builder<'a, S>
    where
        S: BuilderState,
    {
        type Target = Snapshot<'a>;

        #[inline]
        fn deref(&self) -> &Self::Target {
            &self.inner
        }
    }

    impl<'a, S> Builder<'a, S>
    where
        S: BuilderState,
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
            T: BuilderState,
            F: FnOnce(S) -> T,
        {
            let me = ManuallyDrop::new(self);

            Builder {
                inner: unsafe { ptr::read(&me.inner) },
                state: f(unsafe { ptr::read(&me.state) }),
            }
        }
    }

    impl<'a> Builder<'a, New> {
        pub(super) fn new(inner: Snapshot<'a>) -> Self {
            Self { inner, state: New }
        }

        pub fn taken(mut self) -> Result<Builder<'a, Taken>> {
            self.set_state(State::Taken)?;
            Ok(self.transition(|_| Taken))
        }
    }

    impl<'a> Builder<'a, Taken> {
        pub fn secured(mut self) -> Result<Builder<'a, Secured>> {
            self.set_state(State::Secured)?;
            Ok(self.transition(|_| Secured))
        }
    }

    impl<S> Drop for Builder<'_, S>
    where
        S: BuilderState,
    {
        fn drop(&mut self) {
            S::__drop(self)
        }
    }
}

pub use self::snapshot::Snapshot;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct List<'a> {
    volume: &'a OpenVolume<'a>,
    stmt: Option<Statement<'a>>,
}

impl OpenVolume<'_> {
    pub fn list<'a>(&'a self) -> List<'a> {
        List {
            volume: self,
            stmt: None,
        }
    }
}

impl List<'_> {
    pub fn finish<'a>(&'a mut self) -> Result<Snapshots<'a>> {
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

        let snapshot = Snapshot::from_row((id, level, ts, state), self.volume);
        Some(Ok(snapshot))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.rows.size_hint()
    }
}

impl FusedIterator for Snapshots<'_> {}
