use std::io::Write;
use std::str::FromStr;
use std::{io, thread};

use anyhow::{Context, Result, bail};
use common::thread::ScopedJoinSet;
use jiff::{Span, Timestamp, ZonedDateTime};
use leon::Template;
use volume::snapshot::Level;
use volume::{Snapshot, SnapshotError, Volume};

use crate::config::{self};
use crate::remote::{self, Remote};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Clone, Copy)]
pub struct CliTimestamp(pub Timestamp);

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

impl From<CliTimestamp> for Timestamp {
    fn from(x: CliTimestamp) -> Self {
        x.0
    }
}

///////////////////////////////////////////////////////////////////////////////

self_cell::self_cell!(
    pub struct OwnedTemplate {
        owner: String,
        #[not_covariant]
        dependent: Template,
    }

    impl {Debug}
);

impl OwnedTemplate {
    pub fn parse(source: String) -> Result<Self> {
        Self::try_new(source, |s| Template::parse(s).map_err(Into::into))
    }

    pub fn render(&self, values: &dyn leon::Values) -> Result<String, leon::RenderError> {
        self.with_dependent(|_source, template| template.render(values))
    }
}

///////////////////////////////////////////////////////////////////////////////

pub fn take_snapshot(volume: &Volume, mut level: Level) -> Result<Snapshot<'_>> {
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

                _ => {
                    break Err(e).with_context(|| {
                        format!("cannot snapshot volume '{}'", volume.path().display())
                    });
                }
            },
        }
    }
}

pub fn upload_snapshot_to_remotes<'a, I>(
    snapshot: &'a mut Snapshot<'_>,
    remotes: I,
    volume: &'a config::Volume,
) -> Result<()>
where
    I: IntoIterator<Item = &'a Remote>,
{
    let mut secured = false;
    thread::scope(|scope| {
        let mut js = ScopedJoinSet::new();

        for remote in remotes {
            js.spawn(scope, {
                let metadata = remote::Metadata { volume, snapshot };

                let snapshot_stream = snapshot.stream().incremental(true).finish();

                move || {
                    error_span!("remote", name = remote.name()).in_scope(|| {
                        (
                            remote,
                            try2!({
                                let mut snapshot_stream =
                                    snapshot_stream.context("cannot stream snapshot")?;

                                let mut remote_stream = remote
                                    .upload(&metadata)
                                    .context("cannot open remote stream")?;

                                io::copy(&mut snapshot_stream, &mut remote_stream)?;
                                remote_stream.flush()?;

                                Result::<_>::Ok(())
                            }),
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

    Ok(())
}
