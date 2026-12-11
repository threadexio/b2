use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;
use magic_args::{Extend, Mut, apply};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::config::Config;

///////////////////////////////////////////////////////////////////////////////

pub mod snapshot;
pub mod tree;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Parser)]
pub struct Args {
    #[clap(
        long,
        help = "Set the maximum logging level.",
        value_name = "LOG_LEVEL",
        default_value = DEFAULT_LOG_LEVEL,
    )]
    log_level: LogLevel,

    #[clap(
        long,
        help = "Path to the configuration file.",
        value_name = "FILE",
        default_value = DEFAULT_CONFIG_PATH,
        value_hint = clap::ValueHint::FilePath
    )]
    config: PathBuf,

    #[clap(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, clap::ValueEnum)]
pub enum LogLevel {
    None,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    Snapshot(snapshot::Args),
    Tree(tree::Args),
}

const DEFAULT_LOG_LEVEL: &str = cfg_select! {
    debug_assertions => "trace",
    _ => "info",
};

const DEFAULT_CONFIG_PATH: &str = cfg_select! {
    debug_assertions => "b2.toml",
    _ => "/etc/b2.toml",
};

///////////////////////////////////////////////////////////////////////////////

pub fn run() -> ExitCode {
    let args = Args::parse();

    tracing_subscriber::registry()
        .with(match args.log_level {
            LogLevel::None => LevelFilter::OFF,
            LogLevel::Error => LevelFilter::ERROR,
            LogLevel::Warn => LevelFilter::WARN,
            LogLevel::Info => LevelFilter::INFO,
            LogLevel::Debug => LevelFilter::DEBUG,
            LogLevel::Trace => LevelFilter::TRACE,
        })
        .with(
            tracing_subscriber::fmt::layer()
                .compact()
                .with_writer(std::io::stderr),
        )
        .init();

    debug!(args = &format_args!("{args:#?}"));

    fn run2(args: Args) -> Result<ExitCode> {
        let config = Config::read(&args.config).context("cannot read config")?;
        debug!(config = &format_args!("{config:#?}"));

        let all = (&args, Mut::from(config));
        match args.command {
            Command::Snapshot(ref x) => apply(snapshot::run, all.extend(x)),
            Command::Tree(ref x) => apply(tree::run, all.extend(x)),
        }
    }

    run2(args).unwrap_or_else(|e| {
        error!("{e:#}");
        ExitCode::FAILURE
    })
}
