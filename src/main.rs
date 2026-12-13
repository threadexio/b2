#[macro_use]
extern crate tracing;

use std::process::ExitCode;

///////////////////////////////////////////////////////////////////////////////

mod private {
    pub trait Sealed {}
}

#[macro_use]
mod util;

mod btrfs;
mod cli;
mod config;
mod remote;
mod volume;

///////////////////////////////////////////////////////////////////////////////

fn main() -> ExitCode {
    cli::run()
}
