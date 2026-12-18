use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

use libc::*;

use crate::io::io_none_if;
use crate::sys::cvt;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Lockfile(OwnedFd);

impl Lockfile {
    fn new(path: &Path, flags: i32) -> io::Result<Self> {
        let path = CString::new(path.as_os_str().as_encoded_bytes()).map_err(io::Error::other)?;

        #[expect(unsafe_code)]
        let fd = cvt(unsafe {
            openat(
                AT_FDCWD,
                path.as_ptr(),
                O_RDONLY | O_CREAT,
                S_IRUSR | S_IWUSR,
            )
        })
        .map(|fd| unsafe { OwnedFd::from_raw_fd(fd) })?;

        #[expect(unsafe_code)]
        cvt(unsafe { flock(fd.as_raw_fd(), flags) })?;

        Ok(Self(fd))
    }

    pub fn exclusive<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        Self::new(path.as_ref(), LOCK_EX)
    }

    pub fn try_exclusive<P: AsRef<Path>>(path: P) -> io::Result<Option<Self>> {
        io_none_if(
            io::ErrorKind::WouldBlock,
            Self::new(path.as_ref(), LOCK_EX | LOCK_NB),
        )
    }

    pub fn shared<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        Self::new(path.as_ref(), LOCK_SH)
    }

    pub fn try_shared<P: AsRef<Path>>(path: P) -> io::Result<Option<Self>> {
        io_none_if(
            io::ErrorKind::WouldBlock,
            Self::new(path.as_ref(), LOCK_SH | LOCK_NB),
        )
    }
}

impl Drop for Lockfile {
    fn drop(&mut self) {
        #[expect(unsafe_code)]
        let _ = cvt(unsafe { flock(self.0.as_raw_fd(), LOCK_UN) });
    }
}
