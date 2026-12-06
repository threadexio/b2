use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;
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

    let _snapshot = thread::scope(|scope| {
        let mut js = ScopedJoinSet::new();

        for (name, remote) in remotes {
            js.spawn(scope, {
                let btrfs = &btrfs;
                let snapshot = snapshot.clone();
                let parent = parent.as_ref();

                move || {
                    error_span!("remote", name).in_scope(|| {
                        trace!("start upload");
                        let result = upload_snapshot(btrfs, &snapshot, parent, remote);
                        trace!("end upload");
                        (name, result)
                    })
                }
            });
        }

        let mut snapshot = Or::Left(snapshot);

        for (name, result) in js.join() {
            match result.with_context(|| format!("remote '{name}'")) {
                Ok(()) => {
                    if let Or::Left(x) = snapshot {
                        trace!("mark snapshot secured");
                        snapshot = x
                            .secured()
                            .map(Or::Right)
                            .context("cannot update snapshot")?;
                    }
                }

                Err(e) => {
                    error!("{e:#}");
                }
            }
        }

        let Or::Right(snapshot) = snapshot else {
            bail!("cannot upload snapshot to any remote");
        };

        Result::<_>::Ok(snapshot)
    })?;

    Ok(ExitCode::SUCCESS)
}

fn upload_snapshot(
    btrfs: &Btrfs,
    snapshot: &snapshot::Metadata,
    parent: Option<&snapshot::Metadata>,
    remote: &remote::Any,
) -> Result<()> {
    let mut snapshot_stream = btrfs
        .send(snapshot.path())
        .parent(parent.map(|x| x.path()))
        .open()
        .context("snapshot stream")?;

    let mut remote_stream = remote.upload(snapshot).context("remote stream")?;

    io::copy(&mut snapshot_stream, &mut remote_stream)?;
    Ok(())
}
