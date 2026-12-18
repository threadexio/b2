use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use jiff::Timestamp;
use magic_args::Mut;
use volume::ql::*;
use volume::snapshot::{self, Level};

use crate::cli::Output;
use crate::config::Config;
use crate::util::*;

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
    volume: PathBuf,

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
    let volume_cfg = config.volume(&args.volume)?;
    let volume = volume_cfg.open()?;

    let selector = match (args.since, args.until) {
        (None, None) => Selector::All,
        (Some(since), None) => Selector::Time(since.0..Timestamp::MAX),
        (None, Some(until)) => Selector::Time(Timestamp::MIN..until.0),
        (Some(since), Some(until)) => Selector::Time(since.0..until.0),
    };

    let snapshots = volume.query(selector);
    print_tree(snapshots, global.output)?;
    Ok(ExitCode::SUCCESS)
}

fn print_tree(snapshots: Snapshots<'_>, output: Output) -> Result<()> {
    fn human(snapshots: Snapshots<'_>, output: Output, out: &mut dyn Write) -> Result<()> {
        let mut snapshots = snapshots.peekable();

        while let Some(r) = snapshots.next() {
            let snapshot = r.context("cannot list snapshots")?;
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

            match output {
                Output::HumanPretty => {
                    let style = match snapshot.state() {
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

                    write!(
                        out,
                        "{}{}{}",
                        style.prefix(),
                        snapshot.name(),
                        style.suffix()
                    )?;
                }

                Output::Human => {
                    write!(out, "{}", snapshot.name())?;
                }

                Output::Machine => {
                    unreachable!()
                }
            }

            writeln!(out)?;
        }

        Ok(())
    }

    fn machine(snapshots: Snapshots<'_>, _output: Output, out: &mut dyn Write) -> Result<()> {
        for snapshot in snapshots {
            let snapshot = snapshot.context("cannot list snapshots")?;

            writeln!(
                out,
                "{} {} {} {}",
                snapshot.name(),
                snapshot.level().as_raw(),
                snapshot.ts(),
                snapshot.state()
            )?;
        }

        Ok(())
    }

    match output {
        Output::HumanPretty | Output::Human => human(snapshots, output, &mut std::io::stderr()),
        Output::Machine => machine(snapshots, output, &mut std::io::stdout()),
    }
}
