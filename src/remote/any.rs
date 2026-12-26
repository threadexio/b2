use std::io::{self, Write};

use module::Merge;
use serde::Deserialize;

use super::{Metadata, RemoteImpl, exec, file};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub enum Remote {
    File(file::Remote),
}

impl Remote {
    pub fn as_file(&self) -> Option<&file::Remote> {
        match self {
            Self::File(x) => Some(x),
        }
    }

    pub fn as_file_mut(&mut self) -> Option<&mut file::Remote> {
        match self {
            Self::File(x) => Some(x),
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

impl TryFrom<Config> for Remote {
    type Error = anyhow::Error;

    fn try_from(x: Config) -> Result<Self, Self::Error> {
        match x {
            Config::File(x) => x.try_into().map(Self::File),
        }
    }
}

///////////////////////////////////////////////////////////////////////////////

impl<'a> RemoteImpl<'a> for Remote {
    type Upload = Upload;

    fn upload(&'a self, metadata: &Metadata<'_>) -> io::Result<Self::Upload> {
        match self {
            Self::File(x) => x.upload(metadata).map(Upload::File),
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
