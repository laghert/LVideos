//! Main Libadwaita player window: non-blocking GtkGLArea (vivi libmpv2 backend),
//! native welcome view, auto-hiding HUD controls, sidebar, shortcuts, drag & drop, MPRIS.

use crate::backend::{
    abloop, fx,
    mpris::{self, Mpris},
    player::{Player, PlayerEvent},
    render::{self, GtkMpvRender},
    store, suboffset,
};
use crate::frames::Frames;
use crate::sidebar::SidebarUi;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::gdk::prelude::GdkCairoContextExt;
use gtk4::{gdk, gio};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const HIDE_DELAY_MS: u64 = 1_500;
const SEEK_THROTTLE_MS: u128 = 80;
const SEEK_HOLD: Duration = Duration::from_millis(300);
const RECENT_SAVE_INTERVAL_SECS: u64 = 10;
const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

#[derive(Clone)]
pub struct PlayerWin(Rc<Inner>);

struct Inner {
    window: adw::ApplicationWindow,
    root_stack: gtk4::Stack,
    split: adw::OverlaySplitView,
    glarea: gtk4::GLArea,
    render_ctx: RefCell<Option<GtkMpvRender>>,
    top_revealer: gtk4::Revealer,
    bottom_revealer: gtk4::Revealer,
    osd_revealer: gtk4::Revealer,
    osd_label: gtk4::Label,
    buffering_box: gtk4::Box,
    title_widget: adw::WindowTitle,
    badge_label: gtk4::Label,
    ab_chip: gtk4::Label,
    seek_adj: gtk4::Adjustment,
    seek: gtk4::Scale,
    seek_markers: gtk4::DrawingArea,
    pos_label: gtk4::Label,
    dur_label: gtk4::Label,
    play_btn: gtk4::Button,
    prev_btn: gtk4::Button,
    next_btn: gtk4::Button,
    vol_btn: gtk4::MenuButton,
    vol_adj: gtk4::Adjustment,
    vol_label: gtk4::Label,
    mute_btn: gtk4::ToggleButton,
    speed_label: gtk4::Label,
    speed_checks: Rc<RefCell<Vec<(f64, gtk4::Image)>>>,
    fs_btn: gtk4::Button,
    recent_group: gtk4::Box,
    recent_flow: gtk4::FlowBox,
    sidebar: Rc<SidebarUi>,

    player: Rc<Player>,
    fx_state: Rc<RefCell<fx::FxState>>,
    mpris: Rc<Mpris>,
    rx: RefCell<Receiver<PlayerEvent>>,
    mpris_rx: RefCell<Receiver<mpris::Cmd>>,

    // Mutable UI state
    duration: Cell<f64>,
    pos: Cell<f64>,
    playing: Cell<bool>,
    has_media: Cell<bool>,
    remaining_mode: Cell<bool>,
    /// Kiedy użytkownik ostatnio ruszył suwak.
    user_seek: Cell<Option<Instant>>,
    vol_guard: Cell<bool>,
    current_path: RefCell<String>,
    current_speed: Cell<f64>,
    chapter_times: Rc<RefCell<Vec<f64>>>,
    ab_points: Rc<Cell<(Option<f64>, Option<f64>)>>,
    inhibit_cookie: Cell<u32>,
    last_recent_save: Cell<Instant>,
    last_seek: Cell<Instant>,
    hide_source: RefCell<Option<glib::SourceId>>,
    osd_source: Rc<RefCell<Option<glib::SourceId>>>,
    frames: Frames,
    top_right: gtk4::Revealer,
    fitted_path: RefCell<String>,
}

impl PlayerWin {
    pub fn new(
        app: &adw::Application,
        player: Rc<Player>,
        rx: Receiver<PlayerEvent>,
        mpris: Rc<Mpris>,
        mpris_rx: Receiver<mpris::Cmd>,
    ) -> Self {
        let fx_state = Rc::new(RefCell::new(fx::FxState::load()));

        // --- Shared main menu -------------------------------------------------
        let media_menu = gio::Menu::new();
        media_menu.append(Some("Open File…"), Some("win.open"));
        media_menu.append(Some("Open Folder…"), Some("win.open-folder"));
        media_menu.append(Some("Open URL…"), Some("win.open-url"));
        let help_menu = gio::Menu::new();
        help_menu.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
        help_menu.append(Some("About LVideos"), Some("win.about"));
        let menu = gio::Menu::new();
        menu.append_section(Some("Media"), &media_menu);
        menu.append_section(Some("Help"), &help_menu);

        // --- Welcome Page -----------------------------------------------------
        let welcome_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .build();

        let welcome_box = gtk4::Box::new(gtk4::Orientation::Vertical, 24);
        welcome_box.set_margin_top(32);
        welcome_box.set_margin_bottom(40);
        welcome_box.set_valign(gtk4::Align::Center);

        let hero = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        hero.set_halign(gtk4::Align::Center);
        hero.set_valign(gtk4::Align::Center);

        let hero_icon = gtk4::Image::from_icon_name(crate::APP_ID);
        hero_icon.set_pixel_size(72);
        hero_icon.set_css_classes(&["lvideos-hero-icon"]);
        hero.append(&hero_icon);

        let hero_title = gtk4::Label::new(Some("LVideos"));
        hero_title.set_css_classes(&["lvideos-hero-title"]);
        hero.append(&hero_title);

        let hero_subtitle = gtk4::Label::new(Some(
            "A calm, native cinema for your local media and network streams.",
        ));
        hero_subtitle.set_css_classes(&["lvideos-hero-subtitle", "dim-label"]);
        hero_subtitle.set_wrap(true);
        hero_subtitle.set_justify(gtk4::Justification::Center);
        hero_subtitle.set_max_width_chars(54);
        hero.append(&hero_subtitle);

        let action_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        action_box.set_halign(gtk4::Align::Center);
        action_box.set_margin_top(8);
        action_box.set_css_classes(&["lvideos-open-row"]);
        let open_file_btn = icon_text_button("document-open-symbolic", "Open File…");
        open_file_btn.set_tooltip_text(Some("Open a video file (Ctrl+O)"));
        open_file_btn.add_css_class("suggested-action");
        open_file_btn.add_css_class("pill");
        let open_folder_btn = icon_text_button("folder-open-symbolic", "Open Folder…");
        open_folder_btn.set_tooltip_text(Some("Add every video from a folder"));
        open_folder_btn.add_css_class("pill");
        let open_url_btn = icon_text_button("network-server-symbolic", "Open URL…");
        open_url_btn.set_tooltip_text(Some("Play a network stream (Ctrl+L)"));
        open_url_btn.add_css_class("pill");
        action_box.append(&open_file_btn);
        action_box.append(&open_folder_btn);
        action_box.append(&open_url_btn);
        hero.append(&action_box);

        let hint = gtk4::Label::new(Some("Drop a video anywhere to play it"));
        hint.set_css_classes(&["caption", "dim-label"]);
        hint.set_margin_top(2);
        hero.append(&hint);

        welcome_box.append(&hero);

        let recent_flow = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(3)
            .column_spacing(12)
            .row_spacing(12)
            .build();
        let recent_group = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        let recent_title = gtk4::Label::builder()
            .label("Continue Watching")
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        recent_group.append(&recent_title);
        recent_group.append(&recent_flow);
        recent_group.set_visible(false);
        let recent_clamp = adw::Clamp::builder()
            .maximum_size(820)
            .margin_start(24)
            .margin_end(24)
            .child(&recent_group)
            .build();
        welcome_box.append(&recent_clamp);
        welcome_scroll.set_child(Some(&welcome_box));

        let welcome_header = adw::HeaderBar::builder().css_classes(["flat"]).build();
        welcome_header.set_title_widget(Some(&adw::WindowTitle::new("LVideos", "Video Player")));
        let welcome_menu_btn = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("Main Menu")
            .css_classes(["flat", "circular"])
            .build();
        welcome_menu_btn.set_menu_model(Some(&menu));
        welcome_header.pack_end(&welcome_menu_btn);

        let welcome_toolbar = adw::ToolbarView::new();
        welcome_toolbar.add_top_bar(&welcome_header);
        welcome_toolbar.set_content(Some(&welcome_scroll));

        // --- Cinema Video Page ------------------------------------------------
        let glarea = gtk4::GLArea::new();
        glarea.set_hexpand(true);
        glarea.set_vexpand(true);
        glarea.set_css_classes(&["lvideos-video-bg"]);

        let title_widget = adw::WindowTitle::new("LVideos", "");
        let badge_label = gtk4::Label::new(None);
        badge_label.set_css_classes(&["lvideos-badge"]);
        badge_label.set_visible(false);
        badge_label.set_valign(gtk4::Align::Center);

        let top_open_btn = gtk4::Button::builder()
            .icon_name("document-open-symbolic")
            .tooltip_text("Open File (Ctrl+O)")
            .css_classes(["flat", "circular"])
            .build();
        let sidebar_toggle_btn = gtk4::Button::builder()
            .icon_name("sidebar-show-right-symbolic")
            .tooltip_text("Side Panel (P / T / C / X)")
            .css_classes(["flat", "circular"])
            .build();
        let top_menu_btn = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("Main Menu")
            .css_classes(["flat", "circular"])
            .build();
        top_menu_btn.set_menu_model(Some(&menu));

        let pill = |halign: gtk4::Align| {
            let b = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            b.set_css_classes(&["lvideos-pill"]);
            b.set_halign(halign);
            b
        };
        let left_pill = pill(gtk4::Align::Start);
        left_pill.append(&gtk4::WindowControls::new(gtk4::PackType::Start));
        left_pill.append(&title_widget);
        let right_pill = pill(gtk4::Align::End);
        right_pill.append(&badge_label);
        right_pill.append(&top_open_btn);
        right_pill.append(&sidebar_toggle_btn);
        right_pill.append(&top_menu_btn);
        right_pill.append(&gtk4::WindowControls::new(gtk4::PackType::End));

        let top_revealer_for = |child: &gtk4::Box, halign: gtk4::Align| {
            let handle = gtk4::WindowHandle::new();
            handle.set_child(Some(child));
            gtk4::Revealer::builder()
                .transition_type(gtk4::RevealerTransitionType::Crossfade)
                .transition_duration(220)
                .reveal_child(true)
                .halign(halign)
                .valign(gtk4::Align::Start)
                .child(&handle)
                .build()
        };
        let top_revealer = top_revealer_for(&left_pill, gtk4::Align::Start);
        let top_right = top_revealer_for(&right_pill, gtk4::Align::End);
        top_revealer
            .bind_property("reveal-child", &top_right, "reveal-child")
            .sync_create()
            .build();

        // Center OSD feedback + buffering
        let osd_label = gtk4::Label::new(None);
        osd_label.set_css_classes(&["osd", "lvideos-osd-pill"]);
        let osd_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::Crossfade)
            .transition_duration(150)
            .reveal_child(false)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .can_target(false)
            .child(&osd_label)
            .build();

