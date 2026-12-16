use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use magic_args::Mut;

use crate::config::Config;
use crate::util::*;
use crate::volume::Selector;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, clap::Args)]
#[clap(about = "Delete old snapshot (sub)trees.")]
pub struct Args {
    #[clap(
        long,
        help = "Operate on this volume.",
        value_name = "VOLUME",
        value_hint = clap::ValueHint::Unknown
    )]
    volume: String,

    #[clap(
        long,
        help = "Delete snapshots taken after this point in time.",
        value_name = "TIMESTAMP",
        value_hint = clap::ValueHint::Unknown
    )]
    since: Option<CliTimestamp>,

    #[clap(
        long,
        help = "Delete snapshots taken before this point in time.",
        value_name = "TIMESTAMP",
        value_hint = clap::ValueHint::Unknown
    )]
    until: Option<CliTimestamp>,

    #[clap(long, help = "Do not delete snapshots from the disk.")]
    dry_run: bool,
}

///////////////////////////////////////////////////////////////////////////////

pub fn run(args: &Args, config: Mut<Config>) -> Result<ExitCode> {
    let volume = config
        .volumes
        .get(&args.volume)
        .with_context(|| format!("volume '{}' is not defined", args.volume))?
        .open()
        .context("cannot open volume")?;

    let selector = match (args.since, args.until) {
        (None, None) => bail!("refusing to delete all snapshots"),
        (Some(since), None) => Selector::Time(since.0..Timestamp::MAX),
        (None, Some(until)) => Selector::Time(Timestamp::MIN..until.0),
        (Some(since), Some(until)) => Selector::Time(since.0..until.0),
    };

    let snapshots = volume
        .snapshots(selector)
        .context("cannot list snapshots")?;

    for snapshot in snapshots {
        let snapshot = snapshot?;

        println!("{}", snapshot.name());

        if !args.dry_run {
            snapshot.delete().context("cannot delete snapshot")?;
        }
    }

    Ok(ExitCode::SUCCESS)
}
