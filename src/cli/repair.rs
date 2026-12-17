use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use magic_args::Mut;

use crate::config::Config;
use crate::remote::Remote;
use crate::util::*;
use crate::volume::ql::*;
use crate::volume::{Snapshot, snapshot};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, clap::Args)]
#[clap(about = "Repair the volume.")]
pub struct Args {
    #[clap(
        long,
        help = "Repair this volume.",
        value_name = "VOLUME",
        value_hint = clap::ValueHint::Unknown
    )]
    volume: String,

    #[clap(long, help = "Do not perform any changes.")]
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

    let env = Env {
        remotes,
        dry_run: args.dry_run,
    };

    for r in volume.query(all) {
        let snapshot = r.context("cannot list snapshots")?;

        let _guard = error_span!("repair", snapshot = snapshot.name()).entered();
        if let Err(e) = repair_snapshot(&env, snapshot) {
            error!("{e:#}");
        }
    }

    Ok(ExitCode::SUCCESS)
}

struct Env<'a> {
    remotes: Vec<&'a Remote>,
    dry_run: bool,
}

fn repair_snapshot(env: &Env<'_>, mut snapshot: Snapshot<'_>) -> Result<()> {
    loop {
        match snapshot.state() {
            snapshot::State::New => {
                // Nothing we can do now; the snapshot of the data was never
                // taken and now is too late for that. Log a warning and delete
                // it so it doesn't clog up the volume.
                warn!("snapshot was never taken");

                if !env.dry_run {
                    let _ = snapshot.delete();
                }

                return Ok(());
            }

            snapshot::State::Taken => {
                // The data was snapshotted at the specified time, it just
                // hasn't been uploaded yet.
                info!("re-uploading snapshot to remotes...");

                if !env.dry_run {
                    upload_snapshot_to_remotes(&mut snapshot, env.remotes.iter().copied())?;
                    continue;
                } else {
                    return Ok(());
                }
            }

            snapshot::State::Secured => {
                // Nothing to do; this is the ideal scenario.
                return Ok(());
            }

            snapshot::State::Failed => {
                // Nothing to do; this snapshot failed fatally for some unknown
                // reason. We cannot know what the reason was exactly or whether
                // it has since been fixed.
                bail!("snapshot has failed in the past; previous logs might indicate the reason")
            }
        }
    }
}
