use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt::{self, Write};
use std::io;
use std::iter::FusedIterator;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, ScopedJoinHandle, ThreadId};

///////////////////////////////////////////////////////////////////////////////

macro_rules! try2 {
    (move $e:expr) => {{ (move || $e)() }};
    ($e:expr) => {{ (|| $e)() }};
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct ScopedJoinSet<'scope, T> {
    handles: HashMap<ThreadId, ScopedJoinHandle<'scope, T>>,
    finished: (mpsc::Sender<ThreadId>, mpsc::Receiver<ThreadId>),
}

impl<'scope, T> ScopedJoinSet<'scope, T> {
    pub fn new() -> Self {
        Self {
            handles: HashMap::new(),
            finished: mpsc::channel(),
        }
    }

    pub fn len(&self) -> usize {
        self.handles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }

    pub fn spawn<'env, F>(&mut self, scope: &'scope thread::Scope<'scope, 'env>, f: F)
    where
        F: FnOnce() -> T + Send + 'scope,
        T: Send + 'scope,
    {
        let finished = self.finished.0.clone();

        let handle = scope.spawn(move || {
            let output = f();
            let _ = finished.send(thread::current().id());
            output
        });

        self.handles.insert(handle.thread().id(), handle);
    }

    pub fn join_one(&mut self) -> Option<T> {
        if self.handles.is_empty() {
            return None;
        }

        let id = self.finished.1.recv().expect("all threads panicked");
        let handle = self
            .handles
            .remove(&id)
            .expect("thread was joined previously");

        Some(handle.join().expect("a thread panicked"))
    }

    pub fn join(&mut self) -> Join<'_, 'scope, T> {
        Join(self)
    }
}

#[derive(Debug)]
pub struct Join<'a, 'scope, T>(&'a mut ScopedJoinSet<'scope, T>);

impl<T> Iterator for Join<'_, '_, T> {
    type Item = T;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.join_one()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.0.len();
        (len, Some(len))
    }
}

impl<T> ExactSizeIterator for Join<'_, '_, T> {
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl<T> FusedIterator for Join<'_, '_, T> {}

///////////////////////////////////////////////////////////////////////////////

#[expect(non_camel_case_types)]
pub struct escape_path<'a>(pub &'a [u8]);

impl fmt::Display for escape_path<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.0.iter().copied();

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

                b'.' => {
                    write!(f, "\\x{c:02x}")?;
                }

                _ => {
                    if c.is_ascii_alphanumeric() || c == b':' || c == b'_' {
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

///////////////////////////////////////////////////////////////////////////////

pub fn cvt(r: i32) -> io::Result<i32> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r)
    }
}

pub fn io_ok_if(kind: io::ErrorKind, r: io::Result<()>) -> io::Result<()> {
    match r {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == kind => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn path_joins<I>(components: I) -> PathBuf
where
    I: IntoIterator,
    I::Item: AsRef<Path>,
{
    let mut components = components.into_iter();
    let mut out = components
        .next()
        .map(|x| x.as_ref().to_path_buf())
        .unwrap_or_default();

    for component in components {
        out.push(component);
    }

    out
}

pub fn db_migrate(db: &rusqlite::Connection, migrations: &[&str]) -> rusqlite::Result<()> {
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
