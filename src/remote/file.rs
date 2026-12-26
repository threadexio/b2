use std::fs;
use std::io::{self, Write};

use anyhow::{Context, Result};
use module::Merge;
use module::types::Overridable;
use nix::sys::stat::{Mode, fchmod};
use serde::Deserialize;

use crate::util::OwnedTemplate;

use super::{Metadata, RemoteImpl};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Remote {
    path: OwnedTemplate,
    mode: Mode,
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Deserialize, Merge)]
pub struct Config {
    pub path: Option<Overridable<String>>,
    pub mode: Option<Overridable<u32>>,
}

impl TryFrom<Config> for Remote {
    type Error = anyhow::Error;

    fn try_from(x: Config) -> Result<Self, Self::Error> {
        Ok(Self {
            path: x
                .path
                .map(Overridable::into_value)
                .context("missing 'path'")
                .and_then(|x| OwnedTemplate::parse(x).context("invalid 'path'"))?,

            mode: x
                .mode
                .map(Overridable::into_value)
                .map(Mode::from_bits_truncate)
                .unwrap_or(Mode::S_IRUSR),
        })
    }
}

///////////////////////////////////////////////////////////////////////////////

impl<'a> RemoteImpl<'a> for Remote {
    type Upload = Upload;

    fn upload(&'a self, metadata: &Metadata<'_>) -> io::Result<Self::Upload> {
        let level = metadata.snapshot.level().as_raw().to_string();
        let ts = metadata.snapshot.ts().to_string();

        let path = self
            .path
            .render(&[
                ("name", metadata.snapshot.name()),
                ("level", &level),
                ("ts", &ts),
                ("path", &metadata.snapshot.path().to_string_lossy()),
                ("volume.path", &metadata.volume.path.to_string_lossy()),
            ])
            .map_err(io::Error::other)?;

        let f = fs::File::options()
            .write(true)
            .create_new(true)
            .open(path)?;

        fchmod(&f, self.mode).map_err(io::Error::from)?;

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
