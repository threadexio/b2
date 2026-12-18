use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use module::Merge;
use module::types::{Ordered, Overridable};
use serde::Deserialize;

use crate::remote::{self, Remote};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Config {
    pub remotes: HashMap<String, Remote>,
    pub volumes: HashMap<PathBuf, Volume>,
}

impl Config {
    pub fn remote(&self, name: &str) -> Result<&Remote> {
        self.remotes
            .get(name)
            .with_context(|| format!("remote '{}' is not defined", name))
    }

    pub fn volume(&self, path: &Path) -> Result<&Volume> {
        let path2 = fs::canonicalize(path);
        let path2 = path2.as_deref().unwrap_or(path);

        self.volumes
            .get(path2)
            .with_context(|| format!("volume '{}' is not defined", path.display()))
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Volume {
    pub path: PathBuf,
    pub remotes: Vec<String>,
}

impl Volume {
    pub fn open(&self) -> Result<volume::Volume> {
        volume::Volume::open(&self.path)
            .with_context(|| format!("cannot open volume '{}'", self.path.display()))
    }
}

///////////////////////////////////////////////////////////////////////////////

impl Config {
    pub fn read(path: &Path) -> Result<Self> {
        let x: file::Config = module_util::file::toml([path.to_path_buf()])
            .map_err(anyhow::Error::from)?
            .expect("at least one path given");

        Ok(Self {
            remotes: x
                .remotes
                .into_iter()
                .filter(|(_, remote)| remote.enable.as_deref().copied().unwrap_or(true))
                .map(|(name, remote)| (name, remote.inner))
                .map(Remote::try_from)
                .map(|remote| remote.map(|x| (x.name().to_owned(), x)))
                .collect::<Result<_>>()?,

            volumes: x
                .volumes
                .into_iter()
                .filter(|volume| volume.enable.as_deref().copied().unwrap_or(true))
                .map(Volume::try_from)
                .map(|volume| volume.map(|x| (x.path.clone(), x)))
                .collect::<Result<_>>()?,
        })
    }
}

impl TryFrom<file::Volume> for Volume {
    type Error = anyhow::Error;

    fn try_from(x: file::Volume) -> Result<Self, Self::Error> {
        use anyhow::Context;

        let path = x
            .path
            .map(Overridable::into_value)
            .context("missing 'path'")?;

        try2!({
            let path = fs::canonicalize(&path)?;

            Result::<_>::Ok(Self {
                path,

                remotes: x
                    .remotes
                    .map(Overridable::into_value)
                    .map(Ordered::into_value)
                    .context("missing 'remotes'")?,
            })
        })
        .with_context(|| format!("volume '{}'", path.display()))
    }
}

///////////////////////////////////////////////////////////////////////////////

mod file {
    use super::*;

    #[derive(Debug, Deserialize, Merge)]
    #[serde(rename_all = "kebab-case")]
    pub struct Config {
        #[serde(default, rename = "remote")]
        pub remotes: HashMap<String, Remote>,

        #[serde(default, rename = "volume")]
        pub volumes: Vec<Volume>,
    }

    #[derive(Debug, Deserialize, Merge)]
    #[serde(rename_all = "kebab-case")]
    pub struct Remote {
        pub enable: Option<Overridable<bool>>,

        #[serde(flatten)]
        pub inner: remote::Config,
    }

    #[derive(Debug, Deserialize, Merge)]
    #[serde(rename_all = "kebab-case")]
    pub struct Volume {
        pub enable: Option<Overridable<bool>>,
        pub path: Option<Overridable<PathBuf>>,
        pub remotes: Option<Overridable<Ordered<Vec<String>>>>,
    }
}
