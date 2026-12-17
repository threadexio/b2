use std::process::ExitCode;

use anyhow::{Context, Result};
use magic_args::Mut;

use crate::config::Config;
use crate::util::*;
use crate::volume::snapshot::Level;
use crate::volume::{OpenVolume, Snapshot, SnapshotError};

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

    let volume = volume.open().context("cannot open volume")?;
    let mut snapshot = do_snapshot(&volume, Level::from_raw(args.level))?;

    upload_snapshot_to_remotes(&mut snapshot, remotes)?;
    Ok(ExitCode::SUCCESS)
}

fn do_snapshot<'a>(volume: &'a OpenVolume<'_>, mut level: Level) -> Result<Snapshot<'a>> {
    loop {
        match volume.snapshot(level) {
            Ok(x) => break Ok(x),
            Err(e) => match e {
                SnapshotError::Promote(new_level) => {
                    warn!(
                        "promoting snapshot to level {new_level} as no suitable parent was found"
                    );
                    level = new_level
                }

                _ => break Err(e).context("cannot snapshot volume"),
            },
        }
    }
}
