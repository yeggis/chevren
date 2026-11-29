use std::process::ExitCode;

use chevren::app::{Deps, RunOptions, run};
use chevren::cache::Cache;
use chevren::config::Config;
use chevren::messages;
use clap::{CommandFactory, Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = messages::ABOUT, args_conflicts_with_subcommands = true)]
struct Cli {
    /// Video URL (or anything yt-dlp accepts)
    input: Option<String>,
    /// Translate and write subtitles without opening a player
    #[arg(long)]
    no_play: bool,
    /// Source language code (overrides config)
    #[arg(long, value_name = "LANG")]
    from: Option<String>,
    /// Target language code (overrides config)
    #[arg(long, value_name = "LANG")]
    to: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Manage the subtitle cache
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },
    /// Configuration helpers
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Manage Whisper speech models
    Model {
        #[command(subcommand)]
        action: ModelAction,
    },
}

#[derive(Subcommand)]
enum ModelAction {
    /// List available models and whether they are installed
    List,
    /// Download a model
    Get { name: String },
    /// Print the path of a model file (default model when omitted)
    Path { name: Option<String> },
}

#[derive(Subcommand)]
enum CacheAction {
    /// List cached videos
    List,
    /// Delete all cached subtitles
    Clear,
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Print the config file path
    Path,
}

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("chevren: {msg}");
    ExitCode::from(1)
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Config {
            action: ConfigAction::Path,
        }) => {
            println!("{}", Config::default_path().display());
            ExitCode::SUCCESS
        }
        Some(Command::Model { action }) => {
            use chevren::asr::model;
            match action {
                ModelAction::List => {
                    print!("{}", model::format_list(&model::models_dir()));
                    ExitCode::SUCCESS
                }
                ModelAction::Get { name } => match model::download(&name).await {
                    Ok(p) => {
                        eprintln!("{}: {}", messages::INFO_MODEL_READY, p.display());
                        ExitCode::SUCCESS
                    }
                    Err(e) => fail(e),
                },
                ModelAction::Path { name } => {
                    let name = name.unwrap_or_else(|| model::DEFAULT_MODEL.to_string());
                    match model::lookup(&name) {
                        Ok(info) => {
                            println!(
                                "{}",
                                model::model_path_in(&model::models_dir(), info).display()
                            );
                            ExitCode::SUCCESS
                        }
                        Err(e) => fail(e),
                    }
                }
            }
        }
        Some(Command::Cache { action }) => {
            let cache = Cache::new(Cache::default_root());
            match action {
                CacheAction::List => match cache.list() {
                    Ok(entries) if entries.is_empty() => {
                        eprintln!("{}", messages::INFO_CACHE_EMPTY);
                        ExitCode::SUCCESS
                    }
                    Ok(entries) => {
                        for e in entries {
                            println!("{}\t{}", e.video_id, e.complete_langs.join(","));
                        }
                        ExitCode::SUCCESS
                    }
                    Err(e) => fail(format!("dosya hatası: {e}")),
                },
                CacheAction::Clear => match cache.clear() {
                    Ok(n) => {
                        eprintln!("{}: {n}", messages::INFO_CACHE_CLEARED);
                        ExitCode::SUCCESS
                    }
                    Err(e) => fail(format!("dosya hatası: {e}")),
                },
            }
        }
        None => {
            let Some(input) = cli.input else {
                let _ = Cli::command().print_help();
                return ExitCode::from(2);
            };
            let opts = RunOptions {
                no_play: cli.no_play,
                from: cli.from,
                to: cli.to,
            };
            match run(&input, opts, &Deps::real()).await {
                Ok(report) => {
                    if report.untranslated > 0 {
                        eprintln!("{}: {}", messages::INFO_UNTRANSLATED, report.untranslated);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e.user_message()),
            }
        }
    }
}
