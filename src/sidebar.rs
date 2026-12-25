//! Native Libadwaita side panel: Queue, Tracks & Subs, Chapters & Bookmarks, Video & Audio FX.

use calcite::segmented::{Item as Segment, Segmented};
use crate::backend::{abloop, bookmarks, fx, player::Player, store, suboffset};
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

fn schedule_fx_save(
    fx_state: &Rc<RefCell<fx::FxState>>,
    save_source: &Rc<RefCell<Option<glib::SourceId>>>,
) {
    if let Some(id) = save_source.borrow_mut().take() {
        id.remove();
    }
    let st = fx_state.clone();
    let src = save_source.clone();
    let id = glib::timeout_add_local_once(Duration::from_millis(250), move || {
        *src.borrow_mut() = None;
        st.borrow().save();
    });
    *save_source.borrow_mut() = Some(id);
}

#[derive(Default)]
struct ListSnapshots {
    queue: Vec<(String, bool)>,
    audio: Vec<(i64, String, bool)>,
    subs: Vec<(i64, String, bool)>,
    devices: (String, Vec<(String, String)>),
    chapters: Vec<(String, u64)>,
    bookmarks_key: String,
    bookmarks: Vec<(String, u64)>,
}

pub struct SidebarUi {
    pub root: adw::ToolbarView,
    pub stack: adw::ViewStack,
    // Queue
    queue_stack: gtk4::Stack,
    queue_list: gtk4::ListBox,
    shuffle_btn: gtk4::ToggleButton,
    repeat_btn: gtk4::ToggleButton,
    // Tracks
    audio_list: gtk4::ListBox,
    sub_list: gtk4::ListBox,
    device_list: gtk4::ListBox,
    sub_delay_lbl: gtk4::Label,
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
    snapshots: RefCell<ListSnapshots>,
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
        let fx_save_src: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let stack = adw::ViewStack::new();

        // --- TAB 1: QUEUE ---
        let queue_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        queue_box.set_margin_top(10);
        queue_box.set_margin_bottom(12);
        queue_box.set_margin_start(12);
        queue_box.set_margin_end(12);

        let q_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let q_title = gtk4::Label::new(Some("Up Next"));
        q_title.set_css_classes(&["heading"]);
        q_title.set_xalign(0.0);
        q_title.set_valign(gtk4::Align::Center);
        q_title.set_margin_start(6);
        q_bar.append(&q_title);
        let q_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        q_spacer.set_hexpand(true);
        q_bar.append(&q_spacer);

        let add_btn = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("Add files to the queue")
            .css_classes(["flat", "circular"])
            .build();
        let shuffle_btn = gtk4::ToggleButton::builder()
            .icon_name("media-playlist-shuffle-symbolic")
            .tooltip_text("Shuffle")
            .css_classes(["flat", "circular"])
            .build();
        let repeat_btn = gtk4::ToggleButton::builder()
            .icon_name("media-playlist-repeat-symbolic")
            .tooltip_text("Repeat current file")
            .css_classes(["flat", "circular"])
            .build();
        let clear_btn = gtk4::Button::builder()
            .icon_name("edit-clear-all-symbolic")
            .tooltip_text("Clear queue")
            .css_classes(["flat", "circular"])
            .build();
        q_bar.append(&add_btn);
        q_bar.append(&shuffle_btn);
        q_bar.append(&repeat_btn);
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

        let queue_empty = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        queue_empty.set_halign(gtk4::Align::Center);
        queue_empty.set_valign(gtk4::Align::Center);
        queue_empty.set_margin_top(32);
        queue_empty.set_margin_bottom(32);
        let queue_empty_icon = gtk4::Image::from_icon_name("view-list-symbolic");
        queue_empty_icon.set_pixel_size(32);
        queue_empty_icon.set_css_classes(&["dim-label"]);
        queue_empty.append(&queue_empty_icon);
        let queue_empty_label = gtk4::Label::new(Some("Your queue is empty"));
        queue_empty_label.set_css_classes(&["dim-label"]);
        queue_empty.append(&queue_empty_label);
        let queue_empty_hint = gtk4::Label::new(Some("Open files to add them here"));
        queue_empty_hint.set_css_classes(&["caption", "dim-label"]);
        queue_empty.append(&queue_empty_hint);

