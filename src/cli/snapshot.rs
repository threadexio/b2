use std::collections::HashMap;
use std::process::{Command, ExitCode, Stdio};
use std::{io, thread};

use anyhow::{Context, Result, bail};
use magic_args::Mut;

use crate::config::Config;
use crate::remote::{self, Remote};
use crate::volume::snapshot::{self, Level};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, clap::Args)]
pub struct Args {
    #[clap(
        long,
        help = "Snapshot this volume.",
        value_name = "VOLUME",
        value_hint = clap::ValueHint::Unknown
    )]
    volume: String,

    #[clap(
        long,
        help = "Using this level.",
        value_name = "LEVEL",
        value_hint = clap::ValueHint::Unknown,
    )]
    level: u32,
}

///////////////////////////////////////////////////////////////////////////////

pub fn run(args: &Args, config: Mut<Config>) -> Result<ExitCode> {
    let volume = config
        .volumes
        .get(&args.volume)
        .with_context(|| format!("volume '{}' is not defined", args.volume))?;

    let remotes: HashMap<_, _> = volume
        .remotes()
        .iter()
        .map(|name| {
            let remote = config
                .remotes
                .get(name)
                .with_context(|| format!("remote '{name}' is not defined"))?;

            Ok((name, remote))
        })
        .collect::<Result<_>>()?;

    let level = Level::from_raw(args.level);

    let volume = volume.open().context("cannot open volume")?;

    let snapshot = volume.snapshot(level).context("cannot snapshot volume")?;

    trace!("snapshotting with btrfs...");
    let btrfs = Command::new("btrfs")
        .args(["subvolume", "snapshot", "-r", "--"])
        .arg(snapshot.volume().path())
        .arg(snapshot.path())
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .context("cannot run btrfs")?;

    if !btrfs.success() {
        bail!(
            "btrfs snapshotting failed with code: {}",
            btrfs.code().unwrap_or(1)
        );
    }

    trace!("mark snapshot taken");
    let snapshot = snapshot.taken().context("cannot update snapshot")?;

    let parent = snapshot
        .parent()
        .context("cannot search for parent snapshot")?
        .as_deref()
        .cloned();

    thread::scope(|scope| {
        let handles = remotes
            .into_iter()
            .map(|(name, remote)| {
                scope.spawn({
                    let name = name.clone();
                    let snapshot = snapshot.clone();
                    let parent = parent.as_ref();

                    move || {
                        trace!(remote = ?name, "start upload");
                        upload_snapshot(&snapshot, parent, remote)
                            .with_context(|| format!("remote '{name}'"))
                    }
                })
            })
            .collect::<Vec<_>>();

        let mut secured = false;
        for handle in handles {
            match handle.join().unwrap() {
                Ok(()) => {
                    trace!("ready");
                    secured = true;
                }

                Err(e) => {
                    error!("{e:#}");
                }
            }
        }

        if !secured {
            bail!("cannot upload snapshot to any remote");
        }

        Result::<_>::Ok(())
    })?;

    snapshot.secured().context("cannot update snapshot")?;

    Ok(ExitCode::SUCCESS)
}

fn upload_snapshot(
    snapshot: &snapshot::Metadata,
    parent: Option<&snapshot::Metadata>,
    remote: &remote::Any,
) -> Result<()> {
    let mut btrfs = Command::new("btrfs");
    btrfs.args(["send"]);

    if let Some(parent) = parent {
        btrfs.arg("-p").arg(parent.path());
    }

    btrfs.arg("--").arg(snapshot.path());

    let mut btrfs = btrfs
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("cannot run btrfs")?;

    let mut snapshot_stream = btrfs.stdout.take().expect("A");
    let mut remote_stream = remote
        .upload(snapshot)
        .context("cannot open remote stream")?;

    io::copy(&mut snapshot_stream, &mut remote_stream)
        .context("cannot upload snapshot to remote")?;

    let btrfs = btrfs.wait().context("cannot wait for btrfs")?;

    if !btrfs.success() {
        bail!("btrfs send failed with code: {}", btrfs.code().unwrap_or(1));
    }

    Ok(())
}
