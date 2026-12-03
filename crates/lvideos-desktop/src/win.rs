//! Main player window: GLArea surface (mpv render API), overlay controls
//! with auto-hide, playlist sidebar, popovers, MPRIS wiring.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{gdk, gio};
use libadwaita as adw;
use libadwaita::prelude::*;

use lvideos_player::mpv::{Mpv, PlayerEvent};
use lvideos_player::playlist::Playlist;
use lvideos_player::render::MpvRenderCtx;
use lvideos_player::tracks::{TrackInfo, TrackKind, parse_track_list};
use lvideos_player::{DEFAULT_MPV_OPTIONS, format_time};

use crate::mpris::{self, MprisCommand, Snapshot, Status, Update};

/// Cursor idle delay for control auto-hide (Clapper-style).
const HIDE_DELAY_MS: u64 = 2_500;
/// Seek throttle while scrubbing.
const SEEK_THROTTLE_MS: u128 = 150;

pub struct PlayerWin(Rc<Inner>);

impl Clone for PlayerWin {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

struct Inner {
    // Widgets
    window: adw::ApplicationWindow,
    video_overlay: gtk4::Overlay,
    split: adw::OverlaySplitView,
    toolbar_view: adw::ToolbarView,
    title_widget: adw::WindowTitle,
    banner: adw::Banner,
    glarea: gtk4::GLArea,
    controls: gtk4::Revealer,
    placeholder: gtk4::Revealer,
    seek_adj: gtk4::Adjustment,
    seek: gtk4::Scale,
    pos_label: gtk4::Label,
    dur_label: gtk4::Label,
    play_btn: gtk4::Button,
    back10_btn: gtk4::Button,
    fwd10_btn: gtk4::Button,
    volume_adj: gtk4::Adjustment,
    volume_scale: gtk4::Scale,
    volume_btn: gtk4::MenuButton,
    mute_btn: gtk4::CheckButton,
    speed_btn: gtk4::MenuButton,
    speed_label: gtk4::Label,
    speed_list: gtk4::ListBox,
    subs_btn: gtk4::MenuButton,
    subs_list: gtk4::ListBox,
    audio_btn: gtk4::MenuButton,
    audio_list: gtk4::ListBox,
    playlist_list: gtk4::ListBox,
    props_label: gtk4::Label,
    props_dialog: adw::Dialog,
    about: adw::AboutDialog,

    // Engine
    mpv: RefCell<Option<Arc<Mpv>>>,
    render: RefCell<Option<MpvRenderCtx>>,
    gl_inited: Cell<bool>,
    volume_guard: Cell<bool>,
    mpris_tx: RefCell<Option<tokio::sync::mpsc::Sender<Update>>>,

    state: RefCell<WinState>,
}

struct WinState {
    playlist: Playlist,
    duration: f64,
    pos: f64,
    paused: bool,
    volume: f64, // mpv scale 0..=100
    muted: bool,
    speed: f64,
    seeking: bool,
    tracks: Vec<TrackInfo>,
    controls_shown: bool,
    hide_source: Option<glib::SourceId>,
    fullscreen: bool,
    sidebar_pref: bool,
    has_media: bool,
    pos_stamp: Instant,
    last_seek: Instant,
}

impl Default for WinState {
    fn default() -> Self {
        Self {
            playlist: Playlist::default(),
            duration: 0.0,
            pos: 0.0,
            paused: true,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            seeking: false,
            tracks: Vec::new(),
            controls_shown: true,
            hide_source: None,
            fullscreen: false,
            sidebar_pref: false,
            has_media: false,
            pos_stamp: Instant::now(),
            last_seek: Instant::now() - std::time::Duration::from_secs(1),
        }
    }
}

impl PlayerWin {
    pub fn new(app: &adw::Application) -> Self {
        // ------------------------------------------------------------------
        // Layout skeleton
        // ------------------------------------------------------------------
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("LVideos")
            .default_width(1000)
            .default_height(640)
            .icon_name("dev.crystalde.LVideos")
            .build();

        let split = adw::OverlaySplitView::new();
        let toolbar_view = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        let title_widget = adw::WindowTitle::new("LVideos", "");

        let banner = adw::Banner::builder()
            .button_label("Dismiss")
            .revealed(false)
            .build();

        let glarea = gtk4::GLArea::new();
        glarea.set_hexpand(true);
        glarea.set_vexpand(true);
        glarea.set_auto_render(false);

        let controls = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideUp)
            .transition_duration(250)
            .valign(gtk4::Align::End)
            .halign(gtk4::Align::Fill)
            .reveal_child(true)
            .build();

        let placeholder = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::Crossfade)
            .transition_duration(250)
            .reveal_child(true)
            .valign(gtk4::Align::Center)
            .halign(gtk4::Align::Center)
            .build();

        let video_overlay = gtk4::Overlay::new();
        video_overlay.set_child(Some(&glarea));
        banner.set_valign(gtk4::Align::Start);
        video_overlay.add_overlay(&banner);
        video_overlay.add_overlay(&placeholder);
        video_overlay.add_overlay(&controls);

        toolbar_view.set_top_bar_style(adw::ToolbarStyle::Flat);
        toolbar_view.add_top_bar(&header);
        toolbar_view.set_content(Some(&video_overlay));

