use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::{io, thread};

use anyhow::{Context, Result, bail};
use magic_args::Mut;

use crate::btrfs::Btrfs;
use crate::config::Config;
use crate::remote::{self, Remote};
use crate::util::*;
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

    let btrfs = Btrfs::new(Path::new("btrfs"));

    let level = Level::from_raw(args.level);

    let volume = volume.open().context("cannot open volume")?;

    let snapshot = volume.snapshot(level).context("cannot snapshot volume")?;

    trace!("snapshotting with btrfs...");
    btrfs
        .snapshot(snapshot.volume().path(), snapshot.path())
        .read_only(true)
        .finish()
        .context("cannot snapshot with btrfs")?;

    trace!("mark snapshot taken");
    let snapshot = snapshot.taken().context("cannot update snapshot")?;

    let parent = snapshot
        .parent()
        .context("cannot search for parent snapshot")?
        .as_deref()
        .cloned();

    let snapshot = thread::scope(|scope| {
        let mut js = ScopedJoinSet::new();

        for (name, remote) in remotes {
            let name = name.clone();
            let snapshot = snapshot.clone();
            let parent = parent.as_ref();

            js.spawn(scope, {
                move || {
                    error_span!("remote", name).in_scope(|| {
                        trace!("start upload");
                        (name, upload_snapshot(&snapshot, parent, remote))
                    })
                }
            });
        }

        enum X<'a> {
            Taken(snapshot::Builder<'a, snapshot::Taken>),
            Secured(snapshot::Builder<'a, snapshot::Secured>),
        }

        let mut snapshot = X::Taken(snapshot);

        for (name, result) in js.join() {
            match result.with_context(|| format!("remote '{name}'")) {
                Ok(()) => {
                    trace!(remote = name, "ready");

                    match snapshot {
                        X::Taken(x) => {
                            trace!("mark snapshot secured");
                            snapshot = x
                                .secured()
                                .map(X::Secured)
                                .context("cannot update snapshot")?;
                        }
                        X::Secured(_) => {}
                    }
                }

                Err(e) => {
                    error!("{e:#}");
                }
            }
        }

        let X::Secured(snapshot) = snapshot else {
            bail!("cannot upload snapshot to any remote");
        };

        Result::<_>::Ok(snapshot)
    })?;

    Ok(ExitCode::SUCCESS)
}

fn upload_snapshot(
    snapshot: &snapshot::Metadata,
    parent: Option<&snapshot::Metadata>,
    remote: &remote::Any,
) -> Result<()> {
    // TODO: Move to `src/btrfs.rs`.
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

    btrfs
        .wait()
        .context("cannot wait for btrfs")?
        .ok()
        .context("btrfs")?;

    Ok(())
}
