use std::cmp::Ordering;
use std::fmt::{self, Write};
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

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

pub fn db_migrate(db: &rusqlite::Connection, migrations: &[&str]) -> Result<()> {
    loop {
        let version: u32 = db.query_one("PRAGMA user_version", [], |row| row.get(0))?;
        match (version as usize).cmp(&migrations.len()) {
            Ordering::Less => {}
            Ordering::Equal => break,
            Ordering::Greater => bail!("database version is from the future"),
        }

        let query = format!(
            "
BEGIN;
{body}
PRAGMA user_version = {new_version};
COMMIT;
",
            body = migrations.get(version as usize).expect("checked above"),
            new_version = version + 1,
        );

        db.execute_batch(&query)?;
    }

    Ok(())
}
