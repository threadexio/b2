use std::ffi::{CString, OsStr};
use std::io::{self, PipeReader, Read};
use std::marker::PhantomData;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::thread::{self, JoinHandle};

use btrfs_uapi::send_receive::SendFlags;
use common::sys::cvt;
use libc::{AT_FDCWD, O_DIRECTORY, O_NOATIME, O_RDONLY, openat};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Default)]
pub struct Btrfs {}

///////////////////////////////////////////////////////////////////////////////

impl Btrfs {
    #[must_use]
    pub fn subvolume<'a>(&'a self, path: &'a Path) -> Subvolume<'a> {
        Subvolume {
            _marker: PhantomData,
            path,
        }
    }
}

#[derive(Debug)]
pub struct Subvolume<'a> {
    _marker: PhantomData<&'a ()>,
    pub path: &'a Path,
}

impl Subvolume<'_> {
    #[must_use]
    pub fn create(&self) -> Create<'_> {
        Create { subvolume: self }
    }
}

#[derive(Debug)]
pub struct Create<'a> {
    subvolume: &'a Subvolume<'a>,
}

impl Create<'_> {
    pub fn finish(self) -> io::Result<()> {
        let leaf = self
            .subvolume
            .path
            .file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
            .and_then(into_c_string)?;

        let fs = open_parent(self.subvolume.path, O_RDONLY | O_DIRECTORY)?;

        btrfs_uapi::subvolume::subvolume_create(fs.as_fd(), &leaf, &[])?;
        Ok(())
    }
}

impl Subvolume<'_> {
    #[must_use]
    pub fn snapshot<'a>(&'a self, path: &'a Path) -> Snapshot<'a> {
        Snapshot {
            subvolume: self,
            path,
            read_only: false,
        }
    }
}

#[derive(Debug)]
pub struct Snapshot<'a> {
    subvolume: &'a Subvolume<'a>,
    pub path: &'a Path,
    pub read_only: bool,
}

impl Snapshot<'_> {
    #[must_use]
    pub fn read_only(mut self, yes: bool) -> Self {
        self.read_only = yes;
        self
    }

    pub fn finish(self) -> io::Result<()> {
        let name = self
            .path
            .file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
            .and_then(into_c_string)?;

        let src = open(self.subvolume.path, O_RDONLY)?;
        let fs = open_parent(self.path, O_RDONLY | O_DIRECTORY)?;

        btrfs_uapi::subvolume::snapshot_create(
            fs.as_fd(),
            src.as_fd(),
            &name,
            self.read_only,
            &[],
        )?;

        Ok(())
    }
}

impl Subvolume<'_> {
    #[must_use]
    pub fn delete(&self) -> Delete<'_> {
        Delete { subvolume: self }
    }
}

#[derive(Debug)]
pub struct Delete<'a> {
    subvolume: &'a Subvolume<'a>,
}

impl Delete<'_> {
    pub fn finish(self) -> io::Result<()> {
        let name = self
            .subvolume
            .path
            .file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
            .and_then(into_c_string)?;

        let fs = open_parent(self.subvolume.path, O_RDONLY | O_DIRECTORY)?;

        btrfs_uapi::subvolume::subvolume_delete(fs.as_fd(), &name)?;

        Ok(())
    }
}

impl Subvolume<'_> {
    #[must_use]
    pub fn send(&self) -> Send<'_> {
        Send {
            subvolume: self,
            parent: None,
        }
    }
}

#[derive(Debug)]
pub struct Send<'a> {
    subvolume: &'a Subvolume<'a>,
    pub parent: Option<&'a Path>,
}

impl<'a> Send<'a> {
    pub fn parent<P>(mut self, parent: P) -> Self
    where
        P: Into<Option<&'a Path>>,
    {
        self.parent = parent.into();
        self
    }

    pub fn open(self) -> io::Result<Stream> {
        let (rx, tx) = io::pipe()?;
        let subvol = open(self.subvolume.path, O_RDONLY | O_NOATIME)?;

        let parent = self
            .parent
            .map(|x| open(x, O_RDONLY | O_NOATIME))
            .transpose()?;

        let parent_info = parent
            .as_ref()
            .map(|parent| btrfs_uapi::subvolume::subvolume_info(parent.as_fd()))
            .transpose()?;

        let parent_id = parent_info.as_ref().map(|x| x.id);

        let tx = thread::spawn(move || {
            btrfs_uapi::send_receive::send(
                subvol.as_fd(),
                tx.as_raw_fd(),
                parent_id.unwrap_or(0),
                &mut [],
                SendFlags::VERSION | SendFlags::COMPRESSED,
                0,
            )?;

            Ok(())
        });

        Ok(Stream { rx, tx: Some(tx) })
    }
}

#[derive(Debug)]
pub struct Stream {
    rx: PipeReader,
    tx: Option<JoinHandle<io::Result<()>>>,
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }

        if self.tx.is_none() {
            return Ok(0);
        }

        match self.rx.read(buf) {
            Ok(0) => {
                self.tx
                    .take()
                    .expect("checked above")
                    .join()
                    .expect("tx thread panicked")?;

                Ok(0)
            }

            Ok(n) => Ok(n),
            Err(e) => Err(e),
        }
    }
}

///////////////////////////////////////////////////////////////////////////////

fn into_c_string(x: &OsStr) -> io::Result<CString> {
    CString::new(x.as_encoded_bytes()).map_err(io::Error::other)
}

#[expect(unsafe_code)]
fn owned_fd(fd: RawFd) -> OwnedFd {
    unsafe { OwnedFd::from_raw_fd(fd) }
}

#[expect(unsafe_code)]
fn open(path: &Path, flags: i32) -> io::Result<OwnedFd> {
    let path = into_c_string(path.as_os_str())?;
    cvt(unsafe { openat(AT_FDCWD, path.as_ptr(), flags) }).map(owned_fd)
}

fn open_parent(path: &Path, flags: i32) -> io::Result<OwnedFd> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;

    open(parent, flags)
}
