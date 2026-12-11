use std::io::Write;
use std::process::ExitCode;

use anyhow::{Context, Result};
use magic_args::Mut;

use crate::config::Config;
use crate::volume::Snapshots;
use crate::volume::snapshot::Level;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, clap::Args)]
pub struct Args {
    #[clap(
        long,
        help = "Operate on this volume.",
        value_name = "VOLUME",
        value_hint = clap::ValueHint::Unknown
    )]
    volume: String,
}

///////////////////////////////////////////////////////////////////////////////

pub fn run(args: &Args, config: Mut<Config>) -> Result<ExitCode> {
    let volume = config
        .volumes
        .get(&args.volume)
        .with_context(|| format!("volume '{}' is not defined", args.volume))?
        .open()
        .context("cannot open volume")?;

    let mut snapshots = volume.list();
    let snapshots = snapshots.finish().context("cannot list snapshots")?;

    format_tree(snapshots, &mut std::io::stdout())?;
    Ok(ExitCode::SUCCESS)
}

fn format_tree(snapshots: Snapshots<'_>, out: &mut dyn Write) -> Result<()> {
    let mut snapshots = snapshots.peekable();

    while let Some(r) = snapshots.next() {
        let snapshot = r?;
        let next = snapshots.peek();

        if snapshot.level() > Level::root() {
            if next.is_some_and(|x| x.as_ref().is_ok_and(|x| x.level() > Level::root())) {
                write!(out, " ├")?;
            } else {
                write!(out, " └")?;
            }

            for _ in 1..snapshot.level().as_raw() {
                write!(out, "──")?;
            }

            write!(out, "─ ")?;
        }

        writeln!(out, "{}", snapshot.name())?;
    }

    Ok(())
}
