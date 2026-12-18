use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use magic_args::{Extend, Mut, apply};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::config::Config;

///////////////////////////////////////////////////////////////////////////////

pub mod gc;
pub mod repair;
pub mod snapshot;
pub mod tree;

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug, Parser)]
#[clap(
    name = env!("CARGO_BIN_NAME"),
    version = env!("CARGO_PKG_VERSION"),
    author = env!("CARGO_PKG_AUTHORS"),
    about = env!("CARGO_PKG_DESCRIPTION").trim()
)]
pub struct Args {
    #[clap(
        long,
        help = "Set the maximum logging level.",
        value_name = "LOG_LEVEL",
        default_value = DEFAULT_LOG_LEVEL,
        require_equals = true,
        global = true,
    )]
    pub log_level: LogLevel,

    #[clap(
        long,
        help = "When to use colored output.",
        value_name = "WHEN",
        default_value = "auto",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "auto",
        global = true,
    )]
    pub color: Color,

    #[clap(short, long, help = "Use a machine-friendly output format.")]
    pub porcelain: bool,

    #[clap(
        long,
        help = "Path to the configuration file.",
        value_name = "FILE",
        default_value = DEFAULT_CONFIG_PATH,
        value_hint = clap::ValueHint::FilePath,
        global = true,
    )]
    pub config: PathBuf,

    #[clap(subcommand)]
    pub command: Command,

    #[clap(skip)]
    pub output: Output,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum LogLevel {
    None,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum Color {
    Auto,
    Never,
    Always,
}

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    Gc(gc::Args),
    Repair(repair::Args),
    Snapshot(snapshot::Args),
    Tree(tree::Args),
}

#[derive(Debug, Default, Clone, Copy)]
pub enum Output {
    HumanPretty,
    #[default]
    Human,
    Machine,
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
    let mut args = Args::parse();

    args.output = match (args.color, args.porcelain) {
        (_, true) => Output::Machine,
        (Color::Auto, false) => {
            if !std::io::stdout().is_terminal() {
                Output::Machine
            } else if std::io::stderr().is_terminal() {
                Output::HumanPretty
            } else {
                Output::Human
            }
        }
        (Color::Always, false) => Output::HumanPretty,
        (Color::Never, false) => Output::Human,
    };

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
                .with_writer(std::io::stderr)
                .with_ansi(matches!(args.output, Output::HumanPretty))
                .with_ansi_sanitization(false),
        )
        .init();

    debug!(args = &format_args!("{args:#?}"));

    fn run2(args: Args) -> Result<ExitCode> {
        let config = Config::read(&args.config)?;
        debug!(config = &format_args!("{config:#?}"));

        let all = (&args, Mut::from(config));
        match args.command {
            Command::Gc(ref x) => apply(gc::run, all.extend(x)),
            Command::Repair(ref x) => apply(repair::run, all.extend(x)),
            Command::Snapshot(ref x) => apply(snapshot::run, all.extend(x)),
            Command::Tree(ref x) => apply(tree::run, all.extend(x)),
        }
    }

    run2(args).unwrap_or_else(|e| {
        error!("{e:#}");
        ExitCode::FAILURE
    })
}
