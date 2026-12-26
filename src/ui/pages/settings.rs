use super::*;
use crate::settings::Tone;
use std::sync::atomic::Ordering::Relaxed;

pub fn show(ui: &mut Ui, s: &mut Shared) {
    let p = s.p;
    toolbar(ui, &p, "Settings", |_| {});
    let before = s.settings.clone();
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
            ui.set_max_width(680.0);
            let x = &mut s.settings;
            section(ui, &p, "Updates");
            line(ui, &p, "Update speed", "How often the numbers change", |ui| {
                segmented(ui, &p, &mut x.interval, &[(500, "Fast"), (1000, "Normal"), (4000, "Slow"), (0, "Paused")]);
            });
            section(ui, &p, "Window");
            line(ui, &p, "Theme", "", |ui| {
                segmented(ui, &p, &mut x.tone, &[(Tone::System, "System"), (Tone::Light, "Light"), (Tone::Dark, "Dark")]);
            });
            line(ui, &p, "Glass", "Let the blurred desktop show through", |ui| _ = toggle(ui, &p, &mut x.glass, "Glass"));
            line(ui, &p, "Always on top", "Keep RustTask above other windows", |ui| _ = toggle(ui, &p, &mut x.on_top, "Always on top"));
            section(ui, &p, "Pages");
            line(ui, &p, "Start page", "Shown when RustTask opens", |ui| {
                ComboBox::from_id_salt("start").width(150.0).selected_text(x.start_page.title()).show_ui(ui, |ui| {
                    for q in &Page::ALL[..7] {
                        ui.selectable_value(&mut x.start_page, *q, q.title());
                    }
                });
            });
            line(ui, &p, "Group processes by type", "Apps, background and Windows processes", |ui| _ = toggle(ui, &p, &mut x.group, "Group processes by type"));
            section(ui, &p, "Shortcuts");
            for (k, v) in [("Ctrl+F", "Search"), ("Ctrl+N", "Run new task"), ("Delete", "End the selected task"), ("Ctrl+1 … 7", "Switch page"), ("Hold Ctrl", "Freeze the lists"), ("F5", "Refresh now")] {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                text_at(ui.painter(), r, Align::Min, v, body(), p.text);
                text_at(ui.painter(), r, Align::Max, k, body(), p.text2);
            }
            ui.add_space(14.0);
            ui.label(RichText::new(concat!("RustTask ", env!("CARGO_PKG_VERSION"))).font(small()).color(p.text3));
        });
    });
    if s.settings != before {
        s.sampler.interval.store(s.settings.interval, Relaxed);
        if s.settings.interval != before.interval {
            s.sampler.refresh();
        }
        if s.settings.on_top != before.on_top {
            ui.ctx().send_viewport_cmd(ViewportCommand::WindowLevel(if s.settings.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }));
        }
        s.settings.save();
    }
}

fn section(ui: &mut Ui, p: &Palette, t: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(t).font(strong(13.0)).color(p.text));
    ui.add_space(4.0);
}

fn line(ui: &mut Ui, p: &Palette, title: &str, note: &str, control: impl FnOnce(&mut Ui)) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    ui.painter().rect(r, 9, p.hover.gamma_multiply(0.6), Stroke::new(1.0, p.border), StrokeKind::Inside);
    let t = r.shrink2(vec2(14.0, 0.0));
    if note.is_empty() {
        text_at(ui.painter(), t, Align::Min, title, body(), p.text);
    } else {
        text_at(ui.painter(), Rect::from_min_max(t.min + vec2(0.0, 8.0), pos2(t.right(), t.center().y + 1.0)), Align::Min, title, body(), p.text);
        text_at(ui.painter(), Rect::from_min_max(pos2(t.left(), t.center().y), t.max - vec2(0.0, 8.0)), Align::Min, note, small(), p.text2);
    }
    let mut c = ui.new_child(UiBuilder::new().id_salt(title).max_rect(t).layout(Layout::right_to_left(Align::Center)));
    control(&mut c);
    ui.add_space(5.0);
}
