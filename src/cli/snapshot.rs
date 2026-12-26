use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use magic_args::Mut;
use volume::snapshot::Level;

use crate::config::Config;
use crate::util::*;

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
    volume: PathBuf,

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
    let volume_cfg = config.volume(&args.volume)?;

    let remotes: Vec<_> = volume_cfg
        .remotes
        .iter()
        .map(|name| {
            config
                .remotes
                .get(name)
                .with_context(|| format!("remote '{name}' is not defined"))
        })
        .collect::<Result<_>>()?;

    let volume = volume_cfg.open()?;
    let mut snapshot = take_snapshot(&volume, Level::from_raw(args.level))?;

    upload_snapshot_to_remotes(&mut snapshot, remotes, volume_cfg)?;
    Ok(ExitCode::SUCCESS)
}
