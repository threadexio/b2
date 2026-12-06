use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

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

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Snapshot<'a> {
    btrfs: &'a Btrfs<'a>,
    pub subvolume: &'a Path,
    pub path: &'a Path,
    pub read_only: bool,
}

impl<'a> Btrfs<'a> {
    pub fn snapshot<'b>(&'b self, subvolume: &'b Path, path: &'b Path) -> Snapshot<'b> {
        Snapshot {
            btrfs: self,
            subvolume,
            path,
            read_only: false,
        }
    }
}

impl<'a> Snapshot<'a> {
    pub fn read_only(mut self, yes: bool) -> Self {
        self.read_only = yes;
        self
    }

    pub fn finish(&self) -> io::Result<()> {
        let mut command = Command::new(self.btrfs.path);
        command.args(["subvolume", "snapshot"]);

        if self.read_only {
            command.arg("-r");
        }

        command.arg("--").arg(self.subvolume).arg(self.path);

        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .status()?
            .ok()?;

        Ok(())
    }
}
