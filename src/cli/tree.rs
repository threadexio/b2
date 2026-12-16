use std::fmt;
use std::io::Write;
use std::process::ExitCode;

use anyhow::{Context, Result};
use jiff::Timestamp;
use magic_args::Mut;

use crate::cli::Output;
use crate::config::Config;
use crate::util::*;
use crate::volume::snapshot::Level;
use crate::volume::{Selector, Snapshot, Snapshots, snapshot};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, clap::Args)]
#[clap(about = "Print a tree representation of the snapshots of a volume.")]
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
        help = "Show snapshots taken after this point in time.",
        value_name = "TIMESTAMP",
        value_hint = clap::ValueHint::Unknown
    )]
    since: Option<CliTimestamp>,

    #[clap(
        long,
        help = "Show snapshots taken before this point in time.",
        value_name = "TIMESTAMP",
        value_hint = clap::ValueHint::Unknown
    )]
    until: Option<CliTimestamp>,
}

///////////////////////////////////////////////////////////////////////////////

pub fn run(global: &super::Args, args: &Args, config: Mut<Config>) -> Result<ExitCode> {
    let volume = config
        .volumes
        .get(&args.volume)
        .with_context(|| format!("volume '{}' is not defined", args.volume))?
        .open()
        .context("cannot open volume")?;

    let selector = match (args.since, args.until) {
        (None, None) => Selector::All,
        (Some(since), None) => Selector::Time(since.0..Timestamp::MAX),
        (None, Some(until)) => Selector::Time(Timestamp::MIN..until.0),
        (Some(since), Some(until)) => Selector::Time(since.0..until.0),
    };

    let snapshots = volume
        .snapshots(selector)
        .context("cannot list snapshots")?;

    format_tree(snapshots, &mut std::io::stderr(), global.output)?;
    Ok(ExitCode::SUCCESS)
}

fn format_tree(snapshots: Snapshots<'_>, out: &mut dyn Write, output: Output) -> Result<()> {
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
                write!(out, "────")?;
            }

            write!(out, "─ ")?;
        }

        writeln!(out, "{}", format_snapshot(&snapshot, output))?;
    }

    Ok(())
}

#[expect(non_camel_case_types)]
struct format_snapshot<'a>(&'a Snapshot<'a>, Output);

impl fmt::Display for format_snapshot<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.1 {
            Output::HumanPretty => {
                let style = match self.0.state() {
                    snapshot::State::New => nu_ansi_term::Style::new()
                        .fg(nu_ansi_term::Color::LightBlue)
                        .underline(),

                    snapshot::State::Taken => nu_ansi_term::Style::new()
                        .fg(nu_ansi_term::Color::LightYellow)
                        .underline(),

                    snapshot::State::Secured => {
                        nu_ansi_term::Style::new().fg(nu_ansi_term::Color::LightGreen)
                    }

                    snapshot::State::Failed => nu_ansi_term::Style::new()
                        .fg(nu_ansi_term::Color::LightRed)
                        .underline(),
                };

                write!(f, "{}{}{}", style.prefix(), self.0.name(), style.suffix())
            }

            Output::Human => {
                write!(f, "{}", self.0.name())
            }
        }
    }
}
