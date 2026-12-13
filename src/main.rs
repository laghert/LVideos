//! LVideos — native GTK4/Libadwaita video player for CrystalDE using Loafer19/vivi libmpv2 backend.

mod backend;
mod sidebar;
mod win;

use backend::mpris::Mpris;
use backend::player::Player;
use gtk4::prelude::*;
use gtk4::{gdk, gio};
use libadwaita as adw;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use win::PlayerWin;

pub const APP_ID: &str = "dev.crystalde.LVideos";

thread_local! {
    static WINDOW: RefCell<Option<PlayerWin>> = const { RefCell::new(None) };
}

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    backend::egl::select_vendor();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("LVideos {}", env!("CARGO_PKG_VERSION"));
        return std::process::ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "LVideos {} — CrystalDE Video Player (Libadwaita + vivi libmpv2)\n\n\
             Usage: lvideos [FILES/URLS...]",
            env!("CARGO_PKG_VERSION")
        );
        return std::process::ExitCode::SUCCESS;
    }

    adw::init().expect("libadwaita init failed");

    // Pin LC_NUMERIC to C after GTK/Adwaita init (required by libmpv).
    unsafe {
        libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
    }

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    app.connect_startup(|app| {
        if let Some(display) = gdk::Display::default() {
            let provider = gtk4::CssProvider::new();
            provider.load_from_string(include_str!("style.css"));
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let (player, rx) = Player::new(|| {}).expect("failed to initialize libmpv");
        let player = Rc::new(player);
        let (mpris, mpris_rx) = Mpris::start(|| {});
        let mpris = Rc::new(mpris);

        let win = PlayerWin::new(app, player.clone(), rx, mpris, mpris_rx);
        let p_close = player;
        win.window().connect_close_request(move |_| {
            p_close.save_position();
            p_close.shutdown(Duration::from_secs(2));
            gtk4::glib::Propagation::Proceed
        });

        WINDOW.with(|w| *w.borrow_mut() = Some(win));
    });

    app.connect_activate(|_| {
        WINDOW.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.window().present();
            }
        });
    });

    app.connect_open(|_, files, _| {
        let paths: Vec<PathBuf> = files.iter().filter_map(|f| f.path()).collect();
        WINDOW.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.window().present();
                if !paths.is_empty() {
                    win.open_paths(&paths);
                }
            }
        });
    });

    let code = app.run();
    if code == gtk4::glib::ExitCode::SUCCESS {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
