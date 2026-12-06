use std::io::{self, Write};

use crate::volume::snapshot::Metadata;

///////////////////////////////////////////////////////////////////////////////

pub trait Remote<'a> {
    type Upload: Write + 'a;

    fn upload(&'a self, snapshot: &Metadata) -> io::Result<Self::Upload>;
}

///////////////////////////////////////////////////////////////////////////////

pub mod any;
pub use self::any::Any;

pub mod file;
pub use self::file::File;
