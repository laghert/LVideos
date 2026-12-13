//! Native Libadwaita side panel: Queue, Tracks & Subs, Chapters & Bookmarks, Video & Audio FX.

use crate::backend::{abloop, bookmarks, fx, player::Player, store, suboffset};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub struct SidebarUi {
    pub root: adw::ToolbarView,
    pub stack: adw::ViewStack,
    // Queue
    queue_list: gtk4::ListBox,
    shuffle_btn: gtk4::ToggleButton,
    repeat_btn: gtk4::ToggleButton,
    // Tracks
    audio_list: gtk4::ListBox,
    sub_list: gtk4::ListBox,
    device_list: gtk4::ListBox,
    sub_delay_lbl: gtk4::Label,
    audio_delay_lbl: gtk4::Label,
    // Chapters & Bookmarks
    ab_status_lbl: gtk4::Label,
    bookmarks_list: gtk4::ListBox,
    chapters_list: gtk4::ListBox,
    // FX
    video_sliders: Vec<(&'static str, gtk4::Scale)>,
    deband_row: adw::SwitchRow,
    aspect_row: adw::ComboRow,
    eq_switch: adw::SwitchRow,
    eq_preset_row: adw::ComboRow,
    eq_preamp: gtk4::Scale,
    eq_bands: Vec<gtk4::Scale>,
    fx_guard: Rc<std::cell::Cell<bool>>,
}

impl SidebarUi {
    pub fn build(
        player: Rc<Player>,
        fx_state: Rc<RefCell<fx::FxState>>,
        on_osd: Rc<dyn Fn(&str)>,
        on_open_files: Rc<dyn Fn()>,
        on_open_sub: Rc<dyn Fn()>,
        on_close: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        let fx_guard = Rc::new(std::cell::Cell::new(false));
        let stack = adw::ViewStack::new();

        // --- TAB 1: QUEUE ---
        let queue_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        queue_box.set_margin_top(10);
        queue_box.set_margin_bottom(12);
        queue_box.set_margin_start(12);
        queue_box.set_margin_end(12);

        let q_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let add_btn = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .label("Files")
            .css_classes(["flat"])
            .build();
        let shuffle_btn = gtk4::ToggleButton::builder()
            .icon_name("media-playlist-shuffle-symbolic")
            .tooltip_text("Shuffle")
            .css_classes(["flat"])
            .build();
        let repeat_btn = gtk4::ToggleButton::builder()
            .icon_name("media-playlist-repeat-song-symbolic")
            .tooltip_text("Repeat current")
            .css_classes(["flat"])
            .build();
        let clear_btn = gtk4::Button::builder()
            .icon_name("edit-clear-all-symbolic")
            .tooltip_text("Clear queue")
            .css_classes(["flat"])
            .build();
        q_bar.append(&add_btn);
        q_bar.append(&shuffle_btn);
        q_bar.append(&repeat_btn);
        let q_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        q_spacer.set_hexpand(true);
        q_bar.append(&q_spacer);
        q_bar.append(&clear_btn);
        queue_box.append(&q_bar);

        let queue_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let q_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&queue_list)
            .build();
        queue_box.append(&q_scroll);

        let p_add = on_open_files.clone();
        add_btn.connect_clicked(move |_| p_add());
        let p_clr = player.clone();
        clear_btn.connect_clicked(move |_| p_clr.clear_queue());
        let p_shuf = player.clone();
        shuffle_btn.connect_toggled(move |b| {
            let on = b.is_active();
            p_shuf.run(if on {
                "playlist-shuffle"
            } else {
                "playlist-unshuffle"
            });
            p_shuf.set(crate::backend::player::SHUFFLE_PROP, if on { "yes" } else { "no" });
        });
        let p_rep = player.clone();
        repeat_btn.connect_toggled(move |b| {
            p_rep.set("loop-file", if b.is_active() { "inf" } else { "no" });
        });

        stack
            .add_titled(&queue_box, Some("queue"), "Queue")
            .set_icon_name(Some("view-list-symbolic"));

        // --- TAB 2: TRACKS & SUBTITLES ---
        let tracks_page = adw::PreferencesPage::new();

        let audio_group = adw::PreferencesGroup::builder()
            .title("Audio Tracks")
            .build();
        let audio_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        audio_group.add(&audio_list);

        let audio_delay_lbl = gtk4::Label::new(Some("0.0 s"));
        audio_delay_lbl.set_css_classes(&["lvideos-time", "dim-label"]);
        let ad_row = adw::ActionRow::builder().title("Audio Delay").build();
        let ad_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        ad_box.set_valign(gtk4::Align::Center);
        let ad_minus = gtk4::Button::builder().label("−0.1").css_classes(["flat"]).build();
        let ad_zero = gtk4::Button::builder().label("0").css_classes(["flat"]).build();
        let ad_plus = gtk4::Button::builder().label("+0.1").css_classes(["flat"]).build();
        ad_box.append(&audio_delay_lbl);
        ad_box.append(&ad_minus);
        ad_box.append(&ad_zero);
        ad_box.append(&ad_plus);
        ad_row.add_suffix(&ad_box);
        audio_group.add(&ad_row);
        tracks_page.add(&audio_group);

        let sub_group = adw::PreferencesGroup::builder()
            .title("Subtitles")
            .build();
        let load_sub_btn = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .label("Load File")
            .css_classes(["flat"])
            .build();
        let sub_cb = on_open_sub.clone();
        load_sub_btn.connect_clicked(move |_| sub_cb());
        sub_group.set_header_suffix(Some(&load_sub_btn));

        let sub_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        sub_group.add(&sub_list);

        let sub_delay_lbl = gtk4::Label::new(Some("0.0 s"));
        sub_delay_lbl.set_css_classes(&["lvideos-time", "dim-label"]);
        let sd_row = adw::ActionRow::builder().title("Subtitle Delay").build();
        let sd_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        sd_box.set_valign(gtk4::Align::Center);
        let sd_minus = gtk4::Button::builder().label("−0.1").css_classes(["flat"]).build();
        let sd_zero = gtk4::Button::builder().label("0").css_classes(["flat"]).build();
        let sd_plus = gtk4::Button::builder().label("+0.1").css_classes(["flat"]).build();
        sd_box.append(&sub_delay_lbl);
        sd_box.append(&sd_minus);
        sd_box.append(&sd_zero);
        sd_box.append(&sd_plus);
        sd_row.add_suffix(&sd_box);
        sub_group.add(&sd_row);
        tracks_page.add(&sub_group);

        let dev_group = adw::PreferencesGroup::builder()
            .title("Audio Output")
            .build();
        let device_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        dev_group.add(&device_list);
        tracks_page.add(&dev_group);

        // Wire delay buttons
        for (btn, delta) in [(&ad_minus, -0.1f64), (&ad_plus, 0.1)] {
            let p = player.clone();
            let lbl = audio_delay_lbl.clone();
            let osd = on_osd.clone();
            btn.connect_clicked(move |_| {
                let cur = p.get_f64("audio-delay").unwrap_or(0.0);
                let next = ((cur + delta) * 20.0).round() / 20.0;
                p.set_f64("audio-delay", next);
                let txt = suboffset::offset_label(next);
                lbl.set_text(&txt);
                osd(&format!("Audio delay {txt}"));
            });
        }
        {
            let p = player.clone();
            let lbl = audio_delay_lbl.clone();
            ad_zero.connect_clicked(move |_| {
                p.set_f64("audio-delay", 0.0);
                lbl.set_text("0.0 s");
            });
        }
        for (btn, delta) in [(&sd_minus, -0.1f64), (&sd_plus, 0.1)] {
            let p = player.clone();
            let lbl = sub_delay_lbl.clone();
            let osd = on_osd.clone();
            btn.connect_clicked(move |_| {
                let cur = p.get_f64("sub-delay").unwrap_or(0.0);
                let next = suboffset::set_offset(&p, cur + delta);
                let txt = suboffset::offset_label(next);
                lbl.set_text(&txt);
                osd(&format!("Sub delay {txt}"));
            });
        }
        {
            let p = player.clone();
            let lbl = sub_delay_lbl.clone();
            sd_zero.connect_clicked(move |_| {
                let next = suboffset::set_offset(&p, 0.0);
                lbl.set_text(&suboffset::offset_label(next));
            });
        }

        let tracks_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&tracks_page)
            .build();
        stack
            .add_titled(&tracks_scroll, Some("tracks"), "Tracks")
            .set_icon_name(Some("media-view-subtitles-symbolic"));

        // --- TAB 3: CHAPTERS, A-B LOOP & BOOKMARKS ---
        let ch_page = adw::PreferencesPage::new();

        let ab_group = adw::PreferencesGroup::builder()
            .title("A-B Loop & Frame Step")
            .build();
        let ab_row = adw::ActionRow::builder().title("Loop Points").build();
        let ab_status_lbl = gtk4::Label::new(Some("Off"));
        ab_status_lbl.set_css_classes(&["dim-label"]);
        ab_row.add_suffix(&ab_status_lbl);

        let ab_btn_row = adw::ActionRow::new();
        let ab_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        ab_box.set_margin_top(6);
        ab_box.set_margin_bottom(6);
        let btn_a = gtk4::Button::builder().label("Set A").build();
        let btn_b = gtk4::Button::builder().label("Set B").build();
        let btn_clr = gtk4::Button::builder().label("Clear").build();
        let btn_fprev = gtk4::Button::builder()
            .icon_name("media-skip-backward-symbolic")
            .tooltip_text("Previous frame")
            .build();
        let btn_fnext = gtk4::Button::builder()
            .icon_name("media-skip-forward-symbolic")
            .tooltip_text("Next frame")
            .build();
        ab_box.append(&btn_a);
        ab_box.append(&btn_b);
        ab_box.append(&btn_clr);
        ab_box.append(&btn_fprev);
        ab_box.append(&btn_fnext);
        ab_btn_row.set_child(Some(&ab_box));
        ab_group.add(&ab_row);
        ab_group.add(&ab_btn_row);
        ch_page.add(&ab_group);

        let bm_group = adw::PreferencesGroup::builder()
            .title("Bookmarks")
            .build();
        let add_bm_btn = gtk4::Button::builder()
            .icon_name("bookmark-new-symbolic")
            .label("Add")
            .css_classes(["flat"])
            .build();
        bm_group.set_header_suffix(Some(&add_bm_btn));
        let bookmarks_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        bm_group.add(&bookmarks_list);
        ch_page.add(&bm_group);

        let ch_group = adw::PreferencesGroup::builder()
            .title("Chapters")
            .build();
        let chapters_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        ch_group.add(&chapters_list);
        ch_page.add(&ch_group);

        {
            let p = player.clone();
            let lbl = ab_status_lbl.clone();
            let osd = on_osd.clone();
            btn_a.connect_clicked(move |_| {
                let msg = abloop::set_point(&p, abloop::Point::A);
                lbl.set_text(&msg);
                osd(&msg);
            });
        }
        {
            let p = player.clone();
            let lbl = ab_status_lbl.clone();
            let osd = on_osd.clone();
            btn_b.connect_clicked(move |_| {
                let msg = abloop::set_point(&p, abloop::Point::B);
                lbl.set_text(&msg);
                osd(&msg);
            });
        }
        {
            let p = player.clone();
            let lbl = ab_status_lbl.clone();
            let osd = on_osd.clone();
            btn_clr.connect_clicked(move |_| {
                abloop::clear(&p);
                lbl.set_text("Off");
                osd("A-B Loop cleared");
            });
        }
        {
            let p = player.clone();
            btn_fprev.connect_clicked(move |_| p.run("frame-back-step"));
        }
        {
            let p = player.clone();
            btn_fnext.connect_clicked(move |_| p.run("frame-step"));
        }

        let ch_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&ch_page)
            .build();
        stack
            .add_titled(&ch_scroll, Some("chapters"), "Chapters")
            .set_icon_name(Some("view-pin-symbolic"));

        // --- TAB 4: VIDEO & AUDIO FX ---
        let fx_page = adw::PreferencesPage::new();

        let vid_group = adw::PreferencesGroup::builder()
            .title("Video Picture")
            .build();
        let vid_reset = gtk4::Button::builder()
            .label("Reset")
            .css_classes(["flat"])
            .build();
        vid_group.set_header_suffix(Some(&vid_reset));

        let mut video_sliders = Vec::new();
        for (key, title, min, max, step) in [
            ("brightness", "Brightness", -100.0, 100.0, 1.0),
            ("contrast", "Contrast", -100.0, 100.0, 1.0),
            ("saturation", "Saturation", -100.0, 100.0, 1.0),
            ("gamma", "Gamma", -100.0, 100.0, 1.0),
            ("hue", "Hue", -100.0, 100.0, 1.0),
            ("sharpen", "Sharpen", 0.0, 2.0, 0.05),
        ] {
            let row = adw::ActionRow::builder().title(title).build();
            let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, min, max, step);
            scale.set_width_request(150);
            scale.set_valign(gtk4::Align::Center);
            scale.set_draw_value(true);
            scale.set_value_pos(gtk4::PositionType::Left);
            row.add_suffix(&scale);
            vid_group.add(&row);

            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            scale.connect_value_changed(move |s| {
                if g.get() {
                    return;
                }
                let v = s.value() as f32;
                let mut st = fxs.borrow_mut();
                match key {
                    "brightness" => st.brightness = v,
                    "contrast" => st.contrast = v,
                    "saturation" => st.saturation = v,
                    "gamma" => st.gamma = v,
                    "hue" => st.hue = v,
                    "sharpen" => st.sharpen = v,
                    _ => {}
                }
                st.apply_video(&p);
                st.save();
            });
            video_sliders.push((key, scale));
        }

        let deband_row = adw::SwitchRow::builder().title("Deband").build();
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            deband_row.connect_active_notify(move |r| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                st.deband = r.is_active();
                st.apply_video(&p);
                st.save();
            });
        }
        vid_group.add(&deband_row);

        let aspect_names: Vec<&str> = fx::ASPECT_RATIOS.iter().map(|(n, _)| *n).collect();
        let aspect_model = gtk4::StringList::new(&aspect_names);
        let aspect_row = adw::ComboRow::builder()
            .title("Aspect Ratio")
            .model(&aspect_model)
            .build();
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            aspect_row.connect_selected_notify(move |r| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                st.aspect_index = r.selected() as usize;
                st.apply_video(&p);
                st.save();
            });
        }
        vid_group.add(&aspect_row);
        fx_page.add(&vid_group);

        // Audio Equalizer
        let eq_group = adw::PreferencesGroup::builder()
            .title("Audio Equalizer")
            .build();
        let eq_reset = gtk4::Button::builder()
            .label("Reset")
            .css_classes(["flat"])
            .build();
        eq_group.set_header_suffix(Some(&eq_reset));

        let eq_switch = adw::SwitchRow::builder().title("Enable Equalizer").build();
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            eq_switch.connect_active_notify(move |r| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                st.eq_enabled = r.is_active();
                st.apply_audio(&p);
                st.save();
            });
        }
        eq_group.add(&eq_switch);

        let preset_names: Vec<&str> = fx::PRESETS.iter().map(|(n, _)| *n).collect();
        let preset_model = gtk4::StringList::new(&preset_names);
        let eq_preset_row = adw::ComboRow::builder()
            .title("Preset")
            .model(&preset_model)
            .build();
        eq_group.add(&eq_preset_row);

        let preamp_row = adw::ActionRow::builder().title("Preamp (dB)").build();
        let eq_preamp = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, -12.0, 12.0, 0.5);
        eq_preamp.set_width_request(150);
        eq_preamp.set_valign(gtk4::Align::Center);
        preamp_row.add_suffix(&eq_preamp);
        eq_group.add(&preamp_row);

        let mut eq_bands = Vec::new();
        for (idx, freq) in fx::BANDS.iter().enumerate() {
            let title = if *freq >= 1000 {
                format!("{} kHz", *freq / 1000)
            } else {
                format!("{freq} Hz")
            };
            let row = adw::ActionRow::builder().title(&title).build();
            let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, -12.0, 12.0, 0.5);
            scale.set_width_request(150);
            scale.set_valign(gtk4::Align::Center);
            row.add_suffix(&scale);
            eq_group.add(&row);
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            scale.connect_value_changed(move |s| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                if let Some(b) = st.eq_bands.get_mut(idx) {
                    *b = s.value() as f32;
                    st.eq_enabled = true;
                    st.apply_audio(&p);
                    st.save();
                }
            });
            eq_bands.push(scale);
        }
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            eq_preamp.connect_value_changed(move |s| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                st.eq_preamp = s.value() as f32;
                st.eq_enabled = true;
                st.apply_audio(&p);
                st.save();
            });
        }
        fx_page.add(&eq_group);

        let fx_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&fx_page)
            .build();
        stack
            .add_titled(&fx_scroll, Some("fx"), "FX")
            .set_icon_name(Some("applications-multimedia-symbolic"));

        // Headerbar + ViewSwitcher in sidebar
        let switcher = adw::ViewSwitcher::builder()
            .stack(&stack)
            .policy(adw::ViewSwitcherPolicy::Narrow)
            .build();
        let close_btn = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat", "circular"])
            .build();
        let close_cb = on_close.clone();
        close_btn.connect_clicked(move |_| close_cb());

        let header = adw::HeaderBar::builder()
            .show_end_title_buttons(false)
            .show_start_title_buttons(false)
            .build();
        header.set_title_widget(Some(&switcher));
        header.pack_end(&close_btn);

        let root = adw::ToolbarView::new();
        root.set_css_classes(&["lvideos-sidebar"]);
        root.add_top_bar(&header);
        root.set_content(Some(&stack));

        let ui = Rc::new(Self {
            root,
            stack,
            queue_list,
            shuffle_btn,
            repeat_btn,
            audio_list,
            sub_list,
            device_list,
            sub_delay_lbl,
            audio_delay_lbl,
            ab_status_lbl,
            bookmarks_list,
            chapters_list,
            video_sliders,
            deband_row,
            aspect_row,
            eq_switch,
            eq_preset_row: eq_preset_row.clone(),
            eq_preamp,
            eq_bands,
            fx_guard,
        });

        // Bookmark add button
        {
            let p = player.clone();
            let u = ui.clone();
            let osd = on_osd.clone();
            add_bm_btn.connect_clicked(move |_| {
                if let (Some(path), Some(pos)) = (p.get("path"), p.get_f64("time-pos")) {
                    bookmarks::add(&path, pos, None);
                    u.refresh_bookmarks(&p);
                    osd(&format!("Bookmarked {}", store::format_time(pos)));
                }
            });
        }

        // FX Reset & Preset wiring
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let u = ui.clone();
            vid_reset.connect_clicked(move |_| {
                let mut st = fxs.borrow_mut();
                st.reset_video();
                st.apply_video(&p);
                st.save();
                u.sync_fx(&st);
            });
        }
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let u = ui.clone();
            eq_reset.connect_clicked(move |_| {
                let mut st = fxs.borrow_mut();
                st.reset_audio();
                st.apply_audio(&p);
                st.save();
                u.sync_fx(&st);
            });
        }
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let u = ui.clone();
            eq_preset_row.connect_selected_notify(move |r| {
                if u.fx_guard.get() {
                    return;
                }
                if let Some((name, _)) = fx::PRESETS.get(r.selected() as usize) {
                    let mut st = fxs.borrow_mut();
                    st.apply_preset(name);
                    st.apply_audio(&p);
                    st.save();
                    u.sync_fx(&st);
                }
            });
        }

        ui.sync_fx(&fx_state.borrow());
        ui
    }

    pub fn sync_fx(&self, st: &fx::FxState) {
        self.fx_guard.set(true);
        for (key, scale) in &self.video_sliders {
            let v = match *key {
                "brightness" => st.brightness,
                "contrast" => st.contrast,
                "saturation" => st.saturation,
                "gamma" => st.gamma,
                "hue" => st.hue,
                "sharpen" => st.sharpen,
                _ => 0.0,
            };
            scale.set_value(v as f64);
        }
        self.deband_row.set_active(st.deband);
        self.aspect_row.set_selected(st.aspect_index as u32);
        self.eq_switch.set_active(st.eq_enabled);
        if let Some(idx) = fx::PRESETS.iter().position(|(n, _)| *n == st.eq_preset) {
            self.eq_preset_row.set_selected(idx as u32);
        }
        self.eq_preamp.set_value(st.eq_preamp as f64);
        for (scale, val) in self.eq_bands.iter().zip(st.eq_bands.iter()) {
            scale.set_value(*val as f64);
        }
        self.fx_guard.set(false);
    }

    pub fn sync_ab_loop(&self, p: &Player) {
        let (a, b) = abloop::current_points(p);
        self.ab_status_lbl.set_text(&abloop::state_text(a, b));
    }

    pub fn sync_sub_delay(&self, delay: f64) {
        self.sub_delay_lbl.set_text(&suboffset::offset_label(delay));
    }

    pub fn refresh_lists(&self, p: &Player) {
        // Queue
        clear_listbox(&self.queue_list);
        for (i, (file, cur)) in p.queue().into_iter().enumerate() {
            let row = adw::ActionRow::builder()
                .title(&store::display_name(&file))
                .activatable(true)
                .build();
            if cur {
                let icon = gtk4::Image::from_icon_name("media-playback-start-symbolic");
                icon.set_css_classes(&["accent"]);
                row.add_prefix(&icon);
            }
            let rm = gtk4::Button::builder()
                .icon_name("user-trash-symbolic")
                .css_classes(["flat", "circular"])
                .valign(gtk4::Align::Center)
                .build();
            let pr = p.clone_arc();
            let idx = i as i32;
            rm.connect_clicked(move |_| pr.remove_index(idx));
            row.add_suffix(&rm);
            let pp = p.clone_arc();
            row.connect_activated(move |_| pp.play_index(idx));
            self.queue_list.append(&row);
        }

        // Audio tracks
        clear_listbox(&self.audio_list);
        for (id, label, sel) in p.tracks("audio") {
            let row = adw::ActionRow::builder()
                .title(&label)
                .activatable(true)
                .build();
            if sel {
                row.add_suffix(&gtk4::Image::from_icon_name("object-select-symbolic"));
            }
            let pa = p.clone_arc();
            row.connect_activated(move |_| pa.set_i64("aid", id));
            self.audio_list.append(&row);
        }

        // Subtitles
        clear_listbox(&self.sub_list);
        let subs = p.tracks("sub");
        let any_sub_selected = subs.iter().any(|(_, _, s)| *s);
        let off_row = adw::ActionRow::builder()
            .title("Off")
            .activatable(true)
            .build();
        if !any_sub_selected {
            off_row.add_suffix(&gtk4::Image::from_icon_name("object-select-symbolic"));
        }
        let ps_off = p.clone_arc();
        off_row.connect_activated(move |_| ps_off.set("sid", "no"));
        self.sub_list.append(&off_row);

        for (id, label, sel) in subs {
            let row = adw::ActionRow::builder()
                .title(&label)
                .activatable(true)
                .build();
            if sel {
                row.add_suffix(&gtk4::Image::from_icon_name("object-select-symbolic"));
            }
            let ps = p.clone_arc();
            row.connect_activated(move |_| ps.set_i64("sid", id));
            self.sub_list.append(&row);
        }

        // Audio devices
        clear_listbox(&self.device_list);
        let cur_dev = p.get("audio-device").unwrap_or_default();
        for (name, desc) in p.audio_devices() {
            let row = adw::ActionRow::builder()
                .title(&desc)
                .activatable(true)
                .build();
            if name == cur_dev {
                row.add_suffix(&gtk4::Image::from_icon_name("object-select-symbolic"));
            }
            let pd = p.clone_arc();
            row.connect_activated(move |_| pd.set("audio-device", &name));
            self.device_list.append(&row);
        }

        // Chapters
        clear_listbox(&self.chapters_list);
        for (title, t) in p.chapters() {
            let row = adw::ActionRow::builder()
                .title(&title)
                .subtitle(&store::format_time(t))
                .activatable(true)
                .build();
            let pc = p.clone_arc();
            row.connect_activated(move |_| pc.seek_abs(t));
            self.chapters_list.append(&row);
        }

        self.refresh_bookmarks(p);
    }

    pub fn refresh_bookmarks(&self, p: &Player) {
        clear_listbox(&self.bookmarks_list);
        let path = p.get("path").unwrap_or_default();
        for (idx, bm) in bookmarks::list_for(&path).into_iter().enumerate() {
            let row = adw::ActionRow::builder()
                .title(&bm.label)
                .subtitle(&store::format_time(bm.time))
                .activatable(true)
                .build();
            let rm = gtk4::Button::builder()
                .icon_name("user-trash-symbolic")
                .css_classes(["flat", "circular"])
                .valign(gtk4::Align::Center)
                .build();
            let path_c = path.clone();
            let b_list = self.bookmarks_list.clone();
            let row_w = row.downgrade();
            rm.connect_clicked(move |_| {
                bookmarks::remove(&path_c, idx);
                if let Some(r) = row_w.upgrade() {
                    b_list.remove(&r);
                }
            });
            row.add_suffix(&rm);
            let pj = p.clone_arc();
            row.connect_activated(move |_| pj.seek_abs(bm.time));
            self.bookmarks_list.append(&row);
        }
    }

    pub fn sync_loop_shuffle(&self, p: &Player) {
        let rep = p.get("loop-file").is_some_and(|v| v != "no" && v != "0");
        if self.repeat_btn.is_active() != rep {
            self.repeat_btn.set_active(rep);
        }
        let shuf = p
            .get(crate::backend::player::SHUFFLE_PROP)
            .is_some_and(|v| v.contains("yes"));
        if self.shuffle_btn.is_active() != shuf {
            self.shuffle_btn.set_active(shuf);
        }
    }
}

fn clear_listbox(lb: &gtk4::ListBox) {
    while let Some(child) = lb.first_child() {
        lb.remove(&child);
    }
}
