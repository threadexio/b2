use std::fs;
use std::io::{self, Write};

use anyhow::{Context, Result};
use leon::Template;
use module::Merge;
use module::types::Overridable;
use nix::sys::stat::{Mode, fchmod};
use self_cell::self_cell;
use serde::Deserialize;

use super::{Metadata, RemoteImpl};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Remote {
    path: Path,
    mode: Mode,
}

self_cell!(
    struct Path {
        owner: String,
        #[not_covariant]
        dependent: Template,
    }

    impl {Debug}
);

impl Path {
    fn parse(source: String) -> Result<Self> {
        Self::try_new(source, |s| Template::parse(s).map_err(Into::into))
    }

    fn render(&self, metadata: &Metadata<'_>) -> io::Result<String> {
        self.with_dependent(|_source, template| {
            let level = metadata.snapshot.level().as_raw().to_string();
            let ts = metadata.snapshot.ts().to_string();

            template
                .render(&[
                    ("name", metadata.snapshot.name()),
                    ("level", &level),
                    ("ts", &ts),
                    ("path", &metadata.snapshot.path().to_string_lossy()),
                    ("volume.path", &metadata.volume.path.to_string_lossy()),
                ])
                .map_err(io::Error::other)
        })
    }
}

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
                .and_then(Path::parse)?,

            mode: x
                .mode
                .map(Overridable::into_value)
                .map(Mode::from_bits_truncate)
                .unwrap_or(Mode::S_IRUSR),
        })
    }
}

impl<'a> RemoteImpl<'a> for Remote {
    type Upload = Upload;

    fn upload(&'a self, metadata: &Metadata<'_>) -> io::Result<Self::Upload> {
        let path = self.path.render(metadata)?;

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