        let queue_stack = gtk4::Stack::builder().vexpand(true).build();
        queue_stack.add_named(&q_scroll, Some("list"));
        queue_stack.add_named(&queue_empty, Some("empty"));
        queue_stack.set_visible_child_name("empty");
        queue_box.append(&queue_stack);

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
            p_shuf.set(
                crate::backend::player::SHUFFLE_PROP,
                if on { "yes" } else { "no" },
            );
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
        audio_delay_lbl.set_css_classes(&["lvideos-num", "dim-label"]);
        audio_delay_lbl.set_width_chars(5);
        audio_delay_lbl.set_xalign(1.0);
        let ad_row = adw::ActionRow::builder().title("Audio Delay").build();
        let ad_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        ad_box.set_valign(gtk4::Align::Center);
        let ad_minus = gtk4::Button::builder()
            .icon_name("value-decrease-symbolic")
            .tooltip_text("−0.1 s")
            .css_classes(["flat", "circular"])
            .build();
        let ad_zero = gtk4::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text("Reset audio delay")
            .css_classes(["flat", "circular"])
            .build();
        let ad_plus = gtk4::Button::builder()
            .icon_name("value-increase-symbolic")
            .tooltip_text("+0.1 s")
            .css_classes(["flat", "circular"])
            .build();
        ad_box.append(&audio_delay_lbl);
        ad_box.append(&ad_minus);
        ad_box.append(&ad_zero);
        ad_box.append(&ad_plus);
        ad_row.add_suffix(&ad_box);
        audio_group.add(&ad_row);
        tracks_page.add(&audio_group);

        let sub_group = adw::PreferencesGroup::builder().title("Subtitles").build();
        let load_sub_btn = icon_text_button("document-open-symbolic", "Load");
        load_sub_btn.set_tooltip_text(Some("Load an external subtitle file"));
        load_sub_btn.add_css_class("flat");
        let sub_cb = on_open_sub.clone();
        load_sub_btn.connect_clicked(move |_| sub_cb());
        sub_group.set_header_suffix(Some(&load_sub_btn));

        let sub_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        sub_group.add(&sub_list);

        let sub_delay_lbl = gtk4::Label::new(Some("0.0 s"));
        sub_delay_lbl.set_css_classes(&["lvideos-num", "dim-label"]);
        sub_delay_lbl.set_width_chars(5);
        sub_delay_lbl.set_xalign(1.0);
        let sd_row = adw::ActionRow::builder().title("Subtitle Delay").build();
        let sd_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        sd_box.set_valign(gtk4::Align::Center);
        let sd_minus = gtk4::Button::builder()
            .icon_name("value-decrease-symbolic")
            .tooltip_text("−0.1 s")
            .css_classes(["flat", "circular"])
            .build();
        let sd_zero = gtk4::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text("Reset subtitle delay")
            .css_classes(["flat", "circular"])
            .build();
        let sd_plus = gtk4::Button::builder()
            .icon_name("value-increase-symbolic")
            .tooltip_text("+0.1 s")
            .css_classes(["flat", "circular"])
            .build();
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

        stack
            .add_titled(&tracks_page, Some("tracks"), "Tracks")
            .set_icon_name(Some("media-view-subtitles-symbolic"));

        // --- TAB 3: CHAPTERS, A-B LOOP & BOOKMARKS ---
        let ch_page = adw::PreferencesPage::new();

        let ab_group = adw::PreferencesGroup::builder()
            .title("A-B Loop and Frame Step")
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
        let btn_clr = icon_text_button("edit-clear-symbolic", "Clear");
        let btn_fprev = gtk4::Button::builder()
            .icon_name("lvideos-frame-step-back-symbolic")
            .tooltip_text("Previous frame (,)")
            .css_classes(["flat", "circular"])
            .build();
        let btn_fnext = gtk4::Button::builder()
            .icon_name("lvideos-frame-step-forward-symbolic")
            .tooltip_text("Next frame (.)")
            .css_classes(["flat", "circular"])
            .build();
        ab_box.append(&btn_a);
        ab_box.append(&btn_b);
        ab_box.append(&btn_clr);
        let ab_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        ab_spacer.set_hexpand(true);
        ab_box.append(&ab_spacer);
        ab_box.append(&btn_fprev);
        ab_box.append(&btn_fnext);
        ab_btn_row.set_child(Some(&ab_box));
        ab_group.add(&ab_row);
        ab_group.add(&ab_btn_row);
        ch_page.add(&ab_group);

        let bm_group = adw::PreferencesGroup::builder().title("Bookmarks").build();
        let add_bm_btn = icon_text_button("bookmark-new-symbolic", "Add");
        add_bm_btn.set_tooltip_text(Some("Bookmark the current position"));
        add_bm_btn.add_css_class("flat");
        bm_group.set_header_suffix(Some(&add_bm_btn));
        let bookmarks_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        bm_group.add(&bookmarks_list);
        ch_page.add(&bm_group);

