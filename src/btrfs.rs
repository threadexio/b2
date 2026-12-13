use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use crate::util::ExitStatusExt;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Btrfs<'a> {
    path: &'a Path,
}

impl<'a> Btrfs<'a> {
    pub fn new(path: &'a Path) -> Self {
        Self { path }
    }
}

impl Default for Btrfs<'static> {
    fn default() -> Self {
        Self {
            path: Path::new("btrfs"),
        }
    }
}

///////////////////////////////////////////////////////////////////////////////

impl Btrfs<'_> {
    pub fn snapshot<'a>(&'a self, subvolume: &'a Path, path: &'a Path) -> Snapshot<'a> {
        Snapshot {
            btrfs: self,
            subvolume,
            path,
            read_only: false,
        }
    }
}

#[derive(Debug)]
pub struct Snapshot<'a> {
    btrfs: &'a Btrfs<'a>,
    pub subvolume: &'a Path,
    pub path: &'a Path,
    pub read_only: bool,
}

impl Snapshot<'_> {
    pub fn read_only(mut self, yes: bool) -> Self {
        self.read_only = yes;
        self
    }

    pub fn finish(self) -> io::Result<()> {
        let mut command = Command::new(self.btrfs.path);
        command.args(["-q", "subvolume", "snapshot"]);

        if self.read_only {
            command.arg("-r");
        }

        command.arg("--").arg(self.subvolume).arg(self.path);

        command
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()?
            .ok()?;

        Ok(())
    }
}

///////////////////////////////////////////////////////////////////////////////

impl Btrfs<'_> {
    pub fn send<'a>(&'a self, subvolume: &'a Path) -> Send<'a> {
        Send {
            btrfs: self,
            subvolume,
            parent: None,
        }
    }
}

#[derive(Debug)]
pub struct Send<'a> {
    btrfs: &'a Btrfs<'a>,
    pub subvolume: &'a Path,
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
        let mut command = Command::new(self.btrfs.path);
        command.args(["-q", "send", "--compressed-data"]);

        if let Some(parent) = self.parent {
            command.arg("-p").arg(parent);
        }

        command.arg("--").arg(self.subvolume);

        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;

        let stream = child.stdout.take().expect("A");

        Ok(Stream {
            child: Some(child),
            stream,
        })
    }
}

#[derive(Debug)]
pub struct Stream {
    child: Option<Child>,
    stream: ChildStdout,
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }

        let n = self.stream.read(buf)?;
        if n > 0 {
            return Ok(n);
        }

        if let Some(child) = self.child.as_mut() {
            child.wait()?.ok()?;
            self.child = None;
        }

        Ok(0)
    }
}
