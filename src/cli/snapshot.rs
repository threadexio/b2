use std::process::ExitCode;
use std::{io, thread};

use anyhow::{Context, Result, bail};
use magic_args::Mut;

use crate::config::Config;
use crate::util::*;
use crate::volume::snapshot::Level;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, clap::Args)]
#[clap(about = "Snapshot a specified volume.")]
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

    let remotes: Vec<_> = volume
        .remotes()
        .iter()
        .map(|name| {
            config
                .remotes
                .get(name)
                .with_context(|| format!("remote '{name}' is not defined"))
        })
        .collect::<Result<_>>()?;

    let level = Level::from_raw(args.level);

    let volume = volume.open().context("cannot open volume")?;
    let mut snapshot = volume.snapshot(level).context("cannot snapshot volume")?;

    let mut secured = false;
    thread::scope(|scope| {
        let mut js = ScopedJoinSet::new();

        for remote in remotes {
            js.spawn(scope, {
                let mut remote_stream = remote
                    .upload(&snapshot)
                    .context("cannot open remote stream")?;

                let mut snapshot_stream = snapshot
                    .stream()
                    .incremental(true)
                    .finish()
                    .context("cannot stream snapshot")?;

                move || {
                    error_span!("remote", name = remote.name()).in_scope(|| {
                        (
                            remote,
                            io::copy(&mut snapshot_stream, &mut remote_stream).map(drop),
                        )
                    })
                }
            });
        }

        for (remote, result) in js.join() {
            match result.with_context(|| format!("remote '{}'", remote.name())) {
                Ok(()) => {
                    secured = true;
                }

                Err(e) => {
                    error!("{e:#}");
                }
            }
        }

        Result::<_>::Ok(())
    })?;

    if secured {
        snapshot.secured().context("cannot secure snapshot")?;
    } else {
        bail!("no remotes have a complete copy of the snapshot");
    }

    Ok(ExitCode::SUCCESS)
}