        let buffering_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        buffering_box.set_css_classes(&["osd", "lvideos-osd-pill"]);
        buffering_box.set_halign(gtk4::Align::Center);
        buffering_box.set_valign(gtk4::Align::Center);
        buffering_box.set_margin_bottom(96);
        buffering_box.set_visible(false);
        buffering_box.set_can_target(false);
        buffering_box.append(&adw::Spinner::new());
        buffering_box.append(&gtk4::Label::new(Some("Buffering…")));

        // Bottom floating controls
        let seek_adj = gtk4::Adjustment::new(0.0, 0.0, 1.0, 1.0, 10.0, 0.0);
        let seek = gtk4::Scale::new(gtk4::Orientation::Horizontal, Some(&seek_adj));
        seek.set_hexpand(true);
        seek.set_draw_value(false);
        seek.set_css_classes(&["lvideos-seek"]);

        let seek_markers = gtk4::DrawingArea::new();
        seek_markers.set_hexpand(true);
        seek_markers.set_content_height(34);

        let seek_overlay = gtk4::Overlay::new();
        seek_overlay.set_hexpand(true);
        seek_overlay.set_child(Some(&seek_markers));
        seek_overlay.add_overlay(&seek);
        seek_adj.connect_value_changed({
            let area = seek_markers.clone();
            move |_| area.queue_draw()
        });

        let pos_label = gtk4::Label::new(Some("0:00"));
        pos_label.set_css_classes(&["lvideos-hud-time"]);
        pos_label.set_width_chars(5);
        pos_label.set_xalign(0.0);
        let dur_label = gtk4::Label::new(Some("0:00"));
        dur_label.set_css_classes(&["lvideos-hud-time"]);
        dur_label.set_width_chars(5);
        dur_label.set_xalign(1.0);
        let dur_btn = gtk4::Button::builder()
            .child(&dur_label)
            .css_classes(["flat", "lvideos-duration"])
            .tooltip_text("Click to toggle remaining time")
            .build();

        let seek_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        seek_row.append(&pos_label);
        seek_row.append(&seek_overlay);
        seek_row.append(&dur_btn);

        let ab_chip = gtk4::Label::new(None);
        ab_chip.set_css_classes(&["lvideos-ab-chip"]);
        ab_chip.set_visible(false);
        ab_chip.set_valign(gtk4::Align::Center);

        let prev_btn = gtk4::Button::builder()
            .icon_name("media-skip-backward-symbolic")
            .tooltip_text("Previous in queue")
            .css_classes(["flat", "circular"])
            .sensitive(false)
            .build();
        let back10_btn = gtk4::Button::builder()
            .icon_name("media-seek-backward-symbolic")
            .tooltip_text("Back 10 seconds (J)")
            .css_classes(["flat", "circular"])
            .build();
        let play_btn = gtk4::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text("Play / Pause (Space)")
            .css_classes(["circular", "lvideos-play"])
            .build();
        let fwd10_btn = gtk4::Button::builder()
            .icon_name("media-seek-forward-symbolic")
            .tooltip_text("Forward 10 seconds (L)")
            .css_classes(["flat", "circular"])
            .build();
        let next_btn = gtk4::Button::builder()
            .icon_name("media-skip-forward-symbolic")
            .tooltip_text("Next in queue")
            .css_classes(["flat", "circular"])
            .sensitive(false)
            .build();

        let vol_adj = gtk4::Adjustment::new(100.0, 0.0, 150.0, 2.0, 10.0, 0.0);
        let vol_scale = gtk4::Scale::new(gtk4::Orientation::Horizontal, Some(&vol_adj));
        vol_scale.set_hexpand(true);
        vol_scale.set_width_request(180);
        vol_scale.set_draw_value(false);
        let vol_label = gtk4::Label::new(Some("100%"));
        vol_label.set_css_classes(&["lvideos-num"]);
        vol_label.set_width_chars(5);
        vol_label.set_xalign(1.0);
        let mute_btn = gtk4::ToggleButton::builder()
            .tooltip_text("Mute audio")
            .build();
        let mute_content = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        mute_content.append(&gtk4::Image::from_icon_name("audio-volume-muted-symbolic"));
        mute_content.append(&gtk4::Label::new(Some("Mute")));
        mute_btn.set_child(Some(&mute_content));

        let vol_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        vol_pop_box.set_margin_top(12);
        vol_pop_box.set_margin_bottom(12);
        vol_pop_box.set_margin_start(12);
        vol_pop_box.set_margin_end(12);
        let vol_title = gtk4::Label::new(Some("Volume"));
        vol_title.set_css_classes(&["caption", "dim-label"]);
        vol_title.set_halign(gtk4::Align::Start);
        vol_pop_box.append(&vol_title);
        let vol_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        vol_row.append(&vol_scale);
        vol_row.append(&vol_label);
        vol_pop_box.append(&vol_row);
        vol_pop_box.append(&mute_btn);
        let vol_pop = gtk4::Popover::builder().child(&vol_pop_box).build();
        let vol_btn = gtk4::MenuButton::builder()
            .icon_name("audio-volume-high-symbolic")
            .tooltip_text("Volume")
            .popover(&vol_pop)
            .css_classes(["flat", "circular"])
            .build();
        vol_pop.set_position(gtk4::PositionType::Top);
        vol_pop.set_offset(0, -8);

        let speed_label = gtk4::Label::new(Some("1.00×"));
        speed_label.set_css_classes(&["lvideos-hud-time"]);
        speed_label.set_width_chars(5);
        let speed_checks: Rc<RefCell<Vec<(f64, gtk4::Image)>>> = Rc::new(RefCell::new(Vec::new()));
        let speed_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .build();
        for speed in SPEEDS {
            let row = gtk4::ListBoxRow::new();
            let content = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            content.set_margin_top(6);
            content.set_margin_bottom(6);
            content.set_margin_start(12);
            content.set_margin_end(16);
            let check = gtk4::Image::from_icon_name("object-select-symbolic");
            check.set_visible((speed - 1.0).abs() < 0.001);
            content.append(&check);
            content.append(&gtk4::Label::new(Some(&speed_text(speed))));
            row.set_child(Some(&content));
            speed_list.append(&row);
            speed_checks.borrow_mut().push((speed, check));
        }
        let speed_pop = gtk4::Popover::builder().child(&speed_list).build();
        speed_list.connect_row_activated({
            let p = player.clone();
            let label = speed_label.clone();
            let checks = speed_checks.clone();
            let pop = speed_pop.clone();
            move |_, row| {
                if let Some(&speed) = SPEEDS.get(row.index() as usize) {
                    p.set_speed(speed);
                    label.set_text(&speed_text(speed));
                    sync_speed_checks(&checks.borrow(), speed);
                    pop.popdown();
                }
            }
        });
        let speed_btn = gtk4::MenuButton::builder()
            .child(&speed_label)
            .popover(&speed_pop)
            .tooltip_text("Playback speed")
            .css_classes(["flat"])
            .build();
        speed_pop.set_position(gtk4::PositionType::Top);
        speed_pop.set_offset(0, -8);

        let tracks_quick_btn = gtk4::Button::builder()
            .icon_name("media-view-subtitles-symbolic")
            .tooltip_text("Tracks & Subtitles (T)")
            .css_classes(["flat", "circular"])
            .build();
        let fx_quick_btn = gtk4::Button::builder()
            .icon_name("preferences-system-symbolic")
            .tooltip_text("Video & Audio FX (X)")
            .css_classes(["flat", "circular"])
            .build();
        let fs_btn = gtk4::Button::builder()
            .icon_name("view-fullscreen-symbolic")
            .tooltip_text("Fullscreen (F)")
            .css_classes(["flat", "circular"])
            .build();

        let left_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        left_row.set_valign(gtk4::Align::Center);
        left_row.append(&ab_chip);

        let center_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        center_row.set_halign(gtk4::Align::Center);
        center_row.append(&prev_btn);
        center_row.append(&back10_btn);
        center_row.append(&play_btn);
        center_row.append(&fwd10_btn);
        center_row.append(&next_btn);

        let right_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        right_row.set_halign(gtk4::Align::End);
        right_row.set_valign(gtk4::Align::Center);
        right_row.append(&speed_btn);
        right_row.append(&tracks_quick_btn);
        right_row.append(&fx_quick_btn);
        right_row.append(&fs_btn);

