//! Main Libadwaita player window: non-blocking GtkGLArea (vivi libmpv2 backend),
//! native welcome view, auto-hiding HUD controls, sidebar, shortcuts, drag & drop, MPRIS.

use crate::backend::{
    abloop, fx,
    mpris::{self, Mpris},
    player::{Player, PlayerEvent},
    render::{self, GtkMpvRender},
    store, suboffset,
};
use crate::sidebar::SidebarUi;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{gdk, gio};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const HIDE_DELAY_MS: u64 = 2_500;
const SEEK_THROTTLE_MS: u128 = 80;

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
    pos_label: gtk4::Label,
    dur_label: gtk4::Label,
    play_btn: gtk4::Button,
    prev_btn: gtk4::Button,
    next_btn: gtk4::Button,
    vol_btn: gtk4::MenuButton,
    vol_adj: gtk4::Adjustment,
    mute_btn: gtk4::CheckButton,
    speed_label: gtk4::Label,
    fs_btn: gtk4::Button,
    recent_group: adw::PreferencesGroup,
    sidebar: Rc<SidebarUi>,

    player: Rc<Player>,
    fx_state: Rc<RefCell<fx::FxState>>,
    mpris: Rc<Mpris>,

    // Mutable UI state
    duration: Cell<f64>,
    pos: Cell<f64>,
    playing: Cell<bool>,
    has_media: Cell<bool>,
    remaining_mode: Cell<bool>,
    seeking: Cell<bool>,
    vol_guard: Cell<bool>,
    fullscreen: Cell<bool>,
    last_seek: Cell<Instant>,
    hide_source: RefCell<Option<glib::SourceId>>,
    osd_source: RefCell<Option<glib::SourceId>>,
    recent_rows: RefCell<Vec<adw::ActionRow>>,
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
        fx_state.borrow().apply_all(&player);

        // --- Welcome Page (adw::StatusPage + Recent Videos) ---
        let welcome_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .build();
        let welcome_box = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
        welcome_box.set_margin_bottom(36);
        welcome_box.set_valign(gtk4::Align::Center);

        let status = adw::StatusPage::builder()
            .icon_name("dev.crystalde.LVideos")
            .title("LVideos")
            .description("Drop a video file here or choose a source")
            .build();

        let action_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        action_box.set_halign(gtk4::Align::Center);
        let open_file_btn = gtk4::Button::builder()
            .label("Open File…")
            .css_classes(["suggested-action", "pill"])
            .build();
        let open_folder_btn = gtk4::Button::builder()
            .label("Open Folder…")
            .css_classes(["pill"])
            .build();
        let open_url_btn = gtk4::Button::builder()
            .label("Open URL…")
            .css_classes(["pill"])
            .build();
        action_box.append(&open_file_btn);
        action_box.append(&open_folder_btn);
        action_box.append(&open_url_btn);
        status.set_child(Some(&action_box));
        welcome_box.append(&status);

        let recent_group = adw::PreferencesGroup::builder()
            .title("Continue Watching")
            .build();
        let recent_clamp = adw::Clamp::builder()
            .maximum_size(580)
            .margin_start(18)
            .margin_end(18)
            .child(&recent_group)
            .build();
        welcome_box.append(&recent_clamp);
        welcome_scroll.set_child(Some(&welcome_box));

        let welcome_header = adw::HeaderBar::builder()
            .css_classes(["flat"])
            .build();
        let welcome_menu_btn = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .css_classes(["flat", "circular"])
            .build();
        let menu = gio::Menu::new();
        menu.append(Some("Open File…"), Some("win.open"));
        menu.append(Some("Open Folder…"), Some("win.open-folder"));
        menu.append(Some("Open URL…"), Some("win.open-url"));
        menu.append(Some("About LVideos"), Some("win.about"));
        welcome_menu_btn.set_menu_model(Some(&menu));
        welcome_header.pack_end(&welcome_menu_btn);

        let welcome_toolbar = adw::ToolbarView::new();
        welcome_toolbar.add_top_bar(&welcome_header);
        welcome_toolbar.set_content(Some(&welcome_scroll));

        // --- Cinema Video Page ---
        let glarea = gtk4::GLArea::new();
        glarea.set_hexpand(true);
        glarea.set_vexpand(true);
        glarea.set_css_classes(&["lvideos-video-bg"]);

        // Top HUD bar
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
            .css_classes(["flat", "circular"])
            .build();
        top_menu_btn.set_menu_model(Some(&menu));

        let top_header = adw::HeaderBar::new();
        top_header.set_title_widget(Some(&title_widget));
        top_header.pack_start(&top_open_btn);
        top_header.pack_end(&top_menu_btn);
        top_header.pack_end(&sidebar_toggle_btn);
        top_header.pack_end(&badge_label);

        let top_scrim = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        top_scrim.set_css_classes(&["lvideos-topbar"]);
        top_scrim.append(&top_header);

        let top_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::Crossfade)
            .transition_duration(180)
            .reveal_child(true)
            .valign(gtk4::Align::Start)
            .child(&top_scrim)
            .build();

        // Center OSD feedback + buffering
        let osd_label = gtk4::Label::new(None);
        osd_label.set_css_classes(&["lvideos-osd"]);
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
        buffering_box.set_css_classes(&["lvideos-osd"]);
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

        let pos_label = gtk4::Label::new(Some("0:00"));
        pos_label.set_css_classes(&["lvideos-time"]);
        let dur_label = gtk4::Label::new(Some("0:00"));
        dur_label.set_css_classes(&["lvideos-time"]);
        let dur_btn = gtk4::Button::builder()
            .child(&dur_label)
            .css_classes(["flat"])
            .tooltip_text("Click to toggle remaining time")
            .build();

        let seek_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        seek_row.append(&pos_label);
        seek_row.append(&seek);
        seek_row.append(&dur_btn);

        let ab_chip = gtk4::Label::new(None);
        ab_chip.set_css_classes(&["lvideos-ab-chip"]);
        ab_chip.set_visible(false);
        ab_chip.set_valign(gtk4::Align::Center);

        let prev_btn = gtk4::Button::builder()
            .icon_name("media-skip-backward-symbolic")
            .css_classes(["flat", "circular"])
            .sensitive(false)
            .build();
        let back10_btn = gtk4::Button::builder()
            .icon_name("media-seek-backward-symbolic")
            .tooltip_text("−10 s")
            .css_classes(["flat", "circular"])
            .build();
        let play_btn = gtk4::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .css_classes(["suggested-action", "circular"])
            .build();
        let fwd10_btn = gtk4::Button::builder()
            .icon_name("media-seek-forward-symbolic")
            .tooltip_text("+10 s")
            .css_classes(["flat", "circular"])
            .build();
        let next_btn = gtk4::Button::builder()
            .icon_name("media-skip-forward-symbolic")
            .css_classes(["flat", "circular"])
            .sensitive(false)
            .build();

        let vol_adj = gtk4::Adjustment::new(100.0, 0.0, 150.0, 2.0, 10.0, 0.0);
        let vol_scale = gtk4::Scale::new(gtk4::Orientation::Vertical, Some(&vol_adj));
        vol_scale.set_inverted(true);
        vol_scale.set_height_request(130);
        vol_scale.set_draw_value(false);
        let mute_btn = gtk4::CheckButton::with_label("Mute");
        let vol_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        vol_pop_box.set_margin_top(6);
        vol_pop_box.set_margin_bottom(6);
        vol_pop_box.set_margin_start(6);
        vol_pop_box.set_margin_end(6);
        vol_pop_box.append(&vol_scale);
        vol_pop_box.append(&mute_btn);
        let vol_pop = gtk4::Popover::builder().child(&vol_pop_box).build();
        let vol_btn = gtk4::MenuButton::builder()
            .icon_name("audio-volume-high-symbolic")
            .popover(&vol_pop)
            .css_classes(["flat", "circular"])
            .build();

        let speed_label = gtk4::Label::new(Some("1.0×"));
        speed_label.set_css_classes(&["lvideos-time"]);
        let speed_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .build();
        for s in [0.25f64, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0] {
            let row = gtk4::ListBoxRow::new();
            let lbl = gtk4::Label::new(Some(&format!("{s:.2}×")));
            lbl.set_margin_top(6);
            lbl.set_margin_bottom(6);
            lbl.set_margin_start(18);
            lbl.set_margin_end(18);
            row.set_child(Some(&lbl));
            speed_list.append(&row);
        }
        let speed_pop = gtk4::Popover::builder().child(&speed_list).build();
        let speed_btn = gtk4::MenuButton::builder()
            .child(&speed_label)
            .popover(&speed_pop)
            .css_classes(["flat"])
            .tooltip_text("Playback speed")
            .build();

        let tracks_quick_btn = gtk4::Button::builder()
            .icon_name("media-view-subtitles-symbolic")
            .tooltip_text("Tracks & Subtitles (T)")
            .css_classes(["flat", "circular"])
            .build();
        let fx_quick_btn = gtk4::Button::builder()
            .icon_name("applications-multimedia-symbolic")
            .tooltip_text("Video & Audio FX (X)")
            .css_classes(["flat", "circular"])
            .build();
        let fs_btn = gtk4::Button::builder()
            .icon_name("view-fullscreen-symbolic")
            .tooltip_text("Fullscreen (F)")
            .css_classes(["flat", "circular"])
            .build();

        let left_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        left_row.set_hexpand(true);
        left_row.append(&ab_chip);

        let center_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        center_row.append(&prev_btn);
        center_row.append(&back10_btn);
        center_row.append(&play_btn);
        center_row.append(&fwd10_btn);
        center_row.append(&next_btn);

        let right_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        right_row.set_hexpand(true);
        right_row.set_halign(gtk4::Align::End);
        right_row.append(&vol_btn);
        right_row.append(&speed_btn);
        right_row.append(&tracks_quick_btn);
        right_row.append(&fx_quick_btn);
        right_row.append(&fs_btn);

        let mid_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        mid_row.append(&left_row);
        mid_row.append(&center_row);
        mid_row.append(&right_row);

        let controls_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        controls_box.set_css_classes(&["lvideos-controls"]);
        controls_box.append(&seek_row);
        controls_box.append(&mid_row);

        let bottom_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::Crossfade)
            .transition_duration(180)
            .reveal_child(true)
            .valign(gtk4::Align::End)
            .child(&controls_box)
            .build();

        let video_overlay = gtk4::Overlay::new();
        video_overlay.set_child(Some(&glarea));
        video_overlay.add_overlay(&top_revealer);
        video_overlay.add_overlay(&osd_revealer);
        video_overlay.add_overlay(&buffering_box);
        video_overlay.add_overlay(&bottom_revealer);

        let split = adw::OverlaySplitView::builder()
            .sidebar_position(gtk4::PackType::End)
            .collapsed(true)
            .show_sidebar(false)
            .max_sidebar_width(380.0)
            .min_sidebar_width(330.0)
            .content(&video_overlay)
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
        let osd_src: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let osd_fn: Rc<dyn Fn(&str)> = {
            let osd_src = osd_src.clone();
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
        let on_open_files: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(w) = w_open_cb.upgrade() {
                pick_files_dialog(&w, &p_open_cb);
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
            pos_label,
            dur_label,
            play_btn,
            prev_btn,
            next_btn,
            vol_btn,
            vol_adj,
            mute_btn,
            speed_label,
            fs_btn,
            recent_group,
            sidebar,
            player,
            fx_state,
            mpris,
            duration: Cell::new(0.0),
            pos: Cell::new(0.0),
            playing: Cell::new(false),
            has_media: Cell::new(false),
            remaining_mode: Cell::new(false),
            seeking: Cell::new(false),
            vol_guard: Cell::new(false),
            fullscreen: Cell::new(false),
            last_seek: Cell::new(Instant::now() - Duration::from_secs(1)),
            hide_source: RefCell::new(None),
            osd_source: RefCell::new(None),
            recent_rows: RefCell::new(Vec::new()),
        });

        let this = Self(inner);
        this.wire_glarea();
        this.wire_controls(&open_file_btn, &open_folder_btn, &open_url_btn, &top_open_btn, &sidebar_toggle_btn, &dur_btn, &back10_btn, &fwd10_btn, &vol_scale, &speed_list, &tracks_quick_btn, &fx_quick_btn);
        this.wire_actions();
        this.wire_gestures_and_keys();
        this.wire_drop();
        this.refresh_recent();
        this.start_event_pump(rx, mpris_rx);
        this
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.0.window
    }

    pub fn open_paths(&self, paths: &[PathBuf]) {
        let mut strs: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if strs.is_empty() {
            return;
        }
        let first = strs.remove(0);
        self.0.player.open(&first);
        for extra in strs {
            self.0.player.enqueue(&extra);
        }
        self.0.root_stack.set_visible_child_name("player");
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
        speed_list: &gtk4::ListBox,
        tracks_quick_btn: &gtk4::Button,
        fx_quick_btn: &gtk4::Button,
    ) {
        for btn in [open_file_btn, top_open_btn] {
            let this = self.clone();
            btn.connect_clicked(move |_| {
                pick_files_dialog(&this.0.window, &this.0.player);
            });
        }
        {
            let this = self.clone();
            open_folder_btn.connect_clicked(move |_| {
                pick_folder_dialog(&this.0.window, &this.0.player);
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

        // Seek bar scrubbing
        {
            let this = self.clone();
            let drag_gesture = gtk4::GestureClick::new();
            let t1 = this.clone();
            drag_gesture.connect_pressed(move |_, _, _, _| {
                t1.0.seeking.set(true);
            });
            let t2 = this.clone();
            drag_gesture.connect_released(move |_, _, _, _| {
                t2.0.seeking.set(false);
                t2.0.player.seek_abs(t2.0.seek_adj.value());
            });
            self.0.seek.add_controller(drag_gesture);

            self.0.seek.connect_change_value(move |_, _, val| {
                let dur = this.0.duration.get();
                let target = val.clamp(0.0, dur.max(0.0));
                this.0.pos.set(target);
                this.update_time_labels();
                if this.0.last_seek.get().elapsed().as_millis() >= SEEK_THROTTLE_MS {
                    this.0.last_seek.set(Instant::now());
                    this.0.player.seek_abs(target);
                }
                this.reset_hud_timer();
                glib::Propagation::Proceed
            });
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
                this.show_osd(&format!("Volume {}%", v.round() as i32));
            });
        }
        {
            let this = self.clone();
            self.0.mute_btn.connect_toggled(move |b| {
                if this.0.vol_guard.get() {
                    return;
                }
                this.0.player.set("mute", if b.is_active() { "yes" } else { "no" });
            });
        }

        // Speed popover
        {
            let this = self.clone();
            let speeds = [0.25f64, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
            speed_list.connect_row_activated(move |_, row| {
                let idx = row.index() as usize;
                if let Some(&s) = speeds.get(idx) {
                    this.0.player.set_speed(s);
                    this.show_osd(&format!("Speed {s:.2}×"));
                }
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
            pick_files_dialog(&t1.0.window, &t1.0.player);
        });

        let act_folder = gio::SimpleAction::new("open-folder", None);
        let t2 = self.clone();
        act_folder.connect_activate(move |_, _| {
            pick_folder_dialog(&t2.0.window, &t2.0.player);
        });

        let act_url = gio::SimpleAction::new("open-url", None);
        let t3 = self.clone();
        act_url.connect_activate(move |_, _| {
            t3.show_open_url_dialog();
        });

        let act_about = gio::SimpleAction::new("about", None);
        let t4 = self.clone();
        act_about.connect_activate(move |_, _| {
            let about = adw::AboutDialog::builder()
                .application_name("LVideos")
                .application_icon("dev.crystalde.LVideos")
                .version(env!("CARGO_PKG_VERSION"))
                .comments("Native Libadwaita video player for CrystalDE powered by Loafer19/vivi libmpv2 backend")
                .license_type(gtk4::License::Gpl30)
                .build();
            about.present(Some(&t4.0.window));
        });

        self.0.window.add_action(&act_open);
        self.0.window.add_action(&act_folder);
        self.0.window.add_action(&act_url);
        self.0.window.add_action(&act_about);
    }

    fn wire_gestures_and_keys(&self) {
        // Mouse motion on GLArea reveals HUD
        let motion = gtk4::EventControllerMotion::new();
        let t_mot = self.clone();
        motion.connect_motion(move |_, _, _| {
            t_mot.reset_hud_timer();
        });
        self.0.glarea.add_controller(motion);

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

        // Scroll wheel = volume
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        let t_scr = self.clone();
        scroll.connect_scroll(move |_, _, dy| {
            let cur = t_scr.0.vol_adj.value();
            let next = (cur - dy * 5.0).clamp(0.0, 150.0);
            t_scr.0.player.set_volume(next);
            t_scr.show_osd(&format!("Volume {}%", next.round() as i32));
            glib::Propagation::Stop
        });
        self.0.glarea.add_controller(scroll);

        // Keyboard shortcuts
        let key_ctrl = gtk4::EventControllerKey::new();
        let t_key = self.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            t_key.reset_hud_timer();
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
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
                    t_key.0.player.set_volume(v);
                    t_key.show_osd(&format!("Volume {}%", v.round() as i32));
                    glib::Propagation::Stop
                }
                gdk::Key::Down => {
                    let v = (t_key.0.vol_adj.value() - 5.0).max(0.0);
                    t_key.0.player.set_volume(v);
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
                    } else if t_key.0.fullscreen.get() {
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
                gdk::Key::o | gdk::Key::O if ctrl => {
                    pick_files_dialog(&t_key.0.window, &t_key.0.player);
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

    fn toggle_fullscreen(&self) {
        let next = !self.0.fullscreen.get();
        self.0.fullscreen.set(next);
        if next {
            self.0.window.fullscreen();
            self.0.fs_btn.set_icon_name("view-restore-symbolic");
        } else {
            self.0.window.unfullscreen();
            self.0.fs_btn.set_icon_name("view-fullscreen-symbolic");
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
            self.0.dur_label.set_text(&format!("−{}", store::format_time(rem)));
        } else {
            self.0.dur_label.set_text(&store::format_time(dur));
        }
    }

    fn sync_ab_chip(&self) {
        let (a, b) = abloop::current_points(&self.0.player);
        if a.is_some() || b.is_some() {
            self.0.ab_chip.set_text(&abloop::state_text(a, b));
            self.0.ab_chip.set_visible(true);
        } else {
            self.0.ab_chip.set_visible(false);
        }
    }

    fn refresh_recent(&self) {
        for row in self.0.recent_rows.borrow_mut().drain(..) {
            self.0.recent_group.remove(&row);
        }
        let items = store::load_recent();
        self.0.recent_group.set_visible(!items.is_empty());
        for item in items.into_iter().take(6) {
            let sub = if item.duration > 1.0 {
                format!(
                    "{} / {}",
                    store::format_time(item.position),
                    store::format_time(item.duration)
                )
            } else {
                store::format_time(item.position)
            };
            let row = adw::ActionRow::builder()
                .title(&item.title)
                .subtitle(&sub)
                .activatable(true)
                .build();
            row.add_prefix(&gtk4::Image::from_icon_name("media-playback-start-symbolic"));
            let this = self.clone();
            let path = item.path.clone();
            row.connect_activated(move |_| {
                this.0.player.open(&path);
                this.0.root_stack.set_visible_child_name("player");
            });
            self.0.recent_group.add(&row);
            self.0.recent_rows.borrow_mut().push(row);
        }
    }

    fn show_open_url_dialog(&self) {
        let dialog = adw::AlertDialog::builder()
            .heading("Open Network Stream")
            .body("Enter a video or stream URL (HTTP, HTTPS, RTSP)")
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

    fn start_event_pump(&self, rx: Receiver<PlayerEvent>, mpris_rx: Receiver<mpris::Cmd>) {
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_local(Duration::from_millis(20), move || {
            let Some(i) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let this = PlayerWin(i.clone());

            while let Ok(ev) = rx.try_recv() {
                match ev {
                    PlayerEvent::TimePos(v) => {
                        i.pos.set(v);
                        if !i.seeking.get() {
                            i.seek_adj.set_value(v);
                        }
                        this.update_time_labels();
                    }
                    PlayerEvent::Duration(v) => {
                        i.duration.set(v);
                        i.seek_adj.set_upper(v.max(1.0));
                        this.update_time_labels();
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
                        } else {
                            this.reset_hud_timer();
                        }
                    }
                    PlayerEvent::Volume(v) => {
                        i.vol_guard.set(true);
                        i.vol_adj.set_value(v);
                        i.vol_guard.set(false);
                        let icon = if v <= 0.1 {
                            "audio-volume-muted-symbolic"
                        } else if v < 35.0 {
                            "audio-volume-low-symbolic"
                        } else if v < 75.0 {
                            "audio-volume-medium-symbolic"
                        } else {
                            "audio-volume-high-symbolic"
                        };
                        i.vol_btn.set_icon_name(icon);
                    }
                    PlayerEvent::Mute(m) => {
                        i.vol_guard.set(true);
                        i.mute_btn.set_active(m);
                        i.vol_guard.set(false);
                        if m {
                            i.vol_btn.set_icon_name("audio-volume-muted-symbolic");
                        }
                    }
                    PlayerEvent::Speed(s) => {
                        i.speed_label.set_text(&format!("{s:.2}×"));
                    }
                    PlayerEvent::Buffering(b) => {
                        i.buffering_box.set_visible(b);
                    }
                    PlayerEvent::Title(t) => {
                        if !t.is_empty() {
                            i.title_widget.set_title(&t);
                            i.window.set_title(Some(&format!("{t} — LVideos")));
                        }
                    }
                    PlayerEvent::StartFile => {
                        i.has_media.set(true);
                        i.root_stack.set_visible_child_name("player");
                        i.buffering_box.set_visible(false);
                        this.reset_hud_timer();
                    }
                    PlayerEvent::FileLoaded => {
                        i.has_media.set(true);
                        i.root_stack.set_visible_child_name("player");
                        i.buffering_box.set_visible(false);
                        i.fx_state.borrow().apply_all(&i.player);
                        let path = i.player.get("path").unwrap_or_default();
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
                        store::record_recent(&path, &title, pos, dur);
                        i.sidebar.refresh_lists(&i.player);
                        i.sidebar.sync_ab_loop(&i.player);
                        this.sync_ab_chip();
                        this.refresh_recent();
                    }
                    PlayerEvent::PlaybackRestart => {
                        i.buffering_box.set_visible(false);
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
                    }
                    PlayerEvent::AbLoop => {
                        i.sidebar.sync_ab_loop(&i.player);
                        this.sync_ab_chip();
                    }
                    PlayerEvent::LoopShuffle => {
                        i.sidebar.sync_loop_shuffle(&i.player);
                    }
                    PlayerEvent::EndFile(err) => {
                        if err {
                            this.show_osd("Failed to open media");
                        }
                        if let (Some(path), Some(pos), Some(dur)) = (
                            i.player.get("path"),
                            i.player.get_f64("time-pos"),
                            i.player.get_f64("duration"),
                        ) {
                            store::record_recent(&path, &i.title_widget.title(), pos, dur);
                        }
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
                        i.player.save_position();
                        i.player.run("stop");
                        i.has_media.set(false);
                        i.playing.set(false);
                        i.root_stack.set_visible_child_name("welcome");
                        this.refresh_recent();
                    }
                    mpris::Cmd::Next => i.player.playlist_step(true),
                    mpris::Cmd::Previous => i.player.playlist_step(false),
                    mpris::Cmd::Seek(d) => i.player.seek_rel(d),
                    mpris::Cmd::SetPosition(t) => i.player.seek_abs(t),
                    mpris::Cmd::Volume(v) => i.player.set_volume(v),
                    mpris::Cmd::Open(u) => {
                        i.player.open(&u);
                        i.root_stack.set_visible_child_name("player");
                    }
                    mpris::Cmd::Raise => i.window.present(),
                    mpris::Cmd::Quit => i.window.close(),
                }
            }

            i.mpris.update(mpris::State {
                playing: i.playing.get(),
                has_media: i.has_media.get(),
                title: i.title_widget.title().to_string(),
                url: i.player.get("path").unwrap_or_default(),
                length: i.duration.get(),
                position: i.pos.get(),
                volume: i.vol_adj.value(),
                rate: i.player.get_f64("speed").unwrap_or(1.0),
                can_next: i.next_btn.is_sensitive(),
                can_prev: i.prev_btn.is_sensitive(),
            });

            glib::ControlFlow::Continue
        });
    }
}

fn pick_files_dialog(win: &adw::ApplicationWindow, player: &Rc<Player>) {
    let filter = gtk4::FileFilter::new();
    filter.set_name(Some("Video & Media"));
    for ext in store::VIDEO_EXTS {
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
                p.open(first);
                for extra in paths.iter().skip(1) {
                    p.enqueue(extra);
                }
            }
        }
    });
}

fn pick_folder_dialog(win: &adw::ApplicationWindow, player: &Rc<Player>) {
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
