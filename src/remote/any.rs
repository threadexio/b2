use std::io::{self, Write};

use module::Merge;
use serde::Deserialize;

use crate::volume::snapshot::Metadata;

use super::{RemoteImpl, file};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub enum Any {
    File(file::Remote),
}

impl Any {
    pub fn as_file(&self) -> Option<&file::Remote> {
        match self {
            Self::File(x) => Some(x),
            _ => None,
        }
    }

    pub fn as_file_mut(&mut self) -> Option<&mut file::Remote> {
        match self {
            Self::File(x) => Some(x),
            _ => None,
        }
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "type")]
pub enum Config {
    File(file::Config),
}

impl Config {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::File(_) => "file",
        }
    }
}

impl Merge for Config {
    fn merge_ref(&mut self, other: Self) -> Result<(), module::Error> {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a.merge_ref(b),
        }
    }
}

impl TryFrom<Config> for Any {
    type Error = anyhow::Error;

    fn try_from(x: Config) -> Result<Self, Self::Error> {
        match x {
            Config::File(x) => x.try_into().map(Self::File),
        }
    }
}

///////////////////////////////////////////////////////////////////////////////

impl<'a> RemoteImpl<'a> for Any {
    type Upload = Upload;

    fn upload(&'a self, snapshot: &Metadata) -> io::Result<Self::Upload> {
        match self {
            Self::File(x) => x.upload(snapshot).map(Upload::File),
        }
    }
}

#[derive(Debug)]
pub enum Upload {
    File(file::Upload),
}

impl Write for Upload {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::File(x) => x.write(buf),
        }
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        match self {
            Self::File(x) => x.write_vectored(bufs),
        }
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        match self {
            Self::File(x) => x.write_all(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::File(x) => x.flush(),
        }
    }
}
