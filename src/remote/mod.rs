use std::fmt::Debug;
use std::io::{self, Write};
use std::ops::{Deref, DerefMut};

use anyhow::{Context, Result};
use module::Merge;
use module::types::Overridable;
use serde::Deserialize;

///////////////////////////////////////////////////////////////////////////////

mod util;

pub mod any;
pub mod exec;
pub mod file;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Remote<T = any::Remote> {
    name: String,
    inner: T,
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Deserialize, Merge)]
#[serde(rename_all = "kebab-case")]
pub struct Config {
    pub name: Option<Overridable<String>>,

    #[serde(flatten)]
    pub inner: any::Config,
}

impl TryFrom<(String, Config)> for Remote {
    type Error = anyhow::Error;

    fn try_from((name, x): (String, Config)) -> Result<Self, Self::Error> {
        let name = x.name.map(Overridable::into_value).unwrap_or(name);

        try2!({
            Result::<_>::Ok(Self {
                name: name.clone(),

                inner: x.inner.try_into()?,
            })
        })
        .with_context(|| format!("remote '{name}'"))
    }
}

///////////////////////////////////////////////////////////////////////////////

impl<T> Remote<T> {
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl<T> Deref for Remote<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<T> DerefMut for Remote<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct Metadata<'a> {
    pub volume: &'a crate::config::Volume,
    pub snapshot: &'a volume::snapshot::Metadata,
}

impl<'a, T> Remote<T>
where
    T: RemoteImpl<'a>,
{
    pub fn upload(&'a self, metadata: &Metadata<'_>) -> io::Result<T::Upload> {
        self.inner.upload(metadata)
    }
}

mod private {
    use super::*;

    pub trait RemoteImpl<'a>: Debug {
        type Upload: Write + 'a;

        fn upload(&'a self, metadata: &Metadata<'_>) -> io::Result<Self::Upload>;
    }
}
use self::private::RemoteImpl;