        // Bez kolejki strzałki poprzedni/następny są tylko szumem.
        for b in [&prev_btn, &next_btn] {
            b.bind_property("sensitive", b, "visible").sync_create().build();
        }
        let start_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        start_row.append(&vol_btn);
        start_row.append(&left_row);
        let mid_row = gtk4::CenterBox::new();
        mid_row.set_start_widget(Some(&start_row));
        mid_row.set_center_widget(Some(&center_row));
        mid_row.set_end_widget(Some(&right_row));

        let controls_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        controls_box.set_css_classes(&["lvideos-osd-bar"]);
        controls_box.append(&seek_row);
        controls_box.append(&mid_row);
        let clamp = adw::Clamp::builder()
            .maximum_size(1000)
            .tightening_threshold(900)
            .margin_start(16)
            .margin_end(16)
            .margin_bottom(16)
            .child(&controls_box)
            .build();

        let bottom_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideUp)
            .transition_duration(240)
            .reveal_child(true)
            .valign(gtk4::Align::End)
            .child(&clamp)
            .build();

        let video_overlay = gtk4::Overlay::new();
        video_overlay.set_vexpand(true);
        video_overlay.set_hexpand(true);
        video_overlay.set_child(Some(&glarea));
        video_overlay.add_overlay(&osd_revealer);
        video_overlay.add_overlay(&buffering_box);
        video_overlay.add_overlay(&top_revealer);
        video_overlay.add_overlay(&top_right);
        video_overlay.add_overlay(&bottom_revealer);

        let player_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        player_vbox.append(&video_overlay);

        let split = adw::OverlaySplitView::builder()
            .sidebar_position(gtk4::PackType::End)
            .collapsed(false)
            .show_sidebar(false)
            .max_sidebar_width(420.0)
            .min_sidebar_width(340.0)
            .content(&player_vbox)
            .build();

        let root_stack = gtk4::Stack::builder()
            .transition_type(gtk4::StackTransitionType::Crossfade)
            .transition_duration(200)
            .build();
        root_stack.add_named(&welcome_toolbar, Some("welcome"));
        root_stack.add_named(&split, Some("player"));
        root_stack.set_visible_child_name("welcome");

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("LVideos")
            .default_width(1140)
            .default_height(680)
            .content(&root_stack)
            .build();

        let win_weak = window.downgrade();
        let split_weak = split.downgrade();
        let osd_rev_c = osd_revealer.clone();
        let osd_lbl_c = osd_label.clone();
        let osd_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let osd_fn: Rc<dyn Fn(&str)> = {
            let osd_src = osd_source.clone();
            Rc::new(move |msg: &str| {
                osd_lbl_c.set_text(msg);
                osd_rev_c.set_reveal_child(true);
                if let Some(id) = osd_src.borrow_mut().take() {
                    id.remove();
                }
                let r = osd_rev_c.clone();
                let s = osd_src.clone();
                let id = glib::timeout_add_local_once(Duration::from_millis(1400), move || {
                    r.set_reveal_child(false);
                    *s.borrow_mut() = None;
                });
                *osd_src.borrow_mut() = Some(id);
            })
        };

        let p_open_cb = player.clone();
        let w_open_cb = win_weak.clone();
        let stack_open_cb = root_stack.downgrade();
        let on_open_files: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(w) = w_open_cb.upgrade() {
                pick_files_dialog(&w, &p_open_cb, stack_open_cb.clone());
            }
        });

        let p_sub_cb = player.clone();
        let w_sub_cb = win_weak.clone();
        let on_open_sub: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(w) = w_sub_cb.upgrade() {
                pick_sub_dialog(&w, &p_sub_cb);
            }
        });

        let on_close_sidebar: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(sp) = split_weak.upgrade() {
                sp.set_show_sidebar(false);
            }
        });

        let sidebar = SidebarUi::build(
            player.clone(),
            fx_state.clone(),
            osd_fn.clone(),
            on_open_files.clone(),
            on_open_sub.clone(),
            on_close_sidebar,
        );
        split.set_sidebar(Some(&sidebar.root));

        let chapter_times: Rc<RefCell<Vec<f64>>> = Rc::new(RefCell::new(Vec::new()));
        let ab_points: Rc<Cell<(Option<f64>, Option<f64>)>> = Rc::new(Cell::new((None, None)));

        let inner = Rc::new(Inner {
            window,
            root_stack,
            split,
            glarea,
            render_ctx: RefCell::new(None),
            top_revealer,
            bottom_revealer,
            osd_revealer,
            osd_label,
            buffering_box,
            title_widget,
            badge_label,
            ab_chip,
            seek_adj,
            seek,
            seek_markers,
            pos_label,
            dur_label,
            play_btn,
            prev_btn,
            next_btn,
            vol_btn,
            vol_adj,
            vol_label,
            mute_btn,
            speed_label,
            speed_checks,
            fs_btn,
            recent_group,
            recent_flow,
            sidebar,
            player,
            fx_state,
            mpris,
            rx: RefCell::new(rx),
            mpris_rx: RefCell::new(mpris_rx),
            duration: Cell::new(0.0),
            pos: Cell::new(0.0),
            playing: Cell::new(false),
            has_media: Cell::new(false),
            remaining_mode: Cell::new(false),
            user_seek: Cell::new(None),
            vol_guard: Cell::new(false),
            current_path: RefCell::new(String::new()),
            current_speed: Cell::new(1.0),
            chapter_times,
            ab_points,
            inhibit_cookie: Cell::new(0),
            last_recent_save: Cell::new(Instant::now()),
            last_seek: Cell::new(Instant::now() - Duration::from_secs(1)),
            hide_source: RefCell::new(None),
            osd_source,
            frames: Frames::new(),
            top_right,
            fitted_path: RefCell::new(String::new()),
        });

        let this = Self(inner);
        this.wire_seek_markers();
        this.wire_fullscreen_notify();
        this.wire_glarea();
        this.wire_controls(
            &open_file_btn,
            &open_folder_btn,
            &open_url_btn,
            &top_open_btn,
            &sidebar_toggle_btn,
            &dur_btn,
            &back10_btn,
            &fwd10_btn,
            &vol_scale,
            &tracks_quick_btn,
            &fx_quick_btn,
        );
        this.wire_actions();
        this.wire_gestures_and_keys();
        this.wire_drop();
        this.refresh_recent();
        this.drain_events();
        this
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.0.window
    }

    pub fn open_uris(&self, uris: &[String]) {
        if uris.is_empty() {
            return;
        }
        let first = &uris[0];
        self.0.player.open(first);
        for extra in uris.iter().skip(1) {
            self.0.player.enqueue(extra);
        }
        self.0.root_stack.set_visible_child_name("player");
    }

    pub fn open_paths(&self, paths: &[PathBuf]) {
        let strs: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        self.open_uris(&strs);
    }

    pub fn prepare_close(&self) {
        self.record_current_recent();
        self.uninhibit();
        self.0.frames.cleanup();
    }

    fn record_current_recent(&self) {
        let path = self.0.current_path.borrow().clone();
        if path.is_empty() {
            return;
        }
        let title = self.0.title_widget.title().to_string();
        let pos = self.0.pos.get();
        let dur = self.0.duration.get();
        store::record_recent(&path, &title, pos, dur);
        self.0.last_recent_save.set(Instant::now());
    }

    fn uninhibit(&self) {
        let cookie = self.0.inhibit_cookie.get();
        if cookie != 0 {
            if let Some(app) = self.0.window.application() {
                app.uninhibit(cookie);
            }
            self.0.inhibit_cookie.set(0);
        }
    }

    fn sync_inhibit(&self) {
        let should_inhibit = self.0.playing.get() && self.0.has_media.get();
        let cookie = self.0.inhibit_cookie.get();
        if should_inhibit && cookie == 0 {
            if let Some(app) = self.0.window.application() {
                let c = app.inhibit(
                    Some(&self.0.window),
                    gtk4::ApplicationInhibitFlags::IDLE,
                    Some("Playing video"),
                );
                self.0.inhibit_cookie.set(c);
            }
        } else if !should_inhibit && cookie != 0 {
            self.uninhibit();
        }
    }

    fn wire_seek_markers(&self) {
        let weak = Rc::downgrade(&self.0);
        self.0.seek_markers.set_draw_func(move |_area, cr, w, h| {
            let Some(i) = weak.upgrade() else { return };
            let dur = i.duration.get();
            if dur <= 0.5 || w <= 16 {
                return;
            }
            let rect = i.seek.range_rect();
            let pad = rect.x() as f64;
            let track_w = (rect.width() as f64).max(1.0);
            let hf = h as f64;
            let cy = hf / 2.0;
            let played = (i.seek_adj.value() / dur).clamp(0.0, 1.0) * track_w;

            let _ = cr.save();
            rounded(cr, pad, 0.0, track_w, hf, 9.0);
            cr.clip();
            if let Some(first) = i.frames.at(0.0) {
                let tile_w = (hf * first.width() as f64 / first.height().max(1) as f64).max(8.0);
                let n = (track_w / tile_w).ceil() as usize;
                for j in 0..n {
                    let x = pad + j as f64 * tile_w;
                    let at = ((j as f64 + 0.5) * tile_w / track_w).min(1.0) * dur;
                    if let Some(frame) = i.frames.at(at) {
                        let _ = cr.save();
                        cr.translate(x, 0.0);
                        cr.scale(tile_w / frame.width() as f64, hf / frame.height() as f64);
                        cr.set_source_pixbuf(&frame, 0.0, 0.0);
                        let _ = cr.paint();
                        let _ = cr.restore();
                    }
                }
                cr.set_source_rgba(0.06, 0.07, 0.09, 0.66);
                cr.rectangle(pad + played, 0.0, track_w - played, hf);
                let _ = cr.fill();
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
                cr.rectangle(pad, cy - 3.0, track_w, 6.0);
                let _ = cr.fill();
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
                cr.rectangle(pad, cy - 3.0, played, 6.0);
                let _ = cr.fill();
            }
            let _ = cr.restore();

            // A-B loop range / markers
            let (a, b) = i.ab_points.get();
            if let (Some(av), Some(bv)) = (a, b) {
                let x1 = pad + (av / dur).clamp(0.0, 1.0) * track_w;
                let x2 = pad + (bv / dur).clamp(0.0, 1.0) * track_w;
                let left = x1.min(x2);
                let span = (x2 - x1).abs().max(2.0);
                cr.set_source_rgba(0.976, 0.941, 0.420, 0.55);
                cr.rectangle(left, cy - 3.0, span, 6.0);
                let _ = cr.fill();
            }
            for pt in [a, b].into_iter().flatten() {
                let x = pad + (pt / dur).clamp(0.0, 1.0) * track_w;
                cr.set_source_rgba(0.976, 0.941, 0.420, 0.95);
                cr.rectangle(x - 1.0, cy - 5.5, 2.0, 11.0);
                let _ = cr.fill();
            }

            // Chapter ticks
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.55);
            for &t in i.chapter_times.borrow().iter() {
                if t <= 0.0 || t >= dur {
                    continue;
                }
                let x = pad + (t / dur).clamp(0.0, 1.0) * track_w;
                cr.rectangle(x - 0.75, cy - 4.0, 1.5, 8.0);
                let _ = cr.fill();
            }
        });
    }

    fn wire_fullscreen_notify(&self) {
        let weak = Rc::downgrade(&self.0);
        self.0.window.connect_fullscreened_notify(move |win| {
            let Some(i) = weak.upgrade() else { return };
            i.fs_btn.set_icon_name(if win.is_fullscreen() {
                "view-restore-symbolic"
            } else {
                "view-fullscreen-symbolic"
            });
        });
    }

    fn start_frames(&self, path: &str, duration: f64) {
        self.0.frames.start(path, duration);
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let Some(i) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            i.seek_markers.queue_draw();
            if i.frames.busy() && *i.current_path.borrow() != "" {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    /// Okno przyjmuje proporcje filmu, dzięki czemu nie ma czarnych pasów.
    fn fit_window_to_video(&self) {
        let i = &self.0;
        let path = i.current_path.borrow().clone();
        if path.is_empty()
            || *i.fitted_path.borrow() == path
            || i.window.is_fullscreen()
            || i.window.is_maximized()
            || i.split.shows_sidebar()
        {
            return;
        }
        let (Some(vw), Some(vh)) = (i.player.get_i64("dwidth"), i.player.get_i64("dheight")) else {
            return;
        };
        let Some(monitor) = i
            .window
            .surface()
            .and_then(|s| gdk::prelude::DisplayExt::monitor_at_surface(&s.display(), &s))
        else {
            return;
        };
        let geo = monitor.geometry();
        let (w, h) = fit_size(
            (vw as f64, vh as f64),
            (i.window.width() as f64, i.window.height() as f64),
            (geo.width() as f64 * 0.85, geo.height() as f64 * 0.85),
        );
        // Ramka okna (gdy kompozytor jej nie wydziela) nie może wchodzić w proporcje filmu.
        let extra = |window: i32, video: i32| match window - video {
            d @ 0..=32 if video > 0 => d,
            _ => 0,
        };
        let extra_w = extra(i.window.width(), i.glarea.width());
        let extra_h = extra(i.window.height(), i.glarea.height());
        i.window.set_default_size(w + extra_w, h + extra_h);
        *i.fitted_path.borrow_mut() = path;
    }

    fn show_osd(&self, msg: &str) {
        self.0.osd_label.set_text(msg);
        self.0.osd_revealer.set_reveal_child(true);
        if let Some(id) = self.0.osd_source.borrow_mut().take() {
            id.remove();
        }
        let weak = Rc::downgrade(&self.0);
        let id = glib::timeout_add_local_once(Duration::from_millis(1400), move || {
            if let Some(i) = weak.upgrade() {
                i.osd_revealer.set_reveal_child(false);
                *i.osd_source.borrow_mut() = None;
            }
        });
        *self.0.osd_source.borrow_mut() = Some(id);
    }

    fn reset_hud_timer(&self) {
        self.0.top_revealer.set_reveal_child(true);
        self.0.bottom_revealer.set_reveal_child(true);
        self.0.glarea.set_cursor(None);
        if let Some(id) = self.0.hide_source.borrow_mut().take() {
            id.remove();
        }
        let weak = Rc::downgrade(&self.0);
        let id = glib::timeout_add_local_once(Duration::from_millis(HIDE_DELAY_MS), move || {
            if let Some(i) = weak.upgrade() {
                if i.has_media.get() && i.playing.get() && !i.split.shows_sidebar() {
                    i.top_revealer.set_reveal_child(false);
                    i.bottom_revealer.set_reveal_child(false);
                    i.glarea
                        .set_cursor(gdk::Cursor::from_name("none", None).as_ref());
                }
                *i.hide_source.borrow_mut() = None;
            }
        });
        *self.0.hide_source.borrow_mut() = Some(id);
    }

    fn wire_glarea(&self) {
        let weak = Rc::downgrade(&self.0);
        self.0.glarea.connect_realize(move |area| {
            area.make_current();
            if area.error().is_some() {
                eprintln!("lvideos: GLArea realize error: {:?}", area.error());
                return;
            }
            let Some(i) = weak.upgrade() else { return };
            let area_weak: glib::SendWeakRef<gtk4::GLArea> = area.downgrade().into();
            match GtkMpvRender::new(i.player.mpv.clone(), area_weak) {
                Ok(rc) => {
                    *i.render_ctx.borrow_mut() = Some(rc);
                    render::mark_ready_and_flush();
                }
                Err(e) => eprintln!("lvideos: {e}"),
            }
        });

        let weak = Rc::downgrade(&self.0);
        self.0.glarea.connect_unrealize(move |area| {
            area.make_current();
            render::mark_unready();
            if let Some(i) = weak.upgrade() {
                *i.render_ctx.borrow_mut() = None;
            }
        });

        let weak = Rc::downgrade(&self.0);
        self.0.glarea.connect_render(move |area, _ctx| {
            if let Some(i) = weak.upgrade() {
                if let Some(rc) = i.render_ctx.borrow().as_ref() {
                    let scale = area.scale_factor();
                    let w = area.width() * scale;
                    let h = area.height() * scale;
                    let fbo = render::current_fbo();
                    rc.render(fbo, w, h);
                }
            }
            glib::Propagation::Stop
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn wire_controls(
        &self,
        open_file_btn: &gtk4::Button,
        open_folder_btn: &gtk4::Button,
        open_url_btn: &gtk4::Button,
        top_open_btn: &gtk4::Button,
        sidebar_toggle_btn: &gtk4::Button,
        dur_btn: &gtk4::Button,
        back10_btn: &gtk4::Button,
        fwd10_btn: &gtk4::Button,
        vol_scale: &gtk4::Scale,
        tracks_quick_btn: &gtk4::Button,
        fx_quick_btn: &gtk4::Button,
    ) {
        for btn in [open_file_btn, top_open_btn] {
            let this = self.clone();
            btn.connect_clicked(move |_| {
                pick_files_dialog(&this.0.window, &this.0.player, this.0.root_stack.downgrade());
            });
        }
        {
            let this = self.clone();
            open_folder_btn.connect_clicked(move |_| {
                pick_folder_dialog(&this.0.window, &this.0.player, this.0.root_stack.downgrade());
            });
        }
        {
            let this = self.clone();
            open_url_btn.connect_clicked(move |_| {
                this.show_open_url_dialog();
            });
        }
        {
            let this = self.clone();
            sidebar_toggle_btn.connect_clicked(move |_| {
                let show = !this.0.split.shows_sidebar();
                this.0.split.set_show_sidebar(show);
                this.reset_hud_timer();
            });
        }
        {
            let this = self.clone();
            tracks_quick_btn.connect_clicked(move |_| {
                this.toggle_sidebar_tab("tracks");
            });
        }
        {
            let this = self.clone();
            fx_quick_btn.connect_clicked(move |_| {
                this.toggle_sidebar_tab("fx");
            });
        }
        {
            let this = self.clone();
            self.0.play_btn.connect_clicked(move |_| {
                this.0.player.toggle_pause();
                this.reset_hud_timer();
            });
        }
        {
            let this = self.clone();
            back10_btn.connect_clicked(move |_| {
                this.0.player.seek_rel(-10.0);
                this.show_osd("−10 s");
                this.reset_hud_timer();
            });
        }
        {
            let this = self.clone();
            fwd10_btn.connect_clicked(move |_| {
                this.0.player.seek_rel(10.0);
                this.show_osd("+10 s");
                this.reset_hud_timer();
            });
        }
        {
            let this = self.clone();
            self.0.prev_btn.connect_clicked(move |_| {
                this.0.player.playlist_step(false);
                this.reset_hud_timer();
            });
        }
        {
            let this = self.clone();
            self.0.next_btn.connect_clicked(move |_| {
                this.0.player.playlist_step(true);
                this.reset_hud_timer();
            });
        }
        {
            let this = self.clone();
            dur_btn.connect_clicked(move |_| {
                this.0.remaining_mode.set(!this.0.remaining_mode.get());
                this.update_time_labels();
            });
        }

        // Seek bar scrubbing. GtkScale przejmuje gest przeciągania, więc nie da się
        // wiarygodnie wykryć puszczenia przycisku; suwak „należy” do użytkownika
        // przez chwilę po ostatniej jego zmianie.
        {
            let this = self.clone();
            self.0.seek.connect_change_value(move |_, _, val| {
                let dur = this.0.duration.get();
                let target = val.clamp(0.0, dur.max(0.0));
                this.0.pos.set(target);
                this.update_time_labels();
                this.0.user_seek.set(Some(Instant::now()));
                if this.0.last_seek.get().elapsed().as_millis() >= SEEK_THROTTLE_MS {
                    this.0.last_seek.set(Instant::now());
                    this.0.player.seek_abs(target);
                } else {
                    // Ostatnia pozycja przeciągnięcia nie może zginąć w dławieniu.
                    let late = this.clone();
                    let stamp = this.0.user_seek.get();
                    glib::timeout_add_local_once(
                        Duration::from_millis(SEEK_THROTTLE_MS as u64),
                        move || {
                            if late.0.user_seek.get() == stamp {
                                late.0.last_seek.set(Instant::now());
                                late.0.player.seek_abs(target);
                            }
                        },
                    );
                }
                this.reset_hud_timer();
                glib::Propagation::Proceed
            });

            // Hover thumbnail preview above scrubber
            let thumb_pic = gtk4::Picture::builder()
                .width_request(192)
                .height_request(108)
                .content_fit(gtk4::ContentFit::Cover)
                .can_shrink(true)
                .build();
            let thumb_lbl = gtk4::Label::builder()
                .label("0:00")
                .css_classes(["lvideos-time"])
                .build();
            let thumb_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            thumb_box.append(&thumb_pic);
            thumb_box.append(&thumb_lbl);
            let thumb_pop = gtk4::Popover::builder()
                .autohide(false)
                .has_arrow(false)
                .position(gtk4::PositionType::Top)
                .can_target(false)
                .child(&thumb_box)
                .build();
            thumb_pop.set_parent(&self.0.seek);
            thumb_pop.add_css_class("lvideos-thumb-pop");

            let seek_mot = gtk4::EventControllerMotion::new();

            let this_m = self.clone();
            let pop_m = thumb_pop.clone();
            let lbl_m = thumb_lbl.clone();
            let pic_m = thumb_pic.clone();
            // GTK powtarza „ruch” w tym samym punkcie po każdym przeliczeniu układu;
            // takie powtórki pomijamy.
            let last_x = Rc::new(Cell::new(f64::NAN));
            let last_x_leave = last_x.clone();
            seek_mot.connect_motion(move |_, x, _| {
                if (last_x.replace(x) - x).abs() < 0.5 {
                    return;
                }
                let dur = this_m.0.duration.get();
                let track = this_m.0.seek.range_rect();
                let w = track.width() as f64;
                if dur <= 0.5 || w <= 4.0 {
                    pop_m.popdown();
                    return;
                }
                let frac = ((x - track.x() as f64) / w).clamp(0.0, 1.0);
                let target_s = frac * dur;
                let total = target_s.round() as u64;
                let h = total / 3600;
                let m = (total % 3600) / 60;
                let s = total % 60;
                if h > 0 {
                    lbl_m.set_text(&format!("{h}:{m:02}:{s:02}"));
                } else {
                    lbl_m.set_text(&format!("{m}:{s:02}"));
                }
                pop_m.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, 0, 1, 1)));
                match this_m.0.frames.at(target_s) {
                    Some(frame) => {
                        #[allow(deprecated)] // zamiennik wymagałby ręcznego kopiowania pikseli
                        pic_m.set_paintable(Some(&gdk::Texture::for_pixbuf(&frame)));
                        pic_m.set_visible(true);
                    }
                    None => pic_m.set_visible(false),
                }
                if !pop_m.is_visible() {
                    pop_m.popup();
                }
            });

            let pop_l = thumb_pop.clone();
            seek_mot.connect_leave(move |_| {
                last_x_leave.set(f64::NAN);
                pop_l.popdown();
            });
            self.0.seek.add_controller(seek_mot);
        }

        // Volume & Mute
        {
            let this = self.clone();
            vol_scale.connect_value_changed(move |s| {
                if this.0.vol_guard.get() {
                    return;
                }
                let v = s.value();
                this.0.player.set_volume(v);
                update_volume_display(&this.0, v);
                this.show_osd(&format!("Volume {}%", v.round() as i32));
            });
        }
        {
            let this = self.clone();
            self.0.mute_btn.connect_toggled(move |b| {
                if this.0.vol_guard.get() {
                    return;
                }
                let muted = b.is_active();
                this.0.player.set("mute", if muted { "yes" } else { "no" });
                update_volume_display(&this.0, this.0.vol_adj.value());
                this.show_osd(if muted { "Muted" } else { "Unmuted" });
            });
        }

        // Fullscreen
        {
            let this = self.clone();
            self.0.fs_btn.connect_clicked(move |_| {
                this.toggle_fullscreen();
            });
        }
    }

    fn wire_actions(&self) {
        let act_open = gio::SimpleAction::new("open", None);
        let t1 = self.clone();
        act_open.connect_activate(move |_, _| {
            pick_files_dialog(&t1.0.window, &t1.0.player, t1.0.root_stack.downgrade());
        });

        let act_folder = gio::SimpleAction::new("open-folder", None);
        let t2 = self.clone();
        act_folder.connect_activate(move |_, _| {
            pick_folder_dialog(&t2.0.window, &t2.0.player, t2.0.root_stack.downgrade());
        });

        let act_url = gio::SimpleAction::new("open-url", None);
        let t3 = self.clone();
        act_url.connect_activate(move |_, _| {
            t3.show_open_url_dialog();
        });

        let act_shortcuts = gio::SimpleAction::new("shortcuts", None);
        let t4 = self.clone();
        act_shortcuts.connect_activate(move |_, _| {
            let dialog = adw::ShortcutsDialog::new();
            let playback = adw::ShortcutsSection::new(Some("Playback"));
            playback.add(adw::ShortcutsItem::new("Play / Pause", "space"));
            playback.add(adw::ShortcutsItem::new("Play / Pause", "k"));
            playback.add(adw::ShortcutsItem::new("Back 10 seconds", "j"));
            playback.add(adw::ShortcutsItem::new("Forward 10 seconds", "l"));
            playback.add(adw::ShortcutsItem::new("Seek backward", "Left"));
            playback.add(adw::ShortcutsItem::new("Seek forward", "Right"));
            playback.add(adw::ShortcutsItem::new("Volume up", "Up"));
            playback.add(adw::ShortcutsItem::new("Volume down", "Down"));
            playback.add(adw::ShortcutsItem::new("Mute", "m"));
            dialog.add(playback);

            let navigation = adw::ShortcutsSection::new(Some("Navigation"));
            navigation.add(adw::ShortcutsItem::new("Seek backward 30 s", "<Shift>Left"));
            navigation.add(adw::ShortcutsItem::new("Seek forward 30 s", "<Shift>Right"));
            navigation.add(adw::ShortcutsItem::new("Cycle A-B loop", "<Shift>l"));
            navigation.add(adw::ShortcutsItem::new("Previous frame", "comma"));
            navigation.add(adw::ShortcutsItem::new("Next frame", "period"));
            navigation.add(adw::ShortcutsItem::new("Slower playback", "bracketleft"));
            navigation.add(adw::ShortcutsItem::new("Faster playback", "bracketright"));
            navigation.add(adw::ShortcutsItem::new("Reset playback speed", "BackSpace"));
            dialog.add(navigation);

            let panels = adw::ShortcutsSection::new(Some("Panels"));
            panels.add(adw::ShortcutsItem::new("Queue", "p"));
            panels.add(adw::ShortcutsItem::new("Tracks & Subtitles", "t"));
            panels.add(adw::ShortcutsItem::new("Chapters & Bookmarks", "c"));
            panels.add(adw::ShortcutsItem::new("Video & Audio FX", "x"));
            panels.add(adw::ShortcutsItem::new("Fullscreen", "f F11"));
            panels.add(adw::ShortcutsItem::new(
                "Close panel / Leave fullscreen",
                "Escape",
            ));
            dialog.add(panels);

            let file = adw::ShortcutsSection::new(Some("File"));
            file.add(adw::ShortcutsItem::new("Open file", "<Control>o"));
            file.add(adw::ShortcutsItem::new("Open folder", "<Control><Shift>o"));
            file.add(adw::ShortcutsItem::new("Open URL", "<Control>l"));
            file.add(adw::ShortcutsItem::new("Screenshot", "s"));
            file.add(adw::ShortcutsItem::new("Toggle subtitles", "v"));
            file.add(adw::ShortcutsItem::new("Cycle audio track", "a"));
            file.add(adw::ShortcutsItem::new("Quit", "q"));
            dialog.add(file);

            dialog.present(Some(&t4.0.window));
        });

        let act_about = gio::SimpleAction::new("about", None);
        let t5 = self.clone();
        act_about.connect_activate(move |_, _| {
            let about = adw::AboutDialog::builder()
                .application_name("LVideos")
                .application_icon(crate::APP_ID)
                .version(env!("CARGO_PKG_VERSION"))
                .comments("A native Libadwaita video player for CrystalDE, powered by the vivi libmpv2 backend.")
                .developer_name("CrystalDE")
                .developers(vec!["CrystalDE Contributors"])
                .license_type(gtk4::License::Gpl30)
                .build();
            about.present(Some(&t5.0.window));
        });

        self.0.window.add_action(&act_open);
        self.0.window.add_action(&act_folder);
        self.0.window.add_action(&act_url);
        self.0.window.add_action(&act_shortcuts);
        self.0.window.add_action(&act_about);

        if let Some(app) = self.0.window.application() {
            app.set_accels_for_action("win.open", &["<Control>o"]);
            app.set_accels_for_action("win.open-folder", &["<Control><Shift>o"]);
            app.set_accels_for_action("win.open-url", &["<Control>l"]);
            app.set_accels_for_action("win.shortcuts", &["<Control>question"]);
        }
    }

    fn wire_gestures_and_keys(&self) {
        // Mouse motion on GLArea reveals HUD; leaving hides quickly
        let motion = gtk4::EventControllerMotion::new();
        let t_mot = self.clone();
        motion.connect_motion(move |_, _, _| {
            t_mot.reset_hud_timer();
        });
        let t_leave = self.clone();
        motion.connect_leave(move |_| {
            if let Some(id) = t_leave.0.hide_source.borrow_mut().take() {
                id.remove();
            }
            let weak = Rc::downgrade(&t_leave.0);
            let id = glib::timeout_add_local_once(Duration::from_millis(450), move || {
                if let Some(i) = weak.upgrade() {
                    if i.has_media.get() && i.playing.get() && !i.split.shows_sidebar() {
                        i.top_revealer.set_reveal_child(false);
                        i.bottom_revealer.set_reveal_child(false);
                    }
                    *i.hide_source.borrow_mut() = None;
                }
            });
            *t_leave.0.hide_source.borrow_mut() = Some(id);
        });
        self.0.glarea.add_controller(motion);

        // Keep HUD open while hovering bottom/top controls; schedule hide on leave
        for revealer in [&self.0.bottom_revealer, &self.0.top_revealer, &self.0.top_right] {
            let hud_mot = gtk4::EventControllerMotion::new();
            let t_enter = self.clone();
            hud_mot.connect_enter(move |_, _, _| {
                if let Some(id) = t_enter.0.hide_source.borrow_mut().take() {
                    id.remove();
                }
                t_enter.0.top_revealer.set_reveal_child(true);
                t_enter.0.bottom_revealer.set_reveal_child(true);
            });
            let t_lv = self.clone();
            hud_mot.connect_leave(move |_| {
                t_lv.reset_hud_timer();
            });
            revealer.add_controller(hud_mot);
        }

        // Single click = play/pause, Double click = fullscreen
        let click = gtk4::GestureClick::new();
        let t_clk = self.clone();
        click.connect_released(move |_, n_press, _, _| {
            t_clk.reset_hud_timer();
            if n_press == 2 {
                t_clk.toggle_fullscreen();
            } else if n_press == 1 {
                t_clk.0.player.toggle_pause();
            }
        });
        self.0.glarea.add_controller(click);

        // Scroll wheel = volume (Alt+Scroll = video zoom)
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        let t_scr = self.clone();
        let zoom_val = Rc::new(Cell::new(0.0f64));
        scroll.connect_scroll(move |ctrl, _, dy| {
            if ctrl.current_event_state().contains(gdk::ModifierType::ALT_MASK) {
                let next = (zoom_val.get() - dy * 0.10).clamp(-0.5, 2.0);
                zoom_val.set(next);
                t_scr.0.player.set_f64("video-zoom", next);
                let pct = (2.0f64.powf(next) * 100.0).round() as i32;
                t_scr.show_osd(&format!("Zoom {pct}%"));
            } else {
                let cur = t_scr.0.vol_adj.value();
                let next = (cur - dy * 5.0).clamp(0.0, 150.0);
                t_scr.apply_volume(next);
                t_scr.show_osd(&format!("Volume {}%", next.round() as i32));
            }
            glib::Propagation::Stop
        });
        self.0.glarea.add_controller(scroll);

        // Keyboard shortcuts
        let key_ctrl = gtk4::EventControllerKey::new();
        let t_key = self.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            t_key.reset_hud_timer();
            // Strzałki na przełączniku z Calcite zmieniają zakładkę, nie przewijają filmu.
            let on_switcher = gtk4::prelude::GtkWindowExt::focus(&t_key.0.window)
                .is_some_and(|w| w.is::<calcite::segmented::Segmented>());
            if on_switcher
                && matches!(key, gdk::Key::Left | gdk::Key::Right | gdk::Key::Home | gdk::Key::End)
            {
                return glib::Propagation::Proceed;
            }
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            match key {
                gdk::Key::space | gdk::Key::k | gdk::Key::K => {
                    t_key.0.player.toggle_pause();
                    glib::Propagation::Stop
                }
                gdk::Key::Left => {
                    let step = if shift { -30.0 } else { -5.0 };
                    t_key.0.player.seek_rel(step);
                    t_key.show_osd(&format!("{} s", step as i32));
                    glib::Propagation::Stop
                }
                gdk::Key::Right => {
                    let step = if shift { 30.0 } else { 5.0 };
                    t_key.0.player.seek_rel(step);
                    t_key.show_osd(&format!("+{} s", step as i32));
                    glib::Propagation::Stop
                }
                gdk::Key::j | gdk::Key::J => {
                    t_key.0.player.seek_rel(-10.0);
                    t_key.show_osd("−10 s");
                    glib::Propagation::Stop
                }
                gdk::Key::l | gdk::Key::L => {
                    if shift {
                        let msg = abloop::cycle(&t_key.0.player);
                        t_key.0.sidebar.sync_ab_loop(&t_key.0.player);
                        t_key.sync_ab_chip();
                        t_key.show_osd(&msg);
                    } else {
                        t_key.0.player.seek_rel(10.0);
                        t_key.show_osd("+10 s");
                    }
                    glib::Propagation::Stop
                }
                gdk::Key::Up => {
                    let v = (t_key.0.vol_adj.value() + 5.0).min(150.0);
                    t_key.apply_volume(v);
                    t_key.show_osd(&format!("Volume {}%", v.round() as i32));
                    glib::Propagation::Stop
                }
                gdk::Key::Down => {
                    let v = (t_key.0.vol_adj.value() - 5.0).max(0.0);
                    t_key.apply_volume(v);
                    t_key.show_osd(&format!("Volume {}%", v.round() as i32));
                    glib::Propagation::Stop
                }
                gdk::Key::m | gdk::Key::M => {
                    t_key.0.player.toggle_mute();
                    glib::Propagation::Stop
                }
                gdk::Key::f | gdk::Key::F | gdk::Key::F11 => {
                    t_key.toggle_fullscreen();
                    glib::Propagation::Stop
                }
                gdk::Key::Escape => {
                    if t_key.0.split.shows_sidebar() {
                        t_key.0.split.set_show_sidebar(false);
                    } else if t_key.0.window.is_fullscreen() {
                        t_key.toggle_fullscreen();
                    }
                    glib::Propagation::Stop
                }
                gdk::Key::bracketleft => {
                    let s = (t_key.0.player.get_f64("speed").unwrap_or(1.0) - 0.1).max(0.25);
                    t_key.0.player.set_speed(s);
                    t_key.show_osd(&format!("Speed {s:.2}×"));
                    glib::Propagation::Stop
                }
                gdk::Key::bracketright => {
                    let s = (t_key.0.player.get_f64("speed").unwrap_or(1.0) + 0.1).min(4.0);
                    t_key.0.player.set_speed(s);
                    t_key.show_osd(&format!("Speed {s:.2}×"));
                    glib::Propagation::Stop
                }
                gdk::Key::BackSpace => {
                    t_key.0.player.set_speed(1.0);
                    t_key.show_osd("Speed 1.00×");
                    glib::Propagation::Stop
                }
                gdk::Key::p | gdk::Key::P => {
                    t_key.toggle_sidebar_tab("queue");
                    glib::Propagation::Stop
                }
                gdk::Key::t | gdk::Key::T => {
                    t_key.toggle_sidebar_tab("tracks");
                    glib::Propagation::Stop
                }
                gdk::Key::c | gdk::Key::C => {
                    t_key.toggle_sidebar_tab("chapters");
                    glib::Propagation::Stop
                }
                gdk::Key::x | gdk::Key::X => {
                    t_key.toggle_sidebar_tab("fx");
                    glib::Propagation::Stop
                }
                gdk::Key::s | gdk::Key::S => {
                    t_key.0.player.run("screenshot");
                    t_key.show_osd("Screenshot saved");
                    glib::Propagation::Stop
                }
                gdk::Key::v | gdk::Key::V => {
                    t_key.0.player.run("cycle sub-visibility");
                    t_key.show_osd("Subtitles toggled");
                    glib::Propagation::Stop
                }
                gdk::Key::a | gdk::Key::A => {
                    t_key.0.player.run("cycle audio");
                    t_key.show_osd("Audio track cycled");
                    glib::Propagation::Stop
                }
                gdk::Key::comma => {
                    t_key.0.player.run("frame-back-step");
                    glib::Propagation::Stop
                }
                gdk::Key::period => {
                    t_key.0.player.run("frame-step");
                    glib::Propagation::Stop
                }
                gdk::Key::q | gdk::Key::Q => {
                    t_key.0.window.close();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.0.window.add_controller(key_ctrl);
    }

    fn wire_drop(&self) {
        let drop = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let this = self.clone();
        drop.connect_drop(move |_, val, _, _| {
            if let Ok(list) = val.get::<gdk::FileList>() {
                let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
                this.open_paths(&paths);
                return true;
            }
            false
        });
        self.0.window.add_controller(drop);
    }

    fn apply_volume(&self, value: f64) {
        self.0.vol_guard.set(true);
        self.0.vol_adj.set_value(value);
        self.0.vol_guard.set(false);
        self.0.player.set_volume(value);
        update_volume_display(&self.0, value);
    }

    fn toggle_fullscreen(&self) {
        if self.0.window.is_fullscreen() {
            self.0.window.unfullscreen();
        } else {
            self.0.window.fullscreen();
        }
    }

    fn toggle_sidebar_tab(&self, name: &str) {
        let cur_open = self.0.split.shows_sidebar();
        let cur_tab = self
            .0
            .sidebar
            .stack
            .visible_child_name()
            .map(|s| s.to_string());
        if cur_open && cur_tab.as_deref() == Some(name) {
            self.0.split.set_show_sidebar(false);
        } else {
            self.0.sidebar.stack.set_visible_child_name(name);
            self.0.split.set_show_sidebar(true);
        }
    }

    fn update_time_labels(&self) {
        let pos = self.0.pos.get();
        let dur = self.0.duration.get();
        self.0.pos_label.set_text(&store::format_time(pos));
        if self.0.remaining_mode.get() && dur > 0.0 {
            let rem = (dur - pos).max(0.0);
            self.0
                .dur_label
                .set_text(&format!("−{}", store::format_time(rem)));
        } else {
            self.0.dur_label.set_text(&store::format_time(dur));
        }
    }

    fn sync_ab_chip(&self) {
        let (a, b) = abloop::current_points(&self.0.player);
        self.0.ab_points.set((a, b));
        self.0.seek_markers.queue_draw();
        if a.is_some() || b.is_some() {
            self.0.ab_chip.set_text(&abloop::state_text(a, b));
            self.0.ab_chip.set_visible(true);
        } else {
            self.0.ab_chip.set_visible(false);
        }
    }

    fn sync_chapters_overlay(&self) {
        let times: Vec<f64> = self
            .0
            .player
            .chapters()
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        *self.0.chapter_times.borrow_mut() = times;
        self.0.seek_markers.queue_draw();
    }

    fn refresh_recent(&self) {
        self.0.recent_flow.remove_all();
        let items = store::load_recent();
        self.0.recent_group.set_visible(!items.is_empty());
        let dir = self.0.frames.dir().to_path_buf();
        let _ = std::fs::create_dir_all(&dir);
        for item in items.into_iter().take(6) {
            let card = recent_card(&item, &dir);
            let this = self.clone();
            let path = item.path.clone();
            card.connect_clicked(move |_| {
                this.0.player.open(&path);
                this.0.root_stack.set_visible_child_name("player");
            });
            self.0.recent_flow.append(&card);
        }
    }

    fn show_open_url_dialog(&self) {
        let dialog = adw::AlertDialog::builder()
            .heading("Open Network Stream")
            .body("Enter a video or stream URL (HTTP, HTTPS, RTSP).")
            .build();
        let entry = gtk4::Entry::builder()
            .placeholder_text("https://…")
            .activates_default(true)
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("play", "Play");
        dialog.set_response_appearance("play", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("play"));
        let this = self.clone();
        dialog.connect_response(None, move |_, resp| {
            if resp == "play" {
                let u = entry.text().trim().to_string();
                if !u.is_empty() {
                    this.0.player.open(&u);
                    this.0.root_stack.set_visible_child_name("player");
                }
            }
        });
        dialog.present(Some(&self.0.window));
    }

    pub fn drain_events(&self) {
        let i = &self.0;
        let rx = i.rx.borrow();
        let mpris_rx = i.mpris_rx.borrow();
        let mut state_dirty = false;

        while let Ok(ev) = rx.try_recv() {
            match ev {
                PlayerEvent::TimePos(v) => {
                    i.pos.set(v);
                    let held = i.user_seek.get().is_some_and(|t| t.elapsed() < SEEK_HOLD);
                    if !held {
                        i.seek_adj.set_value(v);
                    }
                    self.update_time_labels();
                    if i.playing.get()
                        && i.last_recent_save.get().elapsed().as_secs() >= RECENT_SAVE_INTERVAL_SECS
                    {
                        self.record_current_recent();
                    }
                    state_dirty = true;
                }
                PlayerEvent::Duration(v) => {
                    i.duration.set(v);
                    i.seek_adj.set_upper(v.max(1.0));
                    // Pozycja mogła przyjść przed długością i zostać przycięta.
                    i.seek_adj.set_value(i.pos.get());
                    i.seek_markers.queue_draw();
                    self.update_time_labels();
                    state_dirty = true;
                }
                PlayerEvent::Pause(paused) => {
                    i.playing.set(!paused);
                    i.play_btn.set_icon_name(if paused {
                        "media-playback-start-symbolic"
                    } else {
                        "media-playback-pause-symbolic"
                    });
                    if paused {
                        i.top_revealer.set_reveal_child(true);
                        i.bottom_revealer.set_reveal_child(true);
                        i.glarea.set_cursor(None);
                        self.record_current_recent();
                    } else {
                        self.reset_hud_timer();
                    }
                    self.sync_inhibit();
                    state_dirty = true;
                }
                PlayerEvent::Volume(v) => {
                    i.vol_guard.set(true);
                    i.vol_adj.set_value(v);
                    i.vol_guard.set(false);
                    update_volume_display(i, v);
                    state_dirty = true;
                }
                PlayerEvent::Mute(m) => {
                    i.vol_guard.set(true);
                    i.mute_btn.set_active(m);
                    i.vol_guard.set(false);
                    update_volume_display(i, i.vol_adj.value());
                }
                PlayerEvent::Speed(s) => {
                    i.current_speed.set(s);
                    i.speed_label.set_text(&speed_text(s));
                    sync_speed_checks(&i.speed_checks.borrow(), s);
                    state_dirty = true;
                }
                PlayerEvent::Buffering(b) => {
                    i.buffering_box.set_visible(b);
                }
                PlayerEvent::Title(t) => {
                    if !t.is_empty() {
                        i.title_widget.set_title(&t);
                        i.window.set_title(Some(&format!("{t} — LVideos")));
                        state_dirty = true;
                    }
                }
                PlayerEvent::StartFile => {
                    i.pos.set(0.0);
                    i.duration.set(0.0);
                    i.user_seek.set(None);
                    i.seek_adj.set_value(0.0);
                    self.update_time_labels();
                    i.has_media.set(true);
                    i.root_stack.set_visible_child_name("player");
                    i.buffering_box.set_visible(false);
                    self.reset_hud_timer();
                    self.sync_inhibit();
                    state_dirty = true;
                }
                PlayerEvent::FileLoaded => {
                    i.has_media.set(true);
                    i.root_stack.set_visible_child_name("player");
                    i.buffering_box.set_visible(false);
                    i.fx_state.borrow().apply_all(&i.player);
                    let path = i.player.get("path").unwrap_or_default();
                    *i.current_path.borrow_mut() = path.clone();
                    let title = i
                        .player
                        .get("media-title")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| store::display_name(&path));
                    i.title_widget.set_title(&title);
                    i.window.set_title(Some(&format!("{title} — LVideos")));
                    let badge = i.player.media_badge();
                    i.badge_label.set_text(&badge);
                    i.badge_label.set_visible(!badge.is_empty());

                    let delay = suboffset::apply_saved(&i.player);
                    i.sidebar.sync_sub_delay(delay);

                    let pos = i.player.get_f64("time-pos").unwrap_or(0.0);
                    let dur = i.player.get_f64("duration").unwrap_or(0.0);
                    i.pos.set(pos);
                    i.duration.set(dur);
                    self.start_frames(&path, dur);
                    i.seek_adj.set_upper(dur.max(1.0));
                    i.seek_adj.set_value(pos);
                    self.update_time_labels();
                    i.last_recent_save.set(Instant::now());
                    store::record_recent(&path, &title, pos, dur);
                    i.sidebar.refresh_lists(&i.player);
                    i.sidebar.sync_ab_loop(&i.player);
                    self.sync_ab_chip();
                    self.sync_chapters_overlay();
                    self.refresh_recent();
                    self.sync_inhibit();
                    state_dirty = true;
                }
                PlayerEvent::PlaybackRestart => {
                    i.buffering_box.set_visible(false);
                    // Po przełączeniu z ekranu startowego obraz dostaje rozmiar dopiero za chwilę.
                    let this = self.clone();
                    glib::timeout_add_local_once(Duration::from_millis(300), move || {
                        this.fit_window_to_video();
                    });
                    let badge = i.player.media_badge();
                    i.badge_label.set_text(&badge);
                    i.badge_label.set_visible(!badge.is_empty());
                }
                PlayerEvent::TrackCount(_) | PlayerEvent::ListsChanged => {
                    let q = i.player.queue();
                    let cur_idx = q.iter().position(|(_, c)| *c);
                    i.prev_btn.set_sensitive(cur_idx.is_some_and(|idx| idx > 0));
                    i.next_btn
                        .set_sensitive(cur_idx.is_some_and(|idx| idx + 1 < q.len()));
                    i.sidebar.refresh_lists(&i.player);
                    self.sync_chapters_overlay();
                    state_dirty = true;
                }
                PlayerEvent::AbLoop => {
                    i.sidebar.sync_ab_loop(&i.player);
                    self.sync_ab_chip();
                }
                PlayerEvent::LoopShuffle => {
                    i.sidebar.sync_loop_shuffle(&i.player);
                }
                PlayerEvent::EndFile(err) => {
                    if err {
                        self.show_osd("Failed to open media");
                    }
                    self.record_current_recent();
                    self.uninhibit();
                    state_dirty = true;
                }
                PlayerEvent::Log(prefix, text) => {
                    if std::env::var_os("LVIDEOS_LOG").is_some() {
                        eprintln!("[mpv/{prefix}] {text}");
                    }
                }
            }
        }

        while let Ok(cmd) = mpris_rx.try_recv() {
            match cmd {
                mpris::Cmd::PlayPause => i.player.toggle_pause(),
                mpris::Cmd::Play => i.player.set("pause", "no"),
                mpris::Cmd::Pause => i.player.set("pause", "yes"),
                mpris::Cmd::Stop => {
                    self.record_current_recent();
                    i.player.save_position();
                    i.player.run("stop");
                    i.has_media.set(false);
                    i.playing.set(false);
                    i.current_path.borrow_mut().clear();
                    self.uninhibit();
                    i.root_stack.set_visible_child_name("welcome");
                    self.refresh_recent();
                    state_dirty = true;
                }
                mpris::Cmd::Next => i.player.playlist_step(true),
                mpris::Cmd::Previous => i.player.playlist_step(false),
                mpris::Cmd::Seek(d) => i.player.seek_rel(d),
                mpris::Cmd::SetPosition(t) => i.player.seek_abs(t),
                mpris::Cmd::Volume(v) => {
                    self.apply_volume(v);
                    state_dirty = true;
                }
                mpris::Cmd::Open(u) => {
                    i.player.open(&u);
                    i.root_stack.set_visible_child_name("player");
                }
                mpris::Cmd::Raise => i.window.present(),
                mpris::Cmd::Quit => i.window.close(),
            }
        }

        if state_dirty {
            i.mpris.update(mpris::State {
                playing: i.playing.get(),
                has_media: i.has_media.get(),
                title: i.title_widget.title().to_string(),
                url: i.current_path.borrow().clone(),
                length: i.duration.get(),
                position: i.pos.get(),
                volume: i.vol_adj.value(),
                rate: i.current_speed.get(),
                can_next: i.next_btn.is_sensitive(),
                can_prev: i.prev_btn.is_sensitive(),
            });
        }
    }
}

fn recent_card(item: &store::RecentItem, cache: &std::path::Path) -> gtk4::Button {
    let picture = gtk4::Picture::builder()
        .content_fit(gtk4::ContentFit::Cover)
        .can_shrink(true)
        .height_request(132)
        .build();
    let progress = gtk4::ProgressBar::builder()
        .fraction((item.position / item.duration.max(1.0)).clamp(0.0, 1.0))
        .valign(gtk4::Align::End)
        .css_classes(["lvideos-card-progress"])
        .build();
    let art = gtk4::Overlay::builder()
        .child(&picture)
        .css_classes(["lvideos-card-art"])
        .overflow(gtk4::Overflow::Hidden)
        .build();
    art.add_overlay(&progress);

    let title = gtk4::Label::builder()
        .label(&item.title)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .max_width_chars(18)
        .css_classes(["lvideos-card-title"])
        .build();
    let left = (item.duration - item.position).max(0.0);
    let time = gtk4::Label::builder()
        .label(if item.duration > 1.0 {
            format!("{} left", store::format_time(left))
        } else {
            store::format_time(item.position)
        })
        .xalign(0.0)
        .css_classes(["caption", "dim-label", "numeric"])
        .build();
    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    col.append(&art);
    col.append(&title);
    col.append(&time);

    if !item.path.contains("://") {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&item.path, item.position as u64 / 30).hash(&mut h);
        let out = cache.join(format!("recent-{:x}.jpg", h.finish()));
        let (path, dir, seek) = (item.path.clone(), cache.to_path_buf(), item.position);
        let picture = picture.clone();
        glib::MainContext::default().spawn_local(async move {
            let file = out.clone();
            let ok = gio::spawn_blocking(move || {
                file.is_file()
                    || (std::fs::create_dir_all(&dir).is_ok()
                        && std::process::Command::new("ffmpeg")
                            .args(["-loglevel", "error", "-ss", &format!("{seek:.2}"), "-i", &path])
                            .args(["-frames:v", "1", "-vf", "scale=480:-1", "-y"])
                            .arg(&file)
                            .status()
                            .is_ok_and(|s| s.success()))
            })
            .await
            .unwrap_or(false);
            if ok {
                picture.set_filename(Some(&out));
            }
        });
    }

    gtk4::Button::builder()
        .child(&col)
        .tooltip_text(&item.path)
        .css_classes(["flat", "calcite-card"])
        .build()
}

/// Rozmiar o proporcjach filmu i zbliżonej powierzchni co obecne okno, mieszczący się w `max`.
fn fit_size(video: (f64, f64), window: (f64, f64), max: (f64, f64)) -> (i32, i32) {
    let aspect = (video.0 / video.1.max(1.0)).clamp(0.4, 4.0);
    let mut w = (window.0 * window.1 * aspect).sqrt().max(720.0);
    w = w.min(max.0).min(max.1 * aspect);
    (w.round() as i32, (w / aspect).round() as i32)
}

fn rounded(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
    cr.close_path();
}

fn icon_text_button(icon: &str, text: &str) -> gtk4::Button {
    let button = gtk4::Button::new();
    let content = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    content.append(&gtk4::Image::from_icon_name(icon));
    content.append(&gtk4::Label::new(Some(text)));
    button.set_child(Some(&content));
    button
}

fn speed_text(speed: f64) -> String {
    format!("{speed:.2}×")
}

fn sync_speed_checks(checks: &[(f64, gtk4::Image)], current: f64) {
    for (speed, check) in checks {
        check.set_visible((*speed - current).abs() < 0.001);
    }
}

fn volume_icon(volume: f64, muted: bool) -> &'static str {
    if muted || volume <= 0.5 {
        "audio-volume-muted-symbolic"
    } else if volume < 35.0 {
        "audio-volume-low-symbolic"
    } else if volume < 75.0 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    }
}

