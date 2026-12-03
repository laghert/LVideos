//! LVideos — video player for CrystalDE.
//!
//! GTK4 + Libadwaita frontend over the libmpv render API (see lvideos-player).
//! UX forked in spirit from Clapper (GPL-3.0): translucent bottom controls,
//! auto-hide, fullscreen-first playback. © mpv & Clapper projects.

mod app;
mod mpris;
mod win;

fn main() {
    // Bundled icons (app icon + symbolic).
    gtk4::gio::resources_register_include!("lvideos.gresource")
        .expect("failed to register embedded resources");

    // Pretty panic reporting inside the GTK app.
    std::panic::set_hook(Box::new(|info| {
        eprintln!("lvideos panic: {info}");
    }));

    app::run();
}
