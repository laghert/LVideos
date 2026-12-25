//! LVideos — native GTK4/Libadwaita video player for CrystalDE using Loafer19/vivi libmpv2 backend.

mod backend;
mod frames;
mod sidebar;
mod win;

use backend::mpris::Mpris;
use backend::player::Player;
use gtk4::prelude::*;
use gtk4::{gdk, gio};
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use win::PlayerWin;

pub const APP_ID: &str = "dev.crystalde.LVideos";

thread_local! {
    static WINDOW: RefCell<Option<PlayerWin>> = const { RefCell::new(None) };
}

fn make_wakeup(pending: Arc<AtomicBool>) -> impl Fn() + Send + 'static {
    move || {
        if !pending.swap(true, Ordering::AcqRel) {
            let p = pending.clone();
            gtk4::glib::MainContext::default().invoke(move || {
                p.store(false, Ordering::Release);
                WINDOW.with(|w| {
                    if let Some(win) = w.borrow().as_ref() {
                        win.drain_events();
                    }
                });
            });
        }
    }
}

fn show_startup_error(app: &adw::Application, err: &str) {
    let status = adw::StatusPage::builder()
        .icon_name("dialog-error-symbolic")
        .title("Failed to Initialize Video Engine")
        .description(err)
        .build();
    let close_btn = gtk4::Button::builder()
        .label("Quit")
        .halign(gtk4::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    let app_c = app.clone();
    close_btn.connect_clicked(move |_| app_c.quit());
    status.set_child(Some(&close_btn));

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("LVideos")
        .default_width(520)
        .default_height(360)
        .content(&status)
        .build();
    win.present();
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

    gio::resources_register_include!("lvideos.gresource")
        .expect("failed to register LVideos icon resources");
    if let Some(display) = gdk::Display::default() {
        gtk4::IconTheme::for_display(&display).add_resource_path("/dev/crystalde/LVideos/icons");
    }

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
            calcite::style::install(&display);
            provider.load_from_string(include_str!("style.css"));
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let wake_pending = Arc::new(AtomicBool::new(false));
        let (player, rx) = match Player::new(make_wakeup(wake_pending.clone())) {
            Ok(pair) => pair,
            Err(e) => {
                eprintln!("lvideos: failed to initialize libmpv: {e:?}");
                show_startup_error(app, &format!("libmpv initialization failed: {e:?}"));
                return;
            }
        };
        let player = Rc::new(player);
        let (mpris, mpris_rx) = Mpris::start(make_wakeup(wake_pending));
        let mpris = Rc::new(mpris);

        let win = PlayerWin::new(app, player.clone(), rx, mpris, mpris_rx);
        let p_close = player;
        let w_close = win.clone();
        win.window().connect_close_request(move |w| {
            w.set_visible(false);
            w_close.prepare_close();
            p_close.save_position();
            p_close.shutdown();
            gtk4::glib::Propagation::Proceed
        });

        WINDOW.with(|w| *w.borrow_mut() = Some(win));
    });

    app.connect_activate(|app| {
        let has_win = WINDOW.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.window().present();
                true
            } else {
                false
            }
        });
        if !has_win {
            if let Some(win) = app.active_window() {
                win.present();
            }
        }
    });

    app.connect_open(|_, files, _| {
        let uris: Vec<String> = files
            .iter()
            .map(|f| {
                f.path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| f.uri().to_string())
            })
            .filter(|s| !s.is_empty())
            .collect();
        WINDOW.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.window().present();
                if !uris.is_empty() {
                    let win_c = win.clone();
                    gtk4::glib::idle_add_local_once(move || {
                        win_c.open_uris(&uris);
                    });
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
