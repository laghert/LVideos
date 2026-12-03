//! Application shell: Libadwaita app, single instance, file-open plumbing.

use std::cell::RefCell;

use gtk4::prelude::*;
use libadwaita as adw;

use crate::win::PlayerWin;

pub const APP_ID: &str = "dev.crystalde.LVideos";

thread_local! {
    static WINDOW: RefCell<Option<PlayerWin>> = const { RefCell::new(None) };
}

fn store_window(win: PlayerWin) {
    WINDOW.with(|w| *w.borrow_mut() = Some(win));
}

fn with_window(f: impl FnOnce(Option<PlayerWin>)) {
    WINDOW.with(|w| f(w.borrow().clone()));
}

pub fn run() {
    adw::init().expect("libadwaita init failed");

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gtk4::gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    // Single instance: a second `lvideos <file>` hands the file over here
    // (gio calls `open` on the primary instance).
    app.connect_open(move |_app, files, _hint| {
        let paths: Vec<std::path::PathBuf> = files.iter().filter_map(|f| f.path()).collect();
        with_window(|w| {
            if let Some(win) = w {
                win.open_files(paths);
                win.window().present();
            }
        });
    });

    app.connect_startup(|app| {
        let win = PlayerWin::new(app);
        store_window(win.clone());
        win.window().present();
    });

    app.run();
}
