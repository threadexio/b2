use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use module::Merge;
use module::types::Overridable;
use serde::Deserialize;

use crate::{remote, volume};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Config {
    pub remotes: HashMap<String, remote::Remote>,
    pub volumes: HashMap<String, volume::Volume>,
}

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
                .map(remote::Remote::try_from)
                .map(|remote| remote.map(|x| (x.name().to_owned(), x)))
                .collect::<Result<_>>()?,

            volumes: x
                .volumes
                .into_iter()
                .filter(|(_, volume)| volume.enable.as_deref().copied().unwrap_or(true))
                .map(|(name, volume)| (name, volume.inner))
                .map(volume::Volume::try_from)
                .map(|volume| volume.map(|x| (x.name().to_owned(), x)))
                .collect::<Result<_>>()?,
        })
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
        pub volumes: HashMap<String, Volume>,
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

        #[serde(flatten)]
        pub inner: volume::Config,
    }
}
