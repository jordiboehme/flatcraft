//! `flatcraft` opens the window; `flatcraft mcp` serves the MCP tools on
//! stdin and stdout, headless or with the window (`--window`). In the MCP
//! modes stdout carries only the protocol; logs go to stderr.

// A release build on Windows is a GUI program, so a double-click opens no
// console window. See `attach_console` for the command line and for MCP.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use clap::Parser as _;
use flatcraft::cli::{Cli, Command};
use flatcraft::ui::FlatCraftApp;
use flatcraft_device::ProfileStore;
use flatcraft_engine::handwriting::Handwriter;
use flatcraft_engine::prefs::{self, Preferences};
use flatcraft_engine::session::Session;
use flatcraft_mcp::{OnChange, SharedSession, stdio};

const APP_ID: &str = "io.github.jordiboehme.flatcraft";
const ICON_PNG: &[u8] = include_bytes!("../../../assets/branding/icon-dark.png");

fn main() -> anyhow::Result<()> {
    #[cfg(all(windows, not(debug_assertions)))]
    attach_console();
    let cli = Cli::parse();
    // No console window to show an error in: a startup error or a crash
    // also opens a message box (the log on stderr stays).
    #[cfg(all(windows, not(debug_assertions)))]
    if cli.shows_error_dialogs() {
        return flatcraft::startup_error::guard(|| run(cli), flatcraft::startup_error::message_box);
    }
    run(cli)
}

fn run(cli: Cli) -> anyhow::Result<()> {
    let config_dir = prefs::config_dir();
    match cli.command {
        None => run_window(load_session(config_dir.clone(), true)?, config_dir, None),
        Some(Command::Mcp { window: false }) => run_headless(config_dir),
        Some(Command::Mcp { window: true }) => run_mcp_window(config_dir),
    }
}

/// A Windows GUI program starts without standard handles, unless the
/// program that starts it passes its own. An MCP client starts
/// `flatcraft mcp` with pipes for stdin and stdout, which Windows hands to
/// a GUI program like to any other, so those stay as they are. Only when
/// there is no stdout at all (started from a terminal, without a redirect)
/// does it attach to the terminal's console, so `--version`, `--help` and
/// the logs on stderr show up there. Started from Explorer there is no
/// console to attach to, and the call does nothing.
#[cfg(all(windows, not(debug_assertions)))]
fn attach_console() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    // SAFETY: both calls take plain values and only read or set the
    // console of this process.
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out.is_null() || out == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// The session with the presets in `<config_dir>/profiles` and the stored
/// preferences. It watches the preferences file, because another FlatCraft
/// process (a window or a headless `flatcraft mcp`) may change it.
fn load_session(config_dir: PathBuf, has_ui: bool) -> anyhow::Result<SharedSession> {
    let profiles = ProfileStore::load(&config_dir.join("profiles"))
        .context("cannot load the plotter and material profiles")?;
    // The first launch seeds File Output with no folder yet: its first
    // send picks one. FlatCraft never makes a folder on its own.
    flatcraft_engine::machines::Machines::seed_if_missing(&config_dir)
        .map_err(|e| anyhow::anyhow!("cannot write the machines: {e}"))?;
    let (prefs, warning) = Preferences::load_reporting(&config_dir);
    let mut session = Session::new(profiles, prefs, has_ui, config_dir);
    // A debug report writes the home folder as `~`.
    session.home_dir = flatcraft_engine::prefs::home_dir();
    // Texts use the fonts of this computer too. They load on a thread, so
    // the window opens at once; only the app ever reads them.
    session.set_fonts(flatcraft_import::text::library::FontLibrary::shipped_and_system());
    session.fonts().start_loading();
    // Only looks whether the file is there; the first line loads it.
    let exe = std::env::current_exe().ok();
    let model = std::env::var_os("FLATCRAFT_HANDWRITING_MODEL");
    let model = flatcraft::handwriting_model::handwriting_model(exe.as_deref(), model);
    session.handwriter = Arc::new(model.map_or_else(Handwriter::none, Handwriter::from_file));
    if let Some(w) = warning {
        // Already on stderr in full (never stdout, the MCP channel).
        session.note_prefs_warning(w);
    }
    session.watch_prefs_file();
    Ok(Arc::new(Mutex::new(session)))
}

/// `flatcraft mcp`: no window, the server on the main thread.
fn run_headless(config_dir: PathBuf) -> anyhow::Result<()> {
    let session = load_session(config_dir, false)?;
    stdio::serve(session, Arc::new(|| {}))
}