fn update_volume_display(inner: &Inner, volume: f64) {
    inner
        .vol_label
        .set_text(&format!("{}%", volume.round() as i32));
    inner
        .vol_btn
        .set_icon_name(volume_icon(volume, inner.mute_btn.is_active()));
}

fn pick_files_dialog(
    win: &adw::ApplicationWindow,
    player: &Rc<Player>,
    stack_weak: glib::WeakRef<gtk4::Stack>,
) {
    let filter = gtk4::FileFilter::new();
    filter.set_name(Some("Video & Media"));
    for ext in store::VIDEO_EXTS.iter().chain(store::AUDIO_EXTS.iter()) {
        filter.add_suffix(ext);
    }
    let filters = gio::ListStore::new::<gtk4::FileFilter>();
    filters.append(&filter);

    let dialog = gtk4::FileDialog::builder()
        .title("Open Video")
        .filters(&filters)
        .build();
    let p = player.clone();
    dialog.open_multiple(Some(win), gio::Cancellable::NONE, move |res| {
        if let Ok(files) = res {
            let mut paths = Vec::new();
            for i in 0..files.n_items() {
                if let Some(obj) = files.item(i) {
                    if let Ok(f) = obj.downcast::<gio::File>() {
                        if let Some(path) = f.path() {
                            paths.push(path.to_string_lossy().into_owned());
                        }
                    }
                }
            }
            if let Some(first) = paths.first() {
                if let Some(st) = stack_weak.upgrade() {
                    st.set_visible_child_name("player");
                }
                p.open(first);
                for extra in paths.iter().skip(1) {
                    p.enqueue(extra);
                }
            }
        }
    });
}

