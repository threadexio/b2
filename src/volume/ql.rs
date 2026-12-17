use std::collections::VecDeque;
use std::ops::Range;

use arrayvec::ArrayVec;
use jiff::Timestamp;
use rusqlite::types::ToSqlOutput;
use rusqlite::{Statement, ToSql};

use super::OpenVolume;
use super::error::VolumeError;
use super::snapshot::{self, Snapshot};

pub use pql::query::*;

///////////////////////////////////////////////////////////////////////////////

impl<'a> Query<'a, OpenVolume<'a>> for all {
    type Output = Snapshots<'a>;

    fn execute(self, target: &'a OpenVolume<'_>) -> Self::Output {
        Snapshots::new(target, Selector::All)
    }
}

#[expect(non_camel_case_types)]
pub struct time(pub Range<Timestamp>);

impl<'a> Query<'a, OpenVolume<'a>> for time {
    type Output = Snapshots<'a>;

    fn execute(self, target: &'a OpenVolume<'a>) -> Self::Output {
        Snapshots::new(target, Selector::Time(self.0))
    }
}

#[expect(non_camel_case_types)]
pub struct state(pub snapshot::State);

impl<'a> Query<'a, OpenVolume<'a>> for state {
    type Output = Snapshots<'a>;

    fn execute(self, target: &'a OpenVolume<'a>) -> Self::Output {
        Snapshots::new(target, Selector::State(self.0))
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Snapshots<'a> {
    volume: &'a OpenVolume<'a>,
    stmt: Option<Statement<'a>>,
    selector: Selector,
    last_id: i64,
    buf: VecDeque<snapshot::MetadataRow>,
    done: bool,
}

#[derive(Debug, Default, Clone)]
pub enum Selector {
    #[default]
    All,
    Time(Range<Timestamp>),
    State(snapshot::State),
}

impl<'a> Query<'a, OpenVolume<'a>> for Selector {
    type Output = Snapshots<'a>;

    fn execute(self, target: &'a OpenVolume<'a>) -> Self::Output {
        Snapshots::new(target, self)
    }
}

impl<'a> Snapshots<'a> {
    fn new(volume: &'a OpenVolume<'a>, selector: Selector) -> Self {
        Self {
            volume,
            stmt: None,
            selector,
            last_id: i64::MIN,
            buf: VecDeque::new(),
            done: false,
        }
    }

    fn fill_buf(&mut self) -> Result<(), VolumeError> {
        if !self.buf.is_empty() || self.done {
            return Ok(());
        }

        let stmt = match self.stmt {
            Some(ref mut x) => x,
            None => {
                let sql = format!(
                    "
                    SELECT id, level, ts, state, parent
                      FROM snapshots
                     WHERE id > :last_id
                       AND ({})
                  ORDER BY id
                     LIMIT :limit
                    ",
                    match self.selector {
                        Selector::All => "1 = 1",
                        Selector::Time(_) => ":start <= ts AND ts < :end",
                        Selector::State(_) => "state == :state",
                    }
                );

                self.stmt.insert(
                    self.volume
                        .db
                        .prepare(&sql)
                        .map_err(VolumeError::database)?,
                )
            }
        };

        enum Value {
            Int(i64),
            String(String),
            State(snapshot::State),
        }

        impl ToSql for Value {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                match self {
                    Self::Int(x) => x.to_sql(),
                    Self::String(x) => x.to_sql(),
                    Self::State(x) => x.to_sql(),
                }
            }
        }

        let mut params: ArrayVec<(&str, Value), 4> = ArrayVec::new();
        params.push((":last_id", Value::Int(self.last_id)));
        params.push((":limit", Value::Int(256)));

        match self.selector {
            Selector::All => {}
            Selector::Time(ref range) => {
                params.push((":start", Value::String(range.start.to_string())));
                params.push((":end", Value::String(range.end.to_string())));
            }
            Selector::State(x) => {
                params.push((":state", Value::State(x)));
            }
        }

        let mut rows = stmt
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