/// `flatcraft mcp --window`: the server on a background thread, the window
/// on the main thread (macOS needs that). The window belongs to the
/// person: when the client goes away, the server stops and the window
/// stays open, its agent pill reads "Agent disconnected" and a notice says
/// so (`stdio::serve_window`). Closing the window ends the process.
fn run_mcp_window(config_dir: PathBuf) -> anyhow::Result<()> {
    let session = load_session(config_dir.clone(), true)?;
    let repaint: Arc<Mutex<Option<egui::Context>>> = Arc::default();
    let on_change: OnChange = {
        let repaint = repaint.clone();
        Arc::new(move || {
            let ctx = repaint
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        })
    };
    let server_session = session.clone();
    std::thread::Builder::new()
        .name("mcp-stdio".into())
        .spawn(
            move || match stdio::serve_window(server_session, on_change) {
                Ok(()) => eprintln!("flatcraft: the MCP client closed the connection"),
                Err(e) => eprintln!("flatcraft: the MCP server stopped: {e:#}"),
            },
        )
        .context("cannot start the MCP server thread")?;
    // The server thread is not joined: a pending stdin read never ends.
    run_window(session, config_dir, Some(repaint))
}

fn run_window(
    session: SharedSession,
    config_dir: PathBuf,
    agent: Option<Arc<Mutex<Option<egui::Context>>>>,
) -> anyhow::Result<()> {
    // On macOS the app bar is the title bar (see `app_bar::viewport`).
    let mut viewport =
        flatcraft::ui::app_bar::viewport(cfg!(target_os = "macos")).with_app_id(APP_ID);
    match eframe::icon_data::from_png_bytes(ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(e) => eprintln!("warning: cannot load the app icon: {e}"),
    }
    // This window's recovery folder: copies of unsaved work go there, and
    // the panic hook writes them once more. Without it the window runs
    // without recovery.
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let recovery = match flatcraft_engine::recovery::claim(&config_dir, now_ms) {
        Ok(instance) => {
            flatcraft::recovery_hook::install(session.clone(), instance.dir().to_path_buf());
            Some(Arc::new(instance))
        }
        Err(e) => {
            eprintln!("warning: no recovery copies, the folder cannot be made: {e}");
            None
        }
    };
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        // The window takes Cmd+X, Cmd+C and Cmd+V itself
        // (`ui::clipboard::take_key`): a text field gets them back as
        // egui's own Cut, Copy and Paste, and Cmd+V pastes objects also
        // when the system clipboard holds no text.
        clipboard_shortcuts: false,
        ..Default::default()
    };
    eframe::run_native(
        "FlatCraft",
        options,
        Box::new(move |cc| {
            let mut app = FlatCraftApp::new(&cc.egui_ctx, session, config_dir)
                .with_seed(flatcraft::ui::rng::XorShift::clock_seed())
                // The computer stays awake while a knife moves.
                .with_awake(flatcraft::awake::system())
                // Copy and Cut give other apps the objects too. Only here:
                // no test reaches the real clipboard.
                .with_system_clipboard(flatcraft::ui::sysclip::NativeClipboard::default())
                // The plotters on USB are listed every two seconds, on a
                // worker thread. Only here: no test lists the real ports.
                .with_device_polling(flatcraft::ui::devices::Polling::Worker);
            // The folder picker of a machine without a folder starts here.
            if let Some(documents) = flatcraft_engine::prefs::documents_dir() {
                app = app.with_documents_dir(documents);
            }
            if let Some(instance) = recovery {
                app = app.with_recovery(instance);
            }
            #[cfg(target_os = "macos")]
            app.install_menu(&cc.egui_ctx);
            // A quit from the Dock, a logout or a shutdown asks first too.
            #[cfg(not(target_os = "windows"))]
            flatcraft::os_quit::install(&cc.egui_ctx);
            #[cfg(target_os = "windows")]
            {
                use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
                match cc.window_handle().map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(h)) => {
                        flatcraft::os_quit::install(&cc.egui_ctx, h.hwnd.get());
                    }
                    _ => eprintln!(
                        "warning: a logout or shutdown will not ask first: no window handle"
                    ),
                }
            }
            app = app.with_os_quit(&flatcraft::os_quit::SYSTEM);
            if let Some(slot) = agent {
                *slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(cc.egui_ctx.clone());
                app = app.with_agent();
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("cannot open the window: {e}"))
}