        let ch_group = adw::PreferencesGroup::builder().title("Chapters").build();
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

        stack
            .add_titled(&ch_page, Some("chapters"), "Chapters")
            .set_icon_name(Some("view-pin-symbolic"));

        // --- TAB 4: VIDEO & AUDIO FX ---
        let fx_page = adw::PreferencesPage::new();

        let vid_group = adw::PreferencesGroup::builder()
            .title("Video Picture")
            .build();
        let vid_reset = gtk4::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text("Reset picture controls")
            .css_classes(["flat", "circular"])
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
            scale.set_value_pos(gtk4::PositionType::Right);
            row.add_suffix(&scale);
            vid_group.add(&row);

            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            let ss = fx_save_src.clone();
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
                drop(st);
                schedule_fx_save(&fxs, &ss);
            });
            video_sliders.push((key, scale));
        }

        let deband_row = adw::SwitchRow::builder().title("Deband").build();
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            let ss = fx_save_src.clone();
            deband_row.connect_active_notify(move |r| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                st.deband = r.is_active();
                st.apply_video(&p);
                drop(st);
                schedule_fx_save(&fxs, &ss);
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
            let ss = fx_save_src.clone();
            aspect_row.connect_selected_notify(move |r| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                st.aspect_index = r.selected() as usize;
                st.apply_video(&p);
                drop(st);
                schedule_fx_save(&fxs, &ss);
            });
        }
        vid_group.add(&aspect_row);
        fx_page.add(&vid_group);

        // Audio Equalizer
        let eq_group = adw::PreferencesGroup::builder()
            .title("Audio Equalizer")
            .build();
        let eq_reset = gtk4::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text("Reset equalizer")
            .css_classes(["flat", "circular"])
            .build();
        eq_group.set_header_suffix(Some(&eq_reset));

        let eq_switch = adw::SwitchRow::builder().title("Enable Equalizer").build();
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            let ss = fx_save_src.clone();
            eq_switch.connect_active_notify(move |r| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                st.eq_enabled = r.is_active();
                st.apply_audio(&p);
                drop(st);
                schedule_fx_save(&fxs, &ss);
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
        eq_preamp.set_draw_value(true);
        eq_preamp.set_value_pos(gtk4::PositionType::Right);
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
            scale.set_draw_value(true);
            scale.set_value_pos(gtk4::PositionType::Right);
            row.add_suffix(&scale);
            eq_group.add(&row);
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            let ss = fx_save_src.clone();
            scale.connect_value_changed(move |s| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                if let Some(b) = st.eq_bands.get_mut(idx) {
                    *b = s.value() as f32;
                    st.eq_enabled = true;
                    st.apply_audio(&p);
                    drop(st);
                    schedule_fx_save(&fxs, &ss);
                }
            });
            eq_bands.push(scale);
        }
        {
            let p = player.clone();
            let fxs = fx_state.clone();
            let g = fx_guard.clone();
            let ss = fx_save_src.clone();
            eq_preamp.connect_value_changed(move |s| {
                if g.get() {
                    return;
                }
                let mut st = fxs.borrow_mut();
                st.eq_preamp = s.value() as f32;
                st.eq_enabled = true;
                st.apply_audio(&p);
                drop(st);
                schedule_fx_save(&fxs, &ss);
            });
        }
        fx_page.add(&eq_group);

        stack
            .add_titled(&fx_page, Some("fx"), "FX")
            .set_icon_name(Some("applications-multimedia-symbolic"));

        // Nagłówek panelu: przełącznik z Calcite
        const PAGES: [(&str, &str); 4] = [
            ("queue", "Queue"),
            ("tracks", "Tracks"),
            ("chapters", "Chapters"),
            ("fx", "FX"),
        ];
        let switcher = Segmented::new(32, 12.5);
        switcher.set_items(
            PAGES
                .map(|(_, label)| Segment { label: label.into(), tooltip: String::new() })
                .to_vec(),
            0,
        );
        switcher.set_size_request(272, -1);
        switcher.set_valign(gtk4::Align::Center);
        let pages = stack.clone();
        switcher.connect_picked(move |i| pages.set_visible_child_name(PAGES[i].0));
        let bar = switcher.clone();
        stack.connect_visible_child_name_notify(move |s| {
            let name = s.visible_child_name();
            if let Some(i) = PAGES.iter().position(|(id, _)| Some(*id) == name.as_deref()) {
                bar.select(i);
            }
        });
        let close_btn = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close panel")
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
            queue_stack,
            queue_list,
            shuffle_btn,
            repeat_btn,
            audio_list,
            sub_list,
            device_list,
            sub_delay_lbl,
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
            snapshots: RefCell::new(ListSnapshots::default()),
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
        let queue = p.queue();
        let audio = p.tracks("audio");
        let subs = p.tracks("sub");
        let cur_dev = p.get("audio-device").unwrap_or_default();
        let devices = p.audio_devices();
        let chapters = p.chapters();
        let chapter_snap: Vec<(String, u64)> = chapters
            .iter()
            .map(|(t, s)| (t.clone(), s.to_bits()))
            .collect();

        let (q_dirty, a_dirty, s_dirty, d_dirty, c_dirty) = {
            let mut snap = self.snapshots.borrow_mut();
            let qd = snap.queue != queue;
            if qd {
                snap.queue = queue.clone();
            }
            let ad = snap.audio != audio;
            if ad {
                snap.audio = audio.clone();
            }
            let sd = snap.subs != subs;
            if sd {
                snap.subs = subs.clone();
            }
            let dev_pair = (cur_dev.clone(), devices.clone());
            let dd = snap.devices != dev_pair;
            if dd {
                snap.devices = dev_pair;
            }
            let cd = snap.chapters != chapter_snap;
            if cd {
                snap.chapters = chapter_snap;
            }
            (qd, ad, sd, dd, cd)
        };

        // Queue
        if q_dirty {
            clear_listbox(&self.queue_list);
            let q_len = queue.len();
            self.queue_stack
                .set_visible_child_name(if q_len == 0 { "empty" } else { "list" });
            for (i, (file, cur)) in queue.into_iter().enumerate() {
                let row = adw::ActionRow::builder()
                    .title(&store::display_name(&file))
                    .tooltip_text(&file)
                    .activatable(true)
                    .build();
                row.set_title_lines(1);
                if cur {
                    let icon = gtk4::Image::from_icon_name("media-playback-start-symbolic");
                    icon.set_css_classes(&["accent"]);
                    row.add_prefix(&icon);
                }
                let idx = i as i32;
                let ctrl = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                ctrl.set_valign(gtk4::Align::Center);
                let up = gtk4::Button::builder()
                    .icon_name("go-up-symbolic")
                    .tooltip_text("Move up")
                    .css_classes(["flat", "circular"])
                    .sensitive(i > 0)
                    .build();
                let pu = p.clone_arc();
                up.connect_clicked(move |_| pu.move_index(idx, -1));
                let dn = gtk4::Button::builder()
                    .icon_name("go-down-symbolic")
                    .tooltip_text("Move down")
                    .css_classes(["flat", "circular"])
                    .sensitive(i + 1 < q_len)
                    .build();
                let pd = p.clone_arc();
                dn.connect_clicked(move |_| pd.move_index(idx, 1));
                let rm = gtk4::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .tooltip_text("Remove from queue")
                    .css_classes(["flat", "circular"])
                    .build();
                let pr = p.clone_arc();
                rm.connect_clicked(move |_| pr.remove_index(idx));
                ctrl.append(&up);
                ctrl.append(&dn);
                ctrl.append(&rm);
                row.add_suffix(&ctrl);
                let pp = p.clone_arc();
                row.connect_activated(move |_| pp.play_index(idx));
                self.queue_list.append(&row);
            }
        }

        // Audio tracks
        if a_dirty {
            clear_listbox(&self.audio_list);
            for (id, label, sel) in audio {
                let row = adw::ActionRow::builder()
                    .title(&label)
                    .activatable(true)
                    .build();
                let icon = gtk4::Image::from_icon_name("audio-x-generic-symbolic");
                icon.set_css_classes(&["dim-label"]);
                row.add_prefix(&icon);
                if sel {
                    row.add_suffix(&gtk4::Image::from_icon_name("object-select-symbolic"));
                }
                let pa = p.clone_arc();
                row.connect_activated(move |_| pa.set_i64("aid", id));
                self.audio_list.append(&row);
            }
        }

        // Subtitles
        if s_dirty {
            clear_listbox(&self.sub_list);
            let any_sub_selected = subs.iter().any(|(_, _, s)| *s);
            let off_row = adw::ActionRow::builder()
                .title("Off")
                .activatable(true)
                .build();
            let off_icon = gtk4::Image::from_icon_name("media-view-subtitles-symbolic");
            off_icon.set_css_classes(&["dim-label"]);
            off_row.add_prefix(&off_icon);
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
                let icon = gtk4::Image::from_icon_name("media-view-subtitles-symbolic");
                icon.set_css_classes(&["dim-label"]);
                row.add_prefix(&icon);
                if sel {
                    row.add_suffix(&gtk4::Image::from_icon_name("object-select-symbolic"));
                }
                let ps = p.clone_arc();
                row.connect_activated(move |_| ps.set_i64("sid", id));
                self.sub_list.append(&row);
            }
        }

        // Audio devices
        if d_dirty {
            clear_listbox(&self.device_list);
            for (name, desc) in devices {
                let row = adw::ActionRow::builder()
                    .title(&desc)
                    .tooltip_text(&desc)
                    .activatable(true)
                    .build();
                row.set_title_lines(1);
                let icon = gtk4::Image::from_icon_name("audio-speakers-symbolic");
                icon.set_css_classes(&["dim-label"]);
                row.add_prefix(&icon);
                if name == cur_dev {
                    row.add_suffix(&gtk4::Image::from_icon_name("object-select-symbolic"));
                }
                let pd = p.clone_arc();
                row.connect_activated(move |_| pd.set("audio-device", &name));
                self.device_list.append(&row);
            }
        }

        // Chapters
        if c_dirty {
            clear_listbox(&self.chapters_list);
            if chapters.is_empty() {
                self.chapters_list.append(&empty_row(
                    "No chapters",
                    "This file has no chapter markers",
                ));
            }
            for (title, t) in chapters {
                let row = adw::ActionRow::builder()
                    .title(&title)
                    .subtitle(&store::format_time(t))
                    .activatable(true)
                    .build();
                let icon = gtk4::Image::from_icon_name("mark-location-symbolic");
                icon.set_css_classes(&["dim-label"]);
                row.add_prefix(&icon);
                let pc = p.clone_arc();
                row.connect_activated(move |_| pc.seek_abs(t));
                self.chapters_list.append(&row);
            }
        }

        self.refresh_bookmarks(p);
    }

    pub fn refresh_bookmarks(&self, p: &Player) {
        let path = p.get("path").unwrap_or_default();
        let entries = bookmarks::list_for(&path);
        let bm_snap: Vec<(String, u64)> = entries
            .iter()
            .map(|b| (b.label.clone(), b.time.to_bits()))
            .collect();
        {
            let mut snap = self.snapshots.borrow_mut();
            if snap.bookmarks_key == path && snap.bookmarks == bm_snap {
                return;
            }
            snap.bookmarks_key = path.clone();
            snap.bookmarks = bm_snap;
        }
        rebuild_bookmarks_list(&self.bookmarks_list, p, &path);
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

fn empty_row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .sensitive(false)
        .build()
}