fn pick_folder_dialog(
    win: &adw::ApplicationWindow,
    player: &Rc<Player>,
    stack_weak: glib::WeakRef<gtk4::Stack>,
) {
    let dialog = gtk4::FileDialog::builder().title("Open Folder").build();
    let p = player.clone();
    dialog.select_folder(Some(win), gio::Cancellable::NONE, move |res| {
        if let Ok(folder) = res {
            if let Some(dir) = folder.path() {
                let mut files: Vec<String> = walkdir::WalkDir::new(dir)
                    .max_depth(3)
                    .into_iter()
                    .flatten()
                    .map(|e| e.into_path())
                    .filter(|sp| sp.is_file() && store::is_video_file(sp))
                    .map(|sp| sp.to_string_lossy().into_owned())
                    .collect();
                files.sort();
                if let Some(first) = files.first() {
                    if let Some(st) = stack_weak.upgrade() {
                        st.set_visible_child_name("player");
                    }
                    p.open(first);
                    for extra in files.iter().skip(1) {
                        p.enqueue(extra);
                    }
                }
            }
        }
    });
}

fn pick_sub_dialog(win: &adw::ApplicationWindow, player: &Rc<Player>) {
    let filter = gtk4::FileFilter::new();
    filter.set_name(Some("Subtitles"));
    for ext in ["srt", "ass", "ssa", "vtt", "sub", "idx"] {
        filter.add_suffix(ext);
    }
    let filters = gio::ListStore::new::<gtk4::FileFilter>();
    filters.append(&filter);

    let dialog = gtk4::FileDialog::builder()
        .title("Load Subtitle File")
        .filters(&filters)
        .build();
    let p = player.clone();
    dialog.open(Some(win), gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res {
            if let Some(path) = file.path() {
                p.cmd("sub-add", &[&path.to_string_lossy(), "select"]);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::fit_size;

    #[test]
    fn window_takes_video_aspect() {
        let (w, h) = fit_size((1280.0, 720.0), (1140.0, 680.0), (1632.0, 918.0));
        assert!((w as f64 / h as f64 - 16.0 / 9.0).abs() < 0.01);
        let (w, h) = fit_size((1080.0, 1920.0), (1140.0, 680.0), (1632.0, 918.0));
        assert!(h <= 918 && (w as f64 / h as f64 - 0.5625).abs() < 0.01);
    }
}
