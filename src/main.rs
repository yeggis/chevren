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
    /// Forget the cached subtitles of this video/language and regenerate them
    #[arg(long)]
    refresh: bool,
    /// Redo only the Whisper part; caption-derived lines are kept
    #[arg(long)]
    refresh_whisper: bool,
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
    /// Remove a video (or one language with --lang); takes an id, URL or file
    Rm {
        target: String,
        #[arg(long, value_name = "LANG")]
        lang: Option<String>,
    },
    /// Delete all cached subtitles
    Clear {
        /// Do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
    /// Print the cache directory of a video
    Path { target: String },
    /// Copy a cached subtitle file out
    Export {
        target: String,
        #[arg(long, value_name = "LANG")]
        lang: String,
        out: std::path::PathBuf,
    },
    /// Swap the previous version (.prev.srt) back in
    Restore {
        target: String,
        #[arg(long, value_name = "LANG")]
        lang: String,
    },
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

fn io_fail(e: std::io::Error) -> ExitCode {
    fail(format!("dosya hatası: {e}"))
}

fn confirm(question: &str) -> bool {
    use std::io::Write;
    eprint!("{question} ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).is_ok()
        && matches!(
            line.trim().to_lowercase().as_str(),
            "y" | "yes" | "e" | "evet"
        )
}

fn cache_command(action: CacheAction) -> ExitCode {
    use std::io::IsTerminal;
    let cache = Cache::new(Cache::default_root());
    let result: std::io::Result<()> = (|| {
        match action {
            CacheAction::List => {
                let rows = cache.listing()?;
                if rows.is_empty() {
                    eprintln!("{}", messages::INFO_CACHE_EMPTY);
                } else {
                    print!("{}", chevren::cache::format_listing(&rows));
                }
            }
            CacheAction::Rm { target, lang } => {
                let id = cache.resolve_id(&target)?;
                let r = cache.rm(&id, lang.as_deref())?;
                if r.whole_video {
                    println!("{}", messages::info_cache_removed_video(&id));
                } else {
                    println!(
                        "{}",
                        messages::info_cache_removed_files(&id, &r.files.join(", "))
                    );
                }
            }
            CacheAction::Clear { yes } => {
                if !yes && std::io::stdin().is_terminal() && !confirm(messages::CACHE_ASK_CLEAR) {
                    eprintln!("{}", messages::INFO_CACHE_ABORTED);
                    return Ok(());
                }
                let n = cache.clear()?;
                eprintln!("{}: {n}", messages::INFO_CACHE_CLEARED);
            }
            CacheAction::Path { target } => {
                let id = cache.resolve_id(&target)?;
                println!("{}", cache.video_dir_of(&id).display());
            }
            CacheAction::Export { target, lang, out } => {
                let id = cache.resolve_id(&target)?;
                cache.export(&id, &lang, &out)?;
                println!(
                    "{}",
                    messages::info_cache_exported(&lang, &out.display().to_string())
                );
            }
            CacheAction::Restore { target, lang } => {
                let id = cache.resolve_id(&target)?;
                let complete = cache.restore(&id, &lang)?;
                println!("{}", messages::info_cache_restored(&id, &lang, complete));
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fail(e),
        Err(e) => io_fail(e),
    }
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
        Some(Command::Cache { action }) => cache_command(action),
        None => {
            let Some(input) = cli.input else {
                let _ = Cli::command().print_help();
                return ExitCode::from(2);
            };
            let opts = RunOptions {
                no_play: cli.no_play,
                from: cli.from,
                to: cli.to,
                refresh: cli.refresh,
                refresh_whisper: cli.refresh_whisper,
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
