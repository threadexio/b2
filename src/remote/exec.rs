use std::collections::HashMap;
use std::io::{self, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};

use anyhow::{Context, Result};
use module::Merge;
use module::types::{Ordered, Overridable};
use serde::Deserialize;

use crate::util::OwnedTemplate;

use super::util::MetadataEnv;
use super::{Metadata, RemoteImpl};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Remote {
    program: OwnedTemplate,
    args: Vec<OwnedTemplate>,
    env: HashMap<String, OwnedTemplate>,
    wd: Option<OwnedTemplate>,
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Deserialize, Merge)]
pub struct Config {
    pub program: Option<Overridable<String>>,
    pub args: Option<Overridable<Ordered<Vec<String>>>>,
    pub env: Option<Overridable<HashMap<String, Overridable<String>>>>,
    pub wd: Option<Overridable<String>>,
}

impl TryFrom<Config> for Remote {
    type Error = anyhow::Error;

    fn try_from(x: Config) -> Result<Self, Self::Error> {
        Ok(Self {
            program: x
                .program
                .map(Overridable::into_value)
                .context("missing 'program'")
                .and_then(|x| OwnedTemplate::parse(x).context("invalid 'program'"))?,

            args: x
                .args
                .map(Overridable::into_value)
                .map(Ordered::into_value)
                .unwrap_or_default()
                .into_iter()
                .map(|x| OwnedTemplate::parse(x).context("invalid 'args'"))
                .collect::<Result<_>>()?,

            env: x
                .env
                .map(Overridable::into_value)
                .unwrap_or_default()
                .into_iter()
                .map(|(k, v)| (k, v.into_value()))
                .map(|(k, v)| Ok((k, OwnedTemplate::parse(v).context("invalid 'env'")?)))
                .collect::<Result<_>>()?,

            wd: x
                .wd
                .map(Overridable::into_value)
                .map(|x| OwnedTemplate::parse(x).context("invalid 'wd'"))
                .transpose()?,
        })
    }
}

///////////////////////////////////////////////////////////////////////////////

impl<'a> RemoteImpl<'a> for Remote {
    type Upload = Upload;

    fn upload(&'a self, metadata: &Metadata<'_>) -> io::Result<Self::Upload> {
        let env = MetadataEnv::new(metadata);
        let render = |x| env.render(x).map_err(io::Error::other);

        let mut command = Command::new(render(&self.program)?);

        for arg in &self.args {
            command.arg(render(arg)?);
        }

        for (key, value) in &self.env {
            command.env(key, render(value)?);
        }

        if let Some(wd) = &self.wd {
            command.current_dir(render(wd)?);
        }

        command
            .stdin(Stdio::piped())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());

        let mut child = command.spawn()?;
        let stdin = child.stdin.take().map(Some).expect("A");

        Ok(Upload { child, stdin })
    }
}

#[derive(Debug)]
pub struct Upload {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Write for Upload {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        };

        match stdin.write(buf) {
            Ok(x) => Ok(x),
            Err(e) => match e.kind() {
                io::ErrorKind::BrokenPipe => {
                    let _ = self.stdin.take();
                    self.child.wait().and_then(exit_ok)?;
                    Err(e)
                }

                _ => Err(e),
            },
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Ok(());
        };

        stdin.flush()
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        let _ = self.stdin.take();
        let _ = self.child.wait();
    }
}

fn exit_ok(status: ExitStatus) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "exited with code: {}",
            status.code().unwrap_or(-1)
        )))
    }
}