        let playlist_list = gtk4::ListBox::new();
        playlist_list.set_css_classes(&["navigation-sidebar"]);
        let playlist_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&playlist_list)
            .build();
        playlist_scroll.set_vexpand(true);
        let sidebar_page = adw::NavigationPage::builder()
            .title("Playlist")
            .child(&playlist_scroll)
            .build();
        split.set_sidebar(Some(&sidebar_page));
        split.set_content(Some(&toolbar_view));
        split.set_show_sidebar(false);

        window.set_content(Some(&split));
        window.set_title(Some("LVideos"));

        // ------------------------------------------------------------------
        // Controls
        // ------------------------------------------------------------------
        let seek_adj = gtk4::Adjustment::new(0.0, 0.0, 1000.0, 1.0, 50.0, 0.0);
        let seek = gtk4::Scale::new(gtk4::Orientation::Horizontal, Some(&seek_adj));
        seek.set_draw_value(false);
        seek.set_show_fill_level(true);
        seek.set_restrict_to_fill_level(true);
        seek.set_hexpand(true);

        let pos_label = gtk4::Label::new(Some("0:00"));
        let dur_label = gtk4::Label::new(Some("--:--"));
        for label in [&pos_label, &dur_label] {
            label.set_css_classes(&["lvideos-time"]);
        }

        let play_btn = gtk4::Button::from_icon_name("media-playback-start-symbolic");
        play_btn.set_css_classes(&["flat", "circular"]);
        play_btn.set_tooltip_text(Some("Play/Pause (Space)"));
        let back10 = gtk4::Button::from_icon_name("media-skip-backward-symbolic");
        back10.set_css_classes(&["flat", "circular"]);
        back10.set_tooltip_text(Some("Back 10s (←)"));
        let fwd10 = gtk4::Button::from_icon_name("media-skip-forward-symbolic");
        fwd10.set_css_classes(&["flat", "circular"]);
        fwd10.set_tooltip_text(Some("Forward 10s (→)"));
        let fullscreen_btn = gtk4::Button::from_icon_name("view-fullscreen-symbolic");
        fullscreen_btn.set_css_classes(&["flat", "circular"]);
        fullscreen_btn.set_tooltip_text(Some("Fullscreen (F11)"));

        // Volume popover
        let volume_adj = gtk4::Adjustment::new(100.0, 0.0, 100.0, 5.0, 10.0, 0.0);
        let volume_scale = gtk4::Scale::new(gtk4::Orientation::Horizontal, Some(&volume_adj));
        volume_scale.set_size_request(220, -1);
        volume_scale.set_draw_value(false);
        volume_scale.set_round_digits(0);
        let mute_btn = gtk4::CheckButton::with_label("Mute");
        let vol_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        vol_box.set_margin_top(10);
        vol_box.set_margin_bottom(10);
        vol_box.set_margin_start(12);
        vol_box.set_margin_end(12);
        vol_box.append(&volume_scale);
        vol_box.append(&mute_btn);
        let volume_pop = gtk4::Popover::builder().child(&vol_box).build();
        let volume_btn = gtk4::MenuButton::new();
        volume_btn.set_icon_name("speaker-audio-symbolic");
        volume_btn.set_popover(Some(&volume_pop));
        volume_btn.set_css_classes(&["flat", "circular"]);
        volume_btn.set_valign(gtk4::Align::Center);
        volume_btn.set_tooltip_text(Some("Volume (Up/Down, M mutes)"));

        // Speed popover
        let speed_label = gtk4::Label::new(Some("1.00×"));
        speed_label.set_width_chars(5);
        let speed_list = gtk4::ListBox::new();
        for s in [0.25f64, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0] {
            let row = gtk4::ListBoxRow::new();
            let lbl = gtk4::Label::new(Some(&format!("{s:.2}×")));
            lbl.set_margin_top(4);
            lbl.set_margin_bottom(4);
            lbl.set_margin_start(24);
            lbl.set_margin_end(24);
            lbl.set_halign(gtk4::Align::Center);
            row.set_child(Some(&lbl));
            speed_list.append(&row);
        }
        let speed_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&speed_list)
            .build();
        speed_scroll.set_max_content_height(260);
        speed_scroll.set_propagate_natural_height(true);
        let speed_pop = gtk4::Popover::builder().child(&speed_scroll).build();
        let speed_btn = gtk4::MenuButton::new();
        speed_btn.set_child(Some(&speed_label));
        speed_btn.set_popover(Some(&speed_pop));
        speed_btn.set_css_classes(&["flat"]);
        speed_btn.set_tooltip_text(Some("Playback speed"));

        // Subtitles / audio popovers
        let subs_list = gtk4::ListBox::new();
        let audio_list = gtk4::ListBox::new();
        let mk_track_pop = |list: &gtk4::ListBox| -> gtk4::Popover {
            list.set_css_classes(&["lvideos-tracklist"]);
            let scroll = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .child(list)
                .build();
            scroll.set_max_content_height(300);
            scroll.set_propagate_natural_height(true);
            gtk4::Popover::builder().child(&scroll).build()
        };
        let subs_pop = mk_track_pop(&subs_list);
        let audio_pop = mk_track_pop(&audio_list);
        let subs_btn = gtk4::MenuButton::new();
        subs_btn.set_icon_name("media-view-subtitles-symbolic");
        subs_btn.set_popover(Some(&subs_pop));
        subs_btn.set_css_classes(&["flat", "circular"]);
        subs_btn.set_tooltip_text(Some("Subtitles"));
        subs_btn.set_sensitive(false);
        let audio_btn = gtk4::MenuButton::new();
        audio_btn.set_icon_name("audio-x-generic-symbolic");
        audio_btn.set_popover(Some(&audio_pop));
        audio_btn.set_css_classes(&["flat", "circular"]);
        audio_btn.set_tooltip_text(Some("Audio tracks"));
        audio_btn.set_sensitive(false);

        // Header menu
        let menu_btn = gtk4::MenuButton::new();
        menu_btn.set_icon_name("open-menu-symbolic");
        menu_btn.set_css_classes(&["flat", "circular"]);
        let menu = gio::Menu::new();
        menu.append(Some("Open File…"), Some("win.open"));
        menu.append(Some("Playlist"), Some("win.playlist"));
        menu.append(Some("Properties"), Some("win.properties"));
        menu.append(Some("About LVideos"), Some("win.about"));
        menu_btn.set_menu_model(Some(&menu));

        header.set_title_widget(Some(&title_widget));
        header.pack_end(&menu_btn);

        // Controls bar layout
        let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        top_row.append(&pos_label);
        top_row.append(&seek);
        top_row.append(&dur_label);

        let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        btn_row.set_halign(gtk4::Align::Center);
        btn_row.append(&play_btn);
        btn_row.append(&back10);
        btn_row.append(&fwd10);
        btn_row.append(&volume_btn);
        btn_row.append(&speed_btn);
        btn_row.append(&subs_btn);
        btn_row.append(&audio_btn);
        let btn_row_end = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        btn_row_end.set_halign(gtk4::Align::End);
        btn_row_end.set_hexpand(true);
        btn_row_end.append(&fullscreen_btn);
        let btn_row_start = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        btn_row_start.set_hexpand(true);
        let mid_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        mid_row.append(&btn_row_start);
        mid_row.append(&btn_row);
        mid_row.append(&btn_row_end);

        let controls_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        controls_box.set_margin_top(8);
        controls_box.set_margin_bottom(10);
        controls_box.set_margin_start(14);
        controls_box.set_margin_end(14);
        controls_box.set_css_classes(&["lvideos-controls", "osd"]);
        controls_box.append(&top_row);
        controls_box.append(&mid_row);
        controls.set_child(Some(&controls_box));

        // Placeholder content
        let ph_icon = gtk4::Image::from_icon_name("dev.crystalde.LVideos");
        ph_icon.set_pixel_size(96);
        let ph_title = gtk4::Label::new(Some("LVideos"));
        ph_title.set_css_classes(&["title-1"]);
        let ph_sub = gtk4::Label::new(Some("Drag a file here, or use Menu → Open File…"));
        ph_sub.set_css_classes(&["dim-label"]);
        let ph_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        ph_box.set_valign(gtk4::Align::Center);
        ph_box.append(&ph_icon);
        ph_box.append(&ph_title);
        ph_box.append(&ph_sub);
        placeholder.set_child(Some(&ph_box));

        // ------------------------------------------------------------------
        // Dialogs
        // ------------------------------------------------------------------
        let props_label = gtk4::Label::new(None);
        props_label.set_selectable(true);
        props_label.set_xalign(0.0);
        props_label.set_wrap(true);
        let props_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        props_box.set_margin_top(24);
        props_box.set_margin_bottom(24);
        props_box.set_margin_start(24);
        props_box.set_margin_end(24);
        props_box.append(&props_label);
        let props_dialog = adw::Dialog::builder()
            .child(&props_box)
            .content_width(460)
            .content_height(360)
            .build();

        let about = adw::AboutDialog::new();
        about.set_application_name("LVideos");
        about.set_developer_name("CrystalDE");
        about.set_version(env!("CARGO_PKG_VERSION"));
        about.set_comments(
            "Modern video player for CrystalDE — libmpv + libplacebo pipeline,\n\
             HDR tone mapping and MPRIS integration.\n\n\
             UX inspired by Clapper; playback powered by mpv (both GPL-3.0).",
        );
        about.set_license_type(gtk4::License::Gpl30);
        about.set_website("https://crystalde.dev");

        // ------------------------------------------------------------------
        // Engine
        // ------------------------------------------------------------------
        let mpv = Mpv::create().expect("mpv_create failed");
        for (name, value) in DEFAULT_MPV_OPTIONS {
            mpv.set_option_string(name, value);
        }
        let mpv = Arc::new(mpv);

        // Event thread → glib main context (drained via glib::spawn_future_local).
        let (ev_tx, ev_rx) = tokio::sync::mpsc::unbounded_channel::<PlayerEvent>();
        mpv.spawn_event_thread(ev_tx);

        let inner = Rc::new(Inner {
            window,
            video_overlay,
            split,
            toolbar_view,
            title_widget,
            banner,
            glarea,
            controls,
            placeholder,
            seek_adj,
            seek,
            pos_label,
            dur_label,
            play_btn,
            back10_btn: back10,
            fwd10_btn: fwd10,
            volume_adj,
            volume_scale,
            volume_btn,
            mute_btn,
            speed_btn,
            speed_label,
            speed_list,
            subs_btn,
            subs_list,
            audio_btn,
            audio_list,
            playlist_list,
            props_label,
            props_dialog,
            about,
            mpv: RefCell::new(Some(mpv)),
            render: RefCell::new(None),
            gl_inited: Cell::new(false),
            volume_guard: Cell::new(false),
            mpris_tx: RefCell::new(None),
            state: RefCell::new(WinState::default()),
        });

        let win = PlayerWin(inner.clone());
        win.wire(ev_rx);
        win
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.0.window
    }

    // ======================================================================
    // Signal wiring
    // ======================================================================

    fn wire(&self, mut ev_rx: tokio::sync::mpsc::UnboundedReceiver<PlayerEvent>) {
        let inner = &self.0;

        let w = self.clone();
        glib::spawn_future_local(async move {
            while let Some(ev) = ev_rx.recv().await {
                w.on_event(ev);
            }
        });

        // --- GLArea lifecycle -------------------------------------------------
        let w = self.clone();
        inner.glarea.connect_realize(move |area| w.on_glarea_realize(area));
        let w = self.clone();
        inner.glarea.connect_render(move |area, _ctx| w.on_glarea_render(area));
        let w = self.clone();
        inner.glarea.connect_unrealize(move |_| w.on_glarea_unrealize());

        // --- Video area gestures -----------------------------------------------
        let w = self.clone();
        let click = gtk4::GestureClick::new();
        click.set_button(1);
        click.connect_pressed(move |_, n, _x, _y| {
            if n == 2 {
                w.toggle_fullscreen();
            } else if n == 1 {
                w.poke_controls();
            }
        });
        inner.video_overlay.add_controller(click);

        let motion = gtk4::EventControllerMotion::new();
        let w = self.clone();
        motion.connect_motion(move |_m, _x, _y| w.poke_controls());
        inner.video_overlay.add_controller(motion);

        // Drag & drop of files onto the video area.
        let drop = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let w = self.clone();
        drop.connect_drop(move |_t, value, _x, _y| {
            if let Ok(list) = value.get::<gdk::FileList>() {
                let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
                if !paths.is_empty() {
                    w.open_files(paths);
                    return true;
                }
            }
            false
        });
        inner.video_overlay.add_controller(drop);

        // --- Keyboard -------------------------------------------------------------
        let key = gtk4::EventControllerKey::new();
        key.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let w = self.clone();
        key.connect_key_pressed(move |_, key, _code, _mods| w.on_key(key));
        inner.window.add_controller(key);

        // --- Seek bar ----------------------------------------------------------------
        let w = self.clone();
        inner.seek.connect_change_value(move |_scale, scroll, value| {
            w.on_seek_change_value(scroll, value);
            glib::Propagation::Proceed
        });
        let press = gtk4::GestureClick::new();
        press.set_button(1);
        let w = self.clone();
        press.connect_pressed(move |_, n, _x, _y| {
            if n == 1 {
                w.0.state.borrow_mut().seeking = true;
                w.cancel_hide();
            }
        });
        let w = self.clone();
        press.connect_released(move |_, _n, _x, _y| w.finish_user_seek());
        inner.seek.add_controller(press);

        // --- Transport ---------------------------------------------------------------
        let w = self.clone();
        inner.play_btn.connect_clicked(move |_| w.toggle_pause());
        let w = self.clone();
        inner.back10_btn.connect_clicked(move |_| w.seek_relative(-10.0));
        let w = self.clone();
        inner.fwd10_btn.connect_clicked(move |_| w.seek_relative(10.0));

        // --- Volume --------------------------------------------------------------------
        let w = self.clone();
        inner.volume_scale.connect_value_changed(move |scale| {
            if w.0.volume_guard.get() {
                return;
            }
            w.set_volume(scale.value() / 100.0);
        });
        let w = self.clone();
        inner.mute_btn.connect_toggled(move |cb| w.set_muted(cb.is_active()));

        // --- Speed -----------------------------------------------------------------------
        let w = self.clone();
        inner.speed_list.connect_row_activated(move |_, row| {
            let speeds = [0.25f64, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
            let idx = row.index() as usize;
            if let Some(s) = speeds.get(idx) {
                w.set_speed(*s);
            }
            w.0.speed_btn.popover().and_downcast::<gtk4::Popover>().map(|p| p.popdown());
        });

        // --- Track selectors ----------------------------------------------------------------
        let w = self.clone();
        inner.subs_list.connect_row_activated(move |_, row| w.on_track_row_activated(row, TrackKind::Sub));
        let w = self.clone();
        inner.audio_list.connect_row_activated(move |_, row| w.on_track_row_activated(row, TrackKind::Audio));

        // --- Fullscreen ------------------------------------------------------------------------
        let w = self.clone();
        inner
            .window
            .connect_notify_local(Some("fullscreened"), move |window, _ps| {
                w.on_fullscreen_changed(window.is_fullscreen());
            });

        // --- Actions -----------------------------------------------------------------------------
        w_action(&inner.window, "open", self.clone(), |w| w.show_open_dialog());
        w_action(&inner.window, "playlist", self.clone(), |w| w.toggle_playlist());
        w_action(&inner.window, "properties", self.clone(), |w| w.show_properties());
        w_action(&inner.window, "about", self.clone(), |w| w.show_about());
        w_action(&inner.window, "fullscreen", self.clone(), |w| w.toggle_fullscreen());
        w_action(&inner.window, "play-pause", self.clone(), |w| w.toggle_pause());
        w_action(&inner.window, "back10", self.clone(), |w| w.seek_relative(-10.0));
        w_action(&inner.window, "forward10", self.clone(), |w| w.seek_relative(10.0));

        // --- Playlist list -----------------------------------------------------------------------
        let w = self.clone();
        inner.playlist_list.connect_row_activated(move |_, row| {
            w.play_index(row.index() as usize);
        });

        // --- Banner --------------------------------------------------------------------------------
        inner.banner.connect_button_clicked(|b| b.set_revealed(false));

        // --- Window close: free the render context before mpv is destroyed -----------------------
        let w = self.clone();
        inner.window.connect_close_request(move |_| {
            w.cleanup();
            glib::Propagation::Proceed
        });

        // --- MPRIS ---------------------------------------------------------------------------------
        let (update_tx, _update_dead) = tokio::sync::mpsc::channel::<Update>(8);
        *inner.mpris_tx.borrow_mut() = Some(update_tx);

        match mpris::spawn(Snapshot::default()) {
            Ok(bridge) => {
                *inner.mpris_tx.borrow_mut() = Some(bridge.update_tx);
                let mut cmd_rx = bridge.cmd_rx;
                let w = self.clone();
                glib::spawn_future_local(async move {
                    while let Some(cmd) = cmd_rx.recv().await {
                        w.on_mpris_command(cmd);
                    }
                });
            }
            Err(e) => eprintln!("lvideos: MPRIS unavailable: {e:#}"),
        }
    }

    // ======================================================================
    // GL surface
    // ======================================================================

    fn on_glarea_realize(&self, area: &gtk4::GLArea) {
        area.make_current();
        if let Some(err) = area.error() {
            self.show_error(&format!("GL context failed: {err}"));
            return;
        }
        let inner = &self.0;
        let Some(mpv) = inner.mpv.borrow().as_ref().cloned() else {
            return;
        };
        unsafe {
            // Wake the GTK loop on mpv frame updates.
            let (wtx, mut wrx) = tokio::sync::mpsc::unbounded_channel::<()>();
            let wake: lvideos_player::render::WakeFn = Box::new(move || {
                let _ = wtx.send(());
            });
            let w = self.clone();
            glib::spawn_future_local(async move {
                while wrx.recv().await.is_some() {
                    w.0.glarea.queue_render();
                }
            });
            match MpvRenderCtx::new(&mpv, epoxy_get_proc_address, std::ptr::null_mut(), wake) {
                Ok(ctx) => {
                    *inner.render.borrow_mut() = Some(ctx);
                    if !inner.gl_inited.get() {
                        inner.gl_inited.set(true);
                        if let Err(e) = mpv.initialize() {
                            self.show_error(&format!("mpv init failed: {e:#}"));
                        }
                    }
                }
                Err(e) => self.show_error(&format!("mpv render context failed: {e:#}")),
            }
        }
    }

    fn on_glarea_render(&self, area: &gtk4::GLArea) -> glib::Propagation {
        area.make_current();
        if area.error().is_some() {
            return glib::Propagation::Stop;
        }
        if let Some(render) = self.0.render.borrow().as_ref() {
            let scale = area.scale_factor().max(1);
            let w = area.width() * scale;
            let h = area.height() * scale;
            render.render(0, w, h);
            render.report_swap();
        }
        glib::Propagation::Proceed
    }

    fn on_glarea_unrealize(&self) {
        if let Some(ctx) = self.0.render.borrow_mut().take() {
            ctx.disable_callback();
        }
    }

    fn cleanup(&self) {
        if let Some(ctx) = self.0.render.borrow_mut().take() {
            ctx.disable_callback();
        }
        // Drop mpv last so the event thread sees SHUTDOWN and exits.
        self.0.mpv.borrow_mut().take();
    }

    // ======================================================================
    // mpv events → UI state
    // ======================================================================

    fn on_event(&self, ev: PlayerEvent) {
        use PlayerEvent::*;
        match ev {
            TimePos(v) => {
                let seeking = {
                    let mut st = self.0.state.borrow_mut();
                    st.pos = v.unwrap_or(st.pos);
                    st.pos_stamp = Instant::now();
                    st.seeking
                };
                if !seeking {
                    self.update_time_ui();
                }
            }
            Duration(v) => {
                {
                    let mut st = self.0.state.borrow_mut();
                    st.duration = v.unwrap_or(0.0);
                }
                self.update_time_ui();
                self.push_mpris(None);
            }
            Pause(v) => {
                {
                    let mut st = self.0.state.borrow_mut();
                    st.paused = v;
                }
                self.update_play_icon();
                self.poke_controls();
                self.push_mpris(None);
            }
            MediaTitle(t) => {
                self.set_window_title(&t);
                self.push_mpris(None);
            }
            FileName(_f) => {}
            TrackList(json) => {
                let tracks = parse_track_list(&json);
                {
                    let mut st = self.0.state.borrow_mut();
                    st.tracks = tracks;
                }
                self.rebuild_track_lists();
            }
            Volume(v) => {
                let changed = {
                    let mut st = self.0.state.borrow_mut();
                    let changed = (st.volume - v).abs() > 0.01;
                    if changed {
                        st.volume = v;
                    }
                    changed
                };
                if changed {
                    self.update_volume_ui();
                }
            }
            Speed(v) => {
                {
                    let mut st = self.0.state.borrow_mut();
                    st.speed = v;
                }
                self.update_speed_label();
            }
            Idle(idle) => {
                if idle {
                    {
                        let mut st = self.0.state.borrow_mut();
                        st.has_media = false;
                        st.pos = 0.0;
                        st.duration = 0.0;
                        st.paused = true;
                    }
                    self.0.placeholder.set_reveal_child(true);
                    self.0.controls.set_reveal_child(false);
                    self.set_cursor_visible(true);
                    self.set_window_title("LVideos");
                    self.push_mpris(None);
                } else {
                    self.0.state.borrow_mut().has_media = true;
                    self.0.placeholder.set_reveal_child(false);
                }
            }
            EofReached(_) => {}
            FileLoaded => {
                {
                    let mut st = self.0.state.borrow_mut();
                    st.seeking = false;
                    st.has_media = true;
                }
                self.0.placeholder.set_reveal_child(false);
                self.sync_playlist_selection();
                self.poke_controls();
                self.push_mpris(None);
            }
            EndFile { reason, error } => {
                if reason == lvideos_player::ffi::MPV_END_FILE_REASON_ERROR && error != 0 {
                    self.show_error(&format!(
                        "Playback failed: {}",
                        lvideos_player::ffi::error_string(error)
                    ));
                    return;
                }
                if reason == lvideos_player::ffi::MPV_END_FILE_REASON_EOF {
                    self.on_playback_eof();
                }
                self.push_mpris(None);
            }
            Shutdown => {
                self.0.mpv.borrow_mut().take();
            }
        }
    }

    fn on_playback_eof(&self) {
        let has_next = {
            let mut st = self.0.state.borrow_mut();
            st.playlist.next().is_some()
        };
        if has_next {
            let path = {
                let st = self.0.state.borrow();
                st.playlist.current_path().map(|p| p.to_path_buf())
            };
            if let Some(path) = path {
                self.load_and_play(&path);
                self.sync_playlist_selection();
            }
        } else {
            // keep-open: mpv pauses on the last frame.
            self.0.state.borrow_mut().paused = true;
            self.update_play_icon();
            self.poke_controls();
        }
    }

    fn update_time_ui(&self) {
        let st = self.0.state.borrow();
        let dur = st.duration;
        let frac = if dur > 0.0 { (st.pos / dur).clamp(0.0, 1.0) * 1000.0 } else { 0.0 };
        self.0.seek_adj.set_value(frac);
        if dur > 0.0 {
            self.0.seek.set_fill_level((st.pos / dur).clamp(0.0, 1.0));
        }
        self.0.pos_label.set_text(&format_time(Some(st.pos)));
        self.0.dur_label.set_text(&format_time(if dur > 0.0 { Some(dur) } else { None }));
    }

    fn update_play_icon(&self) {
        let st = self.0.state.borrow();
        let icon = if st.paused || !st.has_media {
            "media-playback-start-symbolic"
        } else {
            "media-playback-pause-symbolic"
        };
        self.0.play_btn.set_icon_name(icon);
    }

    fn update_volume_ui(&self) {
        let st = self.0.state.borrow();
        self.0.volume_guard.set(true);
        self.0.volume_adj.set_value(st.volume.clamp(0.0, 100.0));
        self.0.mute_btn.set_active(st.muted);
        self.0.volume_guard.set(false);
        self.0.volume_btn.set_icon_name(if st.muted || st.volume <= 0.0 {
            "speaker-muted-symbolic"
        } else if st.volume < 40.0 {
            "speaker-low-symbolic"
        } else {
            "speaker-audio-symbolic"
        });
    }

    fn update_speed_label(&self) {
        let st = self.0.state.borrow();
        self.0.speed_label.set_text(&format!("{:.2}×", st.speed));
    }

    fn set_window_title(&self, title: &str) {
        if title.is_empty() || title == "LVideos" {
            self.0.title_widget.set_title("LVideos");
            self.0.title_widget.set_subtitle("");
            self.0.window.set_title(Some("LVideos"));
        } else {
            self.0.title_widget.set_title(title);
            self.0.title_widget.set_subtitle("LVideos");
            self.0.window.set_title(Some(title));
        }
    }

    fn show_error(&self, msg: &str) {
        self.0.banner.set_title(msg);
        self.0.banner.set_revealed(true);
        eprintln!("lvideos: {msg}");
    }

    // ======================================================================
    // Playback control
    // ======================================================================

    fn mpv(&self) -> Option<Arc<Mpv>> {
        self.0.mpv.borrow().clone()
    }

    /// Entry point from gio `open` (CLI files, second instance, DnD dialogs).
    pub fn open_files(&self, files: Vec<PathBuf>) {
        let files: Vec<PathBuf> = files.into_iter().filter(|p| p.exists()).collect();
        if files.is_empty() {
            self.show_error("No valid files to open.");
            return;
        }
        {
            let mut st = self.0.state.borrow_mut();
            if files.len() == 1 {
                // Clapper-style: playlist = all media files in the opened file's directory.
                st.playlist.open_file_with_directory(&files[0]);
            } else {
                let first = files[0].clone();
                st.playlist.append_many(&files);
                st.playlist.set_current_path(&first);
            }
            st.duration = 0.0;
            st.pos = 0.0;
            st.sidebar_pref = true;
        }
        self.rebuild_playlist_ui();
        self.0.split.set_show_sidebar(false);
        let path = self
            .0
            .state
            .borrow()
            .playlist
            .current_path()
            .map(|p| p.to_path_buf());
        if let Some(path) = path {
            self.load_and_play(&path);
        }
    }

    fn load_and_play(&self, path: &Path) {
        let Some(mpv) = self.mpv() else { return };
        let path_str = path.to_string_lossy().into_owned();
        if let Err(e) = mpv.command(&["loadfile", &path_str, "replace"]) {
            self.show_error(&format!("Cannot open {path_str}: {e:#}"));
            return;
        }
        let _ = mpv.set_property_bool("pause", false);
        {
            let mut st = self.0.state.borrow_mut();
            st.paused = false;
            st.has_media = true;
        }
        self.update_play_icon();
        self.poke_controls();
    }

    fn play_index(&self, index: usize) {
        let path = {
            let mut st = self.0.state.borrow_mut();
            st.playlist.jump(index).map(|t| t.path.clone())
        };
        if let Some(path) = path {
            self.load_and_play(&path);
            self.sync_playlist_selection();
        }
    }

    fn play_next(&self) {
        let path = {
            let mut st = self.0.state.borrow_mut();
            st.playlist.next().map(|t| t.path.clone())
        };
        if let Some(path) = path {
            self.load_and_play(&path);
            self.sync_playlist_selection();
        }
    }

    fn play_prev(&self) {
        let path = {
            let mut st = self.0.state.borrow_mut();
            st.playlist.prev().map(|t| t.path.clone())
        };
        if let Some(path) = path {
            self.load_and_play(&path);
            self.sync_playlist_selection();
        }
    }

    fn toggle_pause(&self) {
        let paused = self.0.state.borrow().paused;
        if let Some(mpv) = self.mpv() {
            let _ = mpv.set_property_bool("pause", !paused);
        }
        {
            let mut st = self.0.state.borrow_mut();
            st.paused = !paused;
        }
        self.update_play_icon();
        self.poke_controls();
        self.push_mpris(None);
    }

    fn seek_relative(&self, delta: f64) {
        let Some(mpv) = self.mpv() else { return };
        let _ = mpv.command(&["seek", &format!("{delta}"), "relative"]);
        let target = {
            let st = self.0.state.borrow();
            let max = if st.duration > 0.0 { st.duration } else { f64::MAX };
            (st.pos + delta).clamp(0.0, max)
        };
        self.push_mpris(Some(target));
    }

    fn seek_absolute(&self, secs: f64) {
        let Some(mpv) = self.mpv() else { return };
        let _ = mpv.command(&["seek", &format!("{secs:.3}"), "absolute"]);
        self.push_mpris(Some(secs));
    }

    fn on_seek_change_value(&self, _scroll: gtk4::ScrollType, value: f64) {
        let st = self.0.state.borrow();
        let dur = st.duration;
        let target = if dur > 0.0 { value / 1000.0 * dur } else { 0.0 };
        drop(st);
        self.0.pos_label.set_text(&format_time(Some(target)));
        let now = Instant::now();
        let throttled = {
            let mut st = self.0.state.borrow_mut();
            let due = now.duration_since(st.last_seek).as_millis() >= SEEK_THROTTLE_MS;
            if due {
                st.last_seek = now;
            }
            due
        };
        if throttled && dur > 0.0 {
            self.seek_absolute(target);
        }
    }

    fn finish_user_seek(&self) {
        let (target, dur) = {
            let st = self.0.state.borrow();
            let value = self.0.seek_adj.value();
            let target = if st.duration > 0.0 { value / 1000.0 * st.duration } else { 0.0 };
            (target, st.duration)
        };
        {
            let mut st = self.0.state.borrow_mut();
            st.seeking = false;
        }
        if dur > 0.0 {
            self.seek_absolute(target);
        }
        self.poke_controls();
    }

    fn set_volume(&self, v01: f64) {
        let v = (v01 * 100.0).clamp(0.0, 100.0);
        {
            let mut st = self.0.state.borrow_mut();
            st.volume = v;
            if v > 0.0 && st.muted {
                st.muted = false;
            }
        }
        if let Some(mpv) = self.mpv() {
            let _ = mpv.set_property_f64("volume", v);
            let muted = self.0.state.borrow().muted;
            let _ = mpv.set_property_bool("mute", muted);
        }
        self.update_volume_ui();
        self.push_mpris(None);
    }

    fn set_muted(&self, muted: bool) {
        self.0.state.borrow_mut().muted = muted;
        if let Some(mpv) = self.mpv() {
            let _ = mpv.set_property_bool("mute", muted);
        }
        self.update_volume_ui();
        self.push_mpris(None);
    }

    fn set_speed(&self, speed: f64) {
        self.0.state.borrow_mut().speed = speed;
        if let Some(mpv) = self.mpv() {
            let _ = mpv.set_property_f64("speed", speed);
        }
        self.update_speed_label();
    }

    // ======================================================================
    // Controls auto-hide
    // ======================================================================

    fn poke_controls(&self) {
        let playing = {
            let st = self.0.state.borrow();
            st.has_media && !st.paused && !st.seeking
        };
        {
            let mut st = self.0.state.borrow_mut();
            if let Some(src) = st.hide_source.take() {
                src.remove();
            }
            st.controls_shown = true;
        }
        self.0.controls.set_reveal_child(true);
        let fullscreen = self.0.state.borrow().fullscreen;
        self.0.toolbar_view.set_reveal_top_bars(!fullscreen);
        self.set_cursor_visible(true);
        if playing {
            let w = self.clone();
            let src = glib::timeout_add_local(std::time::Duration::from_millis(HIDE_DELAY_MS), move || {
                w.hide_controls();
                glib::ControlFlow::Break
            });
            self.0.state.borrow_mut().hide_source = Some(src);
        }
    }

    fn hide_controls(&self) {
        {
            let st = self.0.state.borrow();
            let can_hide = st.controls_shown && st.has_media && !st.paused && !st.seeking;
            if !can_hide {
                return;
            }
        }
        {
            let mut st = self.0.state.borrow_mut();
            st.controls_shown = false;
            st.hide_source = None;
        }
        self.0.controls.set_reveal_child(false);
        self.0.toolbar_view.set_reveal_top_bars(false);
        self.set_cursor_visible(false);
    }

    fn cancel_hide(&self) {
        if let Some(src) = self.0.state.borrow_mut().hide_source.take() {
            src.remove();
        }
    }

    fn set_cursor_visible(&self, visible: bool) {
        if visible {
            self.0.window.set_cursor(None);
        } else if let Some(cursor) = gdk::Cursor::from_name("none", None::<&gdk::Cursor>) {
            self.0.window.set_cursor(Some(&cursor));
        }
    }

    // ======================================================================
    // Fullscreen / playlist / dialogs
    // ======================================================================

    fn toggle_fullscreen(&self) {
        let window = self.0.window.clone();
        if window.is_fullscreen() {
            window.unfullscreen();
        } else {
            window.fullscreen();
        }
    }

    fn on_fullscreen_changed(&self, fullscreen: bool) {
        {
            let mut st = self.0.state.borrow_mut();
            st.fullscreen = fullscreen;
            st.sidebar_pref = !fullscreen && st.sidebar_pref;
        }
        self.0.toolbar_view.set_reveal_top_bars(!fullscreen);
        let show_sidebar = !fullscreen && self.0.state.borrow().sidebar_pref;
        self.0.split.set_show_sidebar(show_sidebar);
        if fullscreen {
            self.hide_controls();
        } else {
            self.poke_controls();
        }
    }

    fn toggle_playlist(&self) {
        let show = !self.0.split.shows_sidebar();
        self.0.state.borrow_mut().sidebar_pref = show;
        self.0.split.set_show_sidebar(show);
        if show {
            self.sync_playlist_selection();
        }
    }

    fn show_open_dialog(&self) {
        let dialog = gtk4::FileDialog::new();
        dialog.set_title("Open media");
        if let Some(dir) = lvideos_player::mpv::videos_dir() {
            dialog.set_initial_folder(Some(&gio::File::for_path(&dir)));
        }
        let w = self.clone();
        dialog.open(Some(&self.0.window), None::<&gio::Cancellable>, move |res| {
            if let Ok(file) = res {
                if let Some(path) = file.path() {
                    w.open_files(vec![path]);
                }
            }
        });
    }

    fn show_about(&self) {
        self.0.about.present(Some(self.0.window.upcast_ref::<gtk4::Widget>()));
    }

    fn show_properties(&self) {
        let st = self.0.state.borrow();
        let mut text = String::new();
        if let Some(track) = st.playlist.current() {
            text.push_str(&format!("Title:  {}\n", track.title));
            text.push_str(&format!("Path:  {}\n", track.path.display()));
            text.push_str(&format!(
                "Duration:  {}\n",
                format_time(if st.duration > 0.0 { Some(st.duration) } else { None })
            ));
        } else {
            text.push_str("No file loaded.\n");
        }
        if let Some(mpv) = self.mpv() {
            let q = |k: &str| mpv.get_property_string(k).unwrap_or_else(|| "—".into());
            let video = st.tracks.iter().find(|t| t.kind == TrackKind::Video);
            let audio = st.tracks.iter().find(|t| t.kind == TrackKind::Audio);
            let subs = st.tracks.iter().filter(|t| t.kind == TrackKind::Sub).count();
            let video_line = match video {
                Some(v) => format!("{} ({})", v.detail.clone().unwrap_or_else(|| "—".into()), q("video-format")),
                None => "—".into(),
            };
            let audio_line = audio
                .and_then(|a| a.detail.clone())
                .unwrap_or_else(|| "—".into());
            text.push_str(&format!(
                "\nVideo:  {video_line}\nAudio:  {audio_line}\nSubtitles:  {subs} track(s)\nHardware decode:  {}",
                q("hwdec-current")
            ));
        }
        drop(st);
        self.0.props_label.set_text(&text);
        self.0.props_dialog.present(Some(self.0.window.upcast_ref::<gtk4::Widget>()));
    }

    // ======================================================================
    // Playlist sidebar UI
    // ======================================================================

    fn rebuild_playlist_ui(&self) {
        let list = &self.0.playlist_list;
        while let Some(row) = list.row_at_index(0) {
            list.remove(&row);
        }
        let st = self.0.state.borrow();
        for track in st.playlist.items() {
            let row = gtk4::ListBoxRow::new();
            row.set_activatable(true);
            let title = gtk4::Label::new(Some(&track.title));
            title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            title.set_xalign(0.0);
            title.set_hexpand(true);
            let dur = gtk4::Label::new(Some(&format_time(track.duration)));
            dur.set_css_classes(&["dim-label"]);
            dur.set_xalign(1.0);
            let box_ = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            box_.set_margin_top(6);
            box_.set_margin_bottom(6);
            box_.set_margin_start(10);
            box_.set_margin_end(10);
            box_.append(&title);
            box_.append(&dur);
            row.set_child(Some(&box_));
            list.append(&row);
        }
        drop(st);
        self.sync_playlist_selection();
    }

    fn sync_playlist_selection(&self) {
        let idx = self.0.state.borrow().playlist.current_index();
        if let Some(row) = self.0.playlist_list.row_at_index(idx as i32) {
            self.0.playlist_list.select_row(Some(&row));
        }
    }

    // ======================================================================
    // Track selectors
    // ======================================================================

    fn rebuild_track_lists(&self) {
        let (subs, audio): (Vec<TrackInfo>, Vec<TrackInfo>) = {
            let st = self.0.state.borrow();
            (
                st.tracks.iter().filter(|t| t.kind == TrackKind::Sub).cloned().collect(),
                st.tracks.iter().filter(|t| t.kind == TrackKind::Audio).cloned().collect(),
            )
        };
        self.0.subs_btn.set_sensitive(!subs.is_empty());
        self.0.audio_btn.set_sensitive(!audio.is_empty());

        self.fill_track_list(&self.0.subs_list, &subs, true);
        self.fill_track_list(&self.0.audio_list, &audio, false);
    }

    fn fill_track_list(&self, list: &gtk4::ListBox, tracks: &[TrackInfo], with_off: bool) {
        while let Some(row) = list.row_at_index(0) {
            list.remove(&row);
        }
        if with_off {
            let row = self.track_row(None, tracks.iter().all(|t| !t.selected));
            list.append(&row);
        }
        for t in tracks {
            let row = self.track_row(Some(t), t.selected);
            list.append(&row);
        }
    }

    fn track_row(&self, track: Option<&TrackInfo>, selected: bool) -> gtk4::ListBoxRow {
        let row = gtk4::ListBoxRow::new();
        let cb = gtk4::CheckButton::new();
        cb.set_active(selected);
        cb.set_sensitive(false);
        let label = gtk4::Label::new(Some(&track.map(|t| t.label()).unwrap_or_else(|| "Off".to_string())));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        let box_ = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        box_.set_margin_top(4);
        box_.set_margin_bottom(4);
        box_.set_margin_start(10);
        box_.set_margin_end(10);
        box_.append(&cb);
        box_.append(&label);
        row.set_child(Some(&box_));
        row
    }

    fn on_track_row_activated(&self, row: &gtk4::ListBoxRow, kind: TrackKind) {
        let Some(mpv) = self.mpv() else { return };
        let prop = match kind {
            TrackKind::Sub => "sid",
            TrackKind::Audio => "aid",
            _ => return,
        };
        let has_off = kind == TrackKind::Sub;
        let idx = row.index();
        if has_off && idx == 0 {
            let _ = mpv.command(&[prop, "no"]);
            return;
        }
        let track_idx = if has_off { idx - 1 } else { idx };
        let id = {
            let st = self.0.state.borrow();
            st.tracks
                .iter()
                .filter(|t| t.kind == kind)
                .nth(track_idx.max(0) as usize)
                .map(|t| t.id)
        };
        if let Some(id) = id {
            let _ = mpv.command(&[prop, &id.to_string()]);
        }
    }

    // ======================================================================
    // Keyboard
    // ======================================================================

    fn on_key(&self, key: gdk::Key) -> glib::Propagation {
        use gdk::Key;
        let name = key.name().unwrap_or_default().to_string();
        let handled = match key {
            Key::space | Key::p => {
                self.toggle_pause();
                true
            }
            Key::Left => {
                self.seek_relative(-10.0);
                true
            }
            Key::Right => {
                self.seek_relative(10.0);
                true
            }
            Key::Up => {
                let v = (self.0.state.borrow().volume + 5.0).min(100.0);
                self.set_volume(v / 100.0);
                true
            }
            Key::Down => {
                let v = (self.0.state.borrow().volume - 5.0).max(0.0);
                self.set_volume(v / 100.0);
                true
            }
            Key::m => {
                let muted = !self.0.state.borrow().muted;
                self.set_muted(muted);
                true
            }
            Key::f | Key::F11 => {
                self.toggle_fullscreen();
                true
            }
            Key::q => {
                self.0.window.close();
                true
            }
            Key::n => {
                self.play_next();
                true
            }
            Key::b => {
                self.play_prev();
                true
            }
            Key::l => {
                self.toggle_playlist();
                true
            }
            Key::Escape => {
                if self.0.state.borrow().fullscreen {
                    self.0.window.unfullscreen();
                    true
                } else {
                    false
                }
            }
            _ => {
                let is_digit = name.len() == 1 && name.chars().next().is_some_and(|c| c.is_ascii_digit());
                if is_digit {
                    let d = name.chars().next().and_then(|c| c.to_digit(10)).unwrap();
                    let dur = self.0.state.borrow().duration;
                    if dur > 0.0 {
                        self.seek_absolute(dur * d as f64 / 10.0);
                    }
                    true
                } else {
                    false
                }
            }
        };
        if handled {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    }

    // ======================================================================
    // MPRIS glue
    // ======================================================================

    fn snapshot(&self) -> Snapshot {
        let st = self.0.state.borrow();
        let status = if !st.has_media {
            Status::Stopped
        } else if st.paused {
            Status::Paused
        } else {
            Status::Playing
        };
        Snapshot {
            title: st.playlist.current().map(|t| t.title.clone()).unwrap_or_default(),
            url: st
                .playlist
                .current()
                .map(|t| gio::File::for_path(&t.path).uri().to_string()),
            status,
            pos: st.pos,
            stamp: st.pos_stamp,
            duration: if st.duration > 0.0 { Some(st.duration) } else { None },
            rate: st.speed.max(0.1),
            volume: st.volume / 100.0,
            has_track: st.has_media,
            can_next: st.playlist.has_next(),
            can_prev: st.playlist.has_prev(),
            fullscreen: st.fullscreen,
        }
    }

    fn push_mpris(&self, seeked_to: Option<f64>) {
        if let Some(tx) = self.0.mpris_tx.borrow().as_ref() {
            let _ = tx.try_send(Update {
                snapshot: self.snapshot(),
                seeked_to,
            });
        }
    }

    fn on_mpris_command(&self, cmd: MprisCommand) {
        match cmd {
            MprisCommand::PlayPause => self.toggle_pause(),
            MprisCommand::Play => {
                if self.0.state.borrow().paused {
                    self.toggle_pause();
                }
            }
            MprisCommand::Pause => {
                if !self.0.state.borrow().paused {
                    self.toggle_pause();
                }
            }
            MprisCommand::Stop => {
                if let Some(mpv) = self.mpv() {
                    let _ = mpv.command(&["stop"]);
                }
            }
            MprisCommand::Next => self.play_next(),
            MprisCommand::Prev => self.play_prev(),
            MprisCommand::Seek(delta) => self.seek_relative(delta),
            MprisCommand::SetPosition(pos) => self.seek_absolute(pos),
            MprisCommand::OpenUri(uri) => {
                let file = gio::File::for_uri(&uri);
                if let Some(path) = file.path() {
                    self.open_files(vec![path]);
                }
            }
            MprisCommand::SetRate(rate) => self.set_speed(rate.clamp(0.25, 2.0)),
            MprisCommand::SetVolume(v) => self.set_volume(v.clamp(0.0, 1.0)),
            MprisCommand::Raise => self.0.window.present(),
            MprisCommand::Quit => self.0.window.close(),
            MprisCommand::SetFullscreen(f) => {
                if f != self.0.state.borrow().fullscreen {
                    self.toggle_fullscreen();
                }
            }
        }
    }
}

// ============================================================================
// Free helpers
// ============================================================================

/// GL symbol resolver backed by libepoxy (linked by gtk4; works on EGL/Wayland).
extern "C" fn epoxy_get_proc_address(
    _ctx: *mut std::ffi::c_void,
    name: *const std::ffi::c_char,
) -> *mut std::ffi::c_void {
    unsafe extern "C" {
        static epoxy_eglGetProcAddress:
            unsafe extern "C" fn(name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    }
    let f = unsafe { &epoxy_eglGetProcAddress };
    unsafe { f(name) }
}

/// Registers a stateless window action and binds it to this window instance.
fn w_action(
    window: &adw::ApplicationWindow,
    name: &str,
    w: PlayerWin,
    run: impl Fn(&PlayerWin) + 'static,
) {
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| run(&w));
    window.add_action(&action);
}
