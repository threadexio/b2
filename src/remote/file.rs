use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use anyhow::Context;
use module::Merge;
use module::types::Overridable;
use serde::Deserialize;

use crate::volume::snapshot::Metadata;

use super::RemoteImpl;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Remote {
    pub root: PathBuf,
}

#[derive(Debug, Deserialize, Merge)]
pub struct Config {
    pub root: Option<Overridable<PathBuf>>,
}

impl TryFrom<Config> for Remote {
    type Error = anyhow::Error;

    fn try_from(x: Config) -> Result<Self, Self::Error> {
        Ok(Self {
            root: x
                .root
                .map(Overridable::into_value)
                .context("missing value for 'root'")?,
        })
    }
}

impl<'a> RemoteImpl<'a> for Remote {
    type Upload = Upload;

    fn upload(&'a self, snapshot: &Metadata) -> io::Result<Self::Upload> {
        let path = self.root.join(snapshot.name());

        let f = fs::File::options()
            .write(true)
            .create_new(true)
            .open(path)?;

        Ok(Upload(f))
    }
}

#[derive(Debug)]
pub struct Upload(fs::File);

impl Write for Upload {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.0.write_all(buf)
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        self.0.write_vectored(bufs)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
