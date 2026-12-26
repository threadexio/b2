use std::io::{self, Write};

use module::Merge;
use serde::Deserialize;

use super::{Metadata, RemoteImpl, exec, file};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub enum Remote {
    Exec(exec::Remote),
    File(file::Remote),
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "type")]
pub enum Config {
    Exec(exec::Config),
    File(file::Config),
}

impl Merge for Config {
    fn merge_ref(&mut self, other: Self) -> Result<(), module::Error> {
        match (self, other) {
            (Self::Exec(a), Self::Exec(b)) => a.merge_ref(b),
            (Self::Exec(_), _) => Err(module::Error::collision()),
            (Self::File(a), Self::File(b)) => a.merge_ref(b),
            (Self::File(_), _) => Err(module::Error::collision()),
        }
    }
}

impl TryFrom<Config> for Remote {
    type Error = anyhow::Error;

    fn try_from(x: Config) -> Result<Self, Self::Error> {
        match x {
            Config::Exec(x) => x.try_into().map(Self::Exec),
            Config::File(x) => x.try_into().map(Self::File),
        }
    }
}

///////////////////////////////////////////////////////////////////////////////

impl<'a> RemoteImpl<'a> for Remote {
    type Upload = Upload;

    fn upload(&'a self, metadata: &Metadata<'_>) -> io::Result<Self::Upload> {
        match self {
            Self::Exec(x) => x.upload(metadata).map(Upload::Exec),
            Self::File(x) => x.upload(metadata).map(Upload::File),
        }
    }
}

#[derive(Debug)]
pub enum Upload {
    Exec(exec::Upload),
    File(file::Upload),
}

impl Write for Upload {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Exec(x) => x.write(buf),
            Self::File(x) => x.write(buf),
        }
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        match self {
            Self::Exec(x) => x.write_vectored(bufs),
            Self::File(x) => x.write_vectored(bufs),
        }
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        match self {
            Self::Exec(x) => x.write_all(buf),
            Self::File(x) => x.write_all(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Exec(x) => x.flush(),
            Self::File(x) => x.flush(),
        }
    }
}
