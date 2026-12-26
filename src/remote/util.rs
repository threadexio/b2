use std::borrow::Cow;
use std::collections::HashMap;

use anyhow::Result;

use crate::util::OwnedTemplate;

use super::Metadata;

///////////////////////////////////////////////////////////////////////////////

pub struct MetadataEnv<'a>(HashMap<&'static str, Cow<'a, str>>);

impl<'a> MetadataEnv<'a> {
    pub fn new(metadata: &Metadata<'a>) -> Self {
        let mut inner = HashMap::new();
        inner.insert("name", metadata.snapshot.name().into());
        inner.insert("level", metadata.snapshot.level().to_string().into());
        inner.insert("ts", metadata.snapshot.ts().to_string().into());
        inner.insert("path", metadata.snapshot.path().to_string_lossy());
        inner.insert("volume.path", metadata.volume.path.to_string_lossy());

        Self(inner)
    }

    pub fn render(&self, template: &OwnedTemplate) -> Result<String> {
        template.render(&self.0).map_err(Into::into)
    }
}