fn icon_text_button(icon: &str, text: &str) -> gtk4::Button {
    let button = gtk4::Button::new();
    let content = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    content.append(&gtk4::Image::from_icon_name(icon));
    content.append(&gtk4::Label::new(Some(text)));
    button.set_child(Some(&content));
    button
}

fn clear_listbox(lb: &gtk4::ListBox) {
    while let Some(child) = lb.first_child() {
        lb.remove(&child);
    }
}

fn rebuild_bookmarks_list(list: &gtk4::ListBox, p: &Player, path: &str) {
    clear_listbox(list);
    let entries = bookmarks::list_for(path);
    if entries.is_empty() {
        list.append(&empty_row(
            "No bookmarks",
            "Use Add to save the current position",
        ));
        return;
    }
    for (idx, bm) in entries.into_iter().enumerate() {
        let row = adw::ActionRow::builder()
            .title(&bm.label)
            .subtitle(&store::format_time(bm.time))
            .activatable(true)
            .build();
        let icon = gtk4::Image::from_icon_name("bookmark-new-symbolic");
        icon.set_css_classes(&["dim-label"]);
        row.add_prefix(&icon);
        let rm = gtk4::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Delete bookmark")
            .css_classes(["flat", "circular"])
            .valign(gtk4::Align::Center)
            .build();
        let path_c = path.to_string();
        let list_c = list.clone();
        let pr = p.clone_arc();
        rm.connect_clicked(move |_| {
            bookmarks::remove(&path_c, idx);
            rebuild_bookmarks_list(&list_c, &pr, &path_c);
        });
        row.add_suffix(&rm);
        let pj = p.clone_arc();
        row.connect_activated(move |_| pj.seek_abs(bm.time));
        list.append(&row);
    }
}
