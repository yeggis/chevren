use std::process::ExitCode;

use chevren::app::{Deps, Outcome, RunOptions, run_until};
use chevren::cache::Cache;
use chevren::config::Config;
use chevren::messages;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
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
    /// Start playing this many seconds into the video
    #[arg(long, value_name = "SEC")]
    start: Option<u64>,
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
    /// Register chevren:// links with the system (Linux); --watch sets up the clipboard watcher service
    Setup {
        /// Undo the registration
        #[arg(long)]
        remove: bool,
        /// Manage the clipboard watcher systemd user service instead
        #[arg(long)]
        watch: bool,
    },
    /// List and delete chevren's personal data (cache, models, config, setup files)
    UninstallData {
        /// Do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
    /// Offer to translate YouTube links copied to the clipboard (Linux, Wayland)
    Watch,
    #[command(hide = true)]
    WatchHook,
    /// Show today's requests, limits, remaining requests and quota reset time per model
    #[command(alias = "kota")]
    Usage {
        /// Print machine-readable JSON (stable schema, see `usage` module docs)
        #[arg(long)]
        json: bool,
    },
    /// Open the desktop window
    #[cfg(feature = "gui")]
    Gui {
        /// Video URL to open
        input: Option<String>,
        /// Developer spike: play a local file in the embedded player
        #[arg(long, hide = true, value_name = "FILE")]
        dev_play: Option<String>,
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

/// Reports a failure; when started from a browser link there is no terminal,
/// so the message also goes to a desktop notification.
fn fail_for(input: Option<&str>, msg: impl std::fmt::Display) -> ExitCode {
    use std::io::IsTerminal;
    let text = msg.to_string();
    if input.is_some_and(chevren::link::is_chevren_link)
        && !std::io::stdout().is_terminal()
        && chevren::setup::in_path("notify-send")
    {
        let _ = std::process::Command::new("notify-send")
            .args(chevren::watch::notify_text_args(&text))
            .status();
    }
    fail(text)
}

fn io_fail(e: std::io::Error) -> ExitCode {
    fail(messages::err_io(&e))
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
    if matches!(action, CacheAction::Clear { yes: false }) && !std::io::stdin().is_terminal() {
        return fail(messages::mx().cache_clear_needs_yes);
    }
    let cache = Cache::new(Cache::default_root());
    let result: std::io::Result<()> = (|| {
        match action {
            CacheAction::List => {
                let rows = cache.listing()?;
                if rows.is_empty() {
                    eprintln!("{}", messages::mx().info_cache_empty);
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
                if !yes && !confirm(messages::mx().cache_ask_clear) {
                    eprintln!("{}", messages::mx().info_cache_aborted);
                    return Ok(());
                }
                let n = cache.clear()?;
                eprintln!("{}: {n}", messages::mx().info_cache_cleared);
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
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput
            ) =>
        {
            fail(e)
        }
        Err(e) => io_fail(e),
    }
}

fn usage_command(json: bool) -> ExitCode {
    use chevren::translate::limit::{Ledger, now_unix};
    let path = Config::default_path();
    if !path.exists() {
        return fail(chevren::config::ConfigError::NoEngine);
    }
    let cfg = match Config::load_or_init(&path) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let ledger = Ledger::new(Some(
        Cache::default_root().join(chevren::translate::chain::USAGE_FILE),
    ));
    let mut report = chevren::usage::build_report(&cfg.engines, &ledger, now_unix());
    chevren::usage::attach_quality(&mut report, &cfg.source_lang, &cfg.target_lang);
    if json {
        println!("{}", chevren::usage::to_json(&report));
    } else {
        print!("{}", chevren::usage::format_table(&report, &chrono::Local));
    }
    ExitCode::SUCCESS
}

fn uninstall_data(yes: bool) -> ExitCode {
    use chevren::uninstall as u;
    use std::io::IsTerminal;
    let Some(l) = u::Locations::from_env() else {
        return fail(messages::mx().err_setup_no_home);
    };
    let items = u::plan(&l);
    let mime_has = std::fs::read_to_string(&l.mimeapps)
        .map(|t| u::strip_mime_lines(&t).1)
        .unwrap_or(false);
    if items.is_empty() && !mime_has {
        eprintln!("{}", messages::mx().uninstall_nothing);
        return ExitCode::SUCCESS;
    }
    eprintln!("{}", messages::mx().uninstall_header);
    eprint!("{}", u::format_plan(&items));
    if mime_has {
        eprintln!("  {:<14} {:>9}  {}", "mimeapps", "-", l.mimeapps.display());
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            return fail(messages::mx().uninstall_needs_yes);
        }
        if !confirm(messages::mx().uninstall_ask) {
            eprintln!("{}", messages::mx().info_cache_aborted);
            return ExitCode::SUCCESS;
        }
    }
    // Stop the watcher service before its unit file goes away.
    if items.iter().any(|i| i.label == "systemd unit") && chevren::setup::in_path("systemctl") {
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "disable", "--now", chevren::setup::SERVICE_FILE])
            .status();
    }
    match u::execute(&l, &items) {
        Ok((n, mime)) => {
            if items.iter().any(|i| i.label == "systemd unit")
                && chevren::setup::in_path("systemctl")
            {
                let _ = std::process::Command::new("systemctl")
                    .args(["--user", "daemon-reload"])
                    .status();
            }
            if mime {
                eprintln!("{}", messages::mx().uninstall_mime_cleaned);
            }
            eprintln!("{}", messages::uninstall_done(n));
            eprintln!("{}", messages::mx().uninstall_package_hint);
            ExitCode::SUCCESS
        }
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => fail(e),
        Err(e) => io_fail(e),
    }
}

/// The interface language: `app.toml` when it can be read, otherwise the
/// system language (an unreadable file never breaks the command line).
fn init_language() {
    let choice = chevren::app_settings::AppSettings::load(
        &chevren::app_settings::AppSettings::path_beside(&Config::default_path()),
    )
    .map(|s| s.ui_lang)
    .unwrap_or_default();
    chevren::i18n::set(choice);
}

#[tokio::main]
async fn main() -> ExitCode {
    init_language();
    // The `--help` description follows the interface language, so it is set at
    // run time (after the language is known) rather than in the derive.
    let matches = Cli::command().about(messages::mx().about).get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(c) => c,
        Err(e) => e.exit(),
    };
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
                        eprintln!("{}: {}", messages::mx().info_model_ready, p.display());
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
        Some(Command::Usage { json }) => usage_command(json),
        Some(Command::UninstallData { yes }) => uninstall_data(yes),
        #[cfg(feature = "gui")]
        Some(Command::Gui { input, dev_play }) => chevren::gui::run_gui_dev(input, dev_play),
        Some(Command::WatchHook) => {
            chevren::watch::run_hook();
            ExitCode::SUCCESS
        }
        Some(Command::Watch) => {
            let cache = Cache::new(Cache::default_root());
            match chevren::watch::run_watch(move |id| cache.read_meta(id).map(|m| m.title)).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(e),
            }
        }
        Some(Command::Setup { remove, watch }) => match chevren::setup::run_setup(watch, remove) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(e),
        },
        None => {
            let Some(input) = cli.input else {
                #[cfg(feature = "gui")]
                return chevren::gui::run_gui(None);
                #[cfg(not(feature = "gui"))]
                {
                    let _ = Cli::command().print_help();
                    return ExitCode::from(2);
                }
            };
            let (input, link_start) = if chevren::link::is_chevren_link(&input) {
                match chevren::link::parse_chevren_url(&input) {
                    // Browser links always go to the window: the running one,
                    // or a new one that opens with the link.
                    #[cfg(feature = "gui")]
                    Ok(_) => {
                        if chevren::gui::single::try_forward(&input) {
                            return ExitCode::SUCCESS;
                        }
                        return chevren::gui::run_gui(Some(input));
                    }
                    #[cfg(not(feature = "gui"))]
                    Ok(r) => (r.url, Some(r.start_secs)),
                    Err(e) => return fail_for(Some(&input), e),
                }
            } else {
                (input, None)
            };
            // A plain URL joins the running window; with options, or when no
            // window runs, it stays a command-line run.
            #[cfg(feature = "gui")]
            if cli.from.is_none()
                && cli.to.is_none()
                && cli.start.is_none()
                && !cli.no_play
                && !cli.refresh
                && !cli.refresh_whisper
                && chevren::gui::single::try_forward(&input)
            {
                return ExitCode::SUCCESS;
            }
            let from_link = link_start.is_some();
            let opts = RunOptions {
                no_play: cli.no_play,
                from: cli.from,
                to: cli.to,
                refresh: cli.refresh,
                refresh_whisper: cli.refresh_whisper,
                start_secs: cli.start.or(link_start).unwrap_or(0),
                events: None,
                pin_model: None,
            };
            // SIGTERM/SIGINT/SIGHUP (Ctrl-C on Windows) end the run like
            // closing mpv does; a failed registration only loses that.
            let signal_code = std::cell::Cell::new(chevren::shutdown::EXIT_SIGINT);
            let signal = chevren::shutdown::listen().ok();
            let stop = async {
                match signal {
                    Some(s) => signal_code.set(s.await),
                    None => std::future::pending().await,
                }
            };
            match run_until(&input, opts, &Deps::real(), stop).await {
                Ok(Outcome::Finished(report)) => {
                    if report.untranslated > 0 {
                        eprintln!(
                            "{}: {}",
                            messages::mx().info_untranslated,
                            report.untranslated
                        );
                    }
                    ExitCode::SUCCESS
                }
                Ok(Outcome::Interrupted) => {
                    eprintln!("{}", messages::mx().info_interrupted);
                    // Not a normal return: the runtime would wait for a
                    // blocking Whisper thread to finish its window.
                    std::process::exit(i32::from(signal_code.get()));
                }
                Err(e) => fail_for(from_link.then_some("chevren://"), e.user_message()),
            }
        }
    }
}
