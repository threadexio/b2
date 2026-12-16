use std::io::Write;
use std::process::ExitCode;
use std::str::FromStr;

use anyhow::{Context, Result};
use jiff::{Span, Timestamp, ZonedDateTime};
use magic_args::Mut;

use crate::cli::Output;
use crate::config::Config;
use crate::volume::Deleted;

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
        help = "Delete all snapshots older than this point in time.",
        value_name = "TIMESTAMP",
        value_hint = clap::ValueHint::Unknown
    )]
    older_than: CliTimestamp,

    #[clap(
        long,
        help = "Delete all snapshots newer than this point in time.",
        value_name = "TIMESTAMP",
        value_hint = clap::ValueHint::Unknown
    )]
    newer_than: Option<CliTimestamp>,
}

#[derive(Debug, Clone, Copy)]
struct CliTimestamp(Timestamp);

impl FromStr for CliTimestamp {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        None.or_else(|| Timestamp::from_str(s).ok())
            .or_else(|| {
                Span::from_str(s)
                    .map(|x| {
                        let now = ZonedDateTime::now();
                        let offset = x.to_duration(&now).expect("invalid offset");
                        (now - offset.abs()).timestamp()
                    })
                    .ok()
            })
            .map(Self)
            .context("invalid timestamp")
    }
}

///////////////////////////////////////////////////////////////////////////////

pub fn run(global: &super::Args, args: &Args, config: Mut<Config>) -> Result<ExitCode> {
    let mut volume = config
        .volumes
        .get(&args.volume)
        .with_context(|| format!("volume '{}' is not defined", args.volume))?
        .open()
        .context("cannot open volume")?;

    let before = args.older_than.0;
    let after = args.newer_than.map(|x| x.0).unwrap_or(Timestamp::MIN);

    let mut deleted = volume.delete().when(after..before);
    let deleted = deleted.finish().context("cannot delete snapshots")?;

    format_deleted(deleted, &mut std::io::stderr(), global.output)?;
    Ok(ExitCode::SUCCESS)
}

fn format_deleted(deleted: Deleted<'_>, out: &mut dyn Write, _output: Output) -> Result<()> {
    for r in deleted {
        let metadata = r?;

        writeln!(out, "{}", metadata.name())?;
    }

    Ok(())
}
