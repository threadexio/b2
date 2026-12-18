use std::io;

use thiserror::Error;

use super::snapshot;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Error)]
#[error(transparent)]
pub struct VolumeError(VolumeErrorRepr);

#[derive(Debug, Error)]
enum VolumeErrorRepr {
    #[error("volume database: {0}")]
    Database(rusqlite::Error),

    #[error("filesystem: {0}")]
    Filesystem(io::Error),
}

impl VolumeError {
    pub(crate) fn database(x: rusqlite::Error) -> Self {
        Self(VolumeErrorRepr::Database(x))
    }

    pub(crate) fn filesystem(x: io::Error) -> Self {
        Self(VolumeErrorRepr::Filesystem(x))
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Error)]
pub enum OpenError {
    #[error("volume is locked")]
    Locked,

    #[error(transparent)]
    Volume(VolumeError),
}

#[derive(Debug, Error)]
pub enum SnapshotError {
    #[error("snapshot must be promoted")]
    Promote(snapshot::Level),

    #[error(transparent)]
    Volume(VolumeError),
}
