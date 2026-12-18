use std::fmt::{self, Write};
use std::path::{Path, PathBuf};

///////////////////////////////////////////////////////////////////////////////

pub mod lockfile;
pub use self::lockfile::Lockfile;

///////////////////////////////////////////////////////////////////////////////

pub trait PathExt {
    fn joins<I>(&self, components: I) -> PathBuf
    where
        I: IntoIterator,
        I::Item: AsRef<Path>;

    fn escape(&self) -> Escape<'_>;
}

impl PathExt for Path {
    fn joins<I>(&self, components: I) -> PathBuf
    where
        I: IntoIterator,
        I::Item: AsRef<Path>,
    {
        let mut out = self.to_path_buf();

        for component in components {
            out.push(component);
        }

        out
    }

    fn escape(&self) -> Escape<'_> {
        Escape(self)
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Escape<'a>(&'a Path);

impl fmt::Display for Escape<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.0.as_os_str().as_encoded_bytes().iter().copied();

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
