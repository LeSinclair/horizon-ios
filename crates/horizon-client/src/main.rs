//! Horizon: native Rust client for Minecraft Java Edition 26.3 gameplay.
#![forbid(unsafe_code)]
mod game;

use horizon_client::{crash, logging};

#[global_allocator]
static ALLOCATOR: horizon_threads::Allocator = horizon_threads::Allocator;

/// The mod API level this game serves, kept in the program for the launcher
/// to read without running it (`horizon_mods::api_level::MARK`). `main`
/// reads it, so the linker keeps it.
static MOD_API_LEVEL: [u8; 27] = horizon_mods::api_level::MARK;

fn main() {
    horizon_threads::configure_allocator();
    std::hint::black_box(&MOD_API_LEVEL);
    horizon_client::telemetry::mark_start();
    #[cfg(target_os = "ios")]
    ios_folders();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let game_args = args.iter().take_while(|a| *a != "--dedicated");
    let help = game_args
        .clone()
        .any(|a| a == "--help" || a == "-h" || a == "--launch-api");
    // --home before the log opens in it.
    if let Some(dir) = game_args.clone().skip_while(|a| *a != "--home").nth(1) {
        logging::set_game_home(std::path::absolute(dir).unwrap_or_else(|_| dir.into()));
    }
    // The dedicated server logs in its own folder (--game-dir's), as vanilla's does; the game in its home.
    let (home, side, thread) = if args.iter().any(|a| a == "--dedicated") {
        let folder = game_args
            .clone()
            .skip_while(|a| *a != "--game-dir" && *a != "--gameDir")
            .nth(1)
            .and_then(|dir| std::path::absolute(dir).ok())
            .unwrap_or_else(|| ".".into());
        (folder, "server", "Server thread")
    } else {
        (logging::game_home(), "client", "Render thread")
    };
    if !help {
        logging::init(&home, thread);
        // The log's first line names the build, so a bug report that carries the log says which one it was.
        log::info!("Horizon {}", crash::version());
        crash::install(home.clone(), side);
    }
    raise_open_file_limit();
    if let Err(error) = game::run() {
        // A bad command line is the caller's mistake, not a crash: no report.
        let usage = error.is::<game::UsageError>();
        log::error!("Horizon: {error}");
        logging::flush();
        // The report's path is the last line on stderr (crash::SAVED_LINE).
        if !help && !usage {
            crash::report_error(&home, side, &*error);
        }
        // Started from Explorer, the console window closes with the game:
        // keep the message on screen until it is read.
        #[cfg(windows)]
        if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            eprintln!("Press Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        std::process::exit(if usage {
            game::exit_code::USAGE
        } else {
            game::exit_code::ERROR
        });
    }
    logging::flush();
}

/// iPhone and iPad: the app's Documents folder (shown in the Files app, so saves, options and the
/// prepared resources can be copied in and out) is the game folder and holds the logs. iOS sets
/// HOME to the app's container.
#[cfg(target_os = "ios")]
fn ios_folders() {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let documents = std::path::PathBuf::from(home).join("Documents");
    let _ = std::fs::create_dir_all(&documents);
    // The folders players drop things into with the Files app (On My iPhone › Horizon), made up
    // front so they are there to find: resource packs, shader packs, worlds; and screenshots.
    for folder in ["resourcepacks", "shaderpacks", "saves", "screenshots"] {
        let _ = std::fs::create_dir_all(documents.join(folder));
    }
    logging::set_game_home(documents.clone());
    let _ = std::env::set_current_dir(&documents);
    // The credits and licenses the app carries (`Credits/` in the app), where the Files app
    // shows them: On My iPhone › Horizon › Credits.
    if let Some(bundled) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("Credits")))
        && let Ok(files) = std::fs::read_dir(&bundled)
    {
        let shown = documents.join("Credits");
        let _ = std::fs::create_dir_all(&shown);
        for file in files.flatten() {
            let _ = std::fs::copy(file.path(), shown.join(file.file_name()));
        }
    }
    // The game's sound mixes with a call or music in another app instead of stopping it.
    horizon_ios::mix_audio_with_others();
    // A start from a home screen quick action (Continue World, Join Server) is told at launch.
    horizon_ios::early_setup();
    // Minecraft's SRV redirects (hypixel.net leads to mc.hypixel.net) through the system's
    // resolver: an app can't read the name servers from /etc/resolv.conf here.
    horizon_protocol::set_system_srv_query(horizon_ios::dns_query_srv);
}

/// The JVM raises its open-file limit to the hard limit as it starts
/// (`-XX:+MaxFDLimit`, on by default), so a vanilla server may hold as many
/// sockets and region files as the host allows, not the soft default (often
/// 1024 in a container). The same here; macOS caps it at `OPEN_MAX`, as the
/// JVM does there.
fn raise_open_file_limit() {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let limit = getrlimit(Resource::Nofile);
        let hard = if cfg!(target_os = "macos") {
            Some(limit.maximum.map_or(10_240, |h| h.min(10_240)))
        } else {
            limit.maximum
        };
        let raised = match (limit.current, hard) {
            (Some(soft), Some(hard)) => hard > soft,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if raised {
            let to = Rlimit {
                current: hard,
                maximum: limit.maximum,
            };
            match setrlimit(Resource::Nofile, to) {
                Ok(()) => log::info!(
                    "Open file limit raised from {:?} to {hard:?}",
                    limit.current
                ),
                Err(e) => log::warn!("Open file limit stays at {:?}: {e}", limit.current),
            }
        }
    }
}
