use super::theme::*;
use crate::sys::perf::{History, SAMPLES};
use egui::*;

/// Glyphs in Segoe Fluent Icons / Segoe MDL2 Assets.
pub mod glyph {
    pub const MENU: &str = "\u{E700}";
    pub const PROCESSES: &str = "\u{ECAA}";
    pub const PERFORMANCE: &str = "\u{E9D9}";
    pub const HISTORY: &str = "\u{E81C}";
    pub const STARTUP: &str = "\u{E7B5}";
    pub const USERS: &str = "\u{E716}";
    pub const DETAILS: &str = "\u{E8FD}";
    pub const SERVICES: &str = "\u{E90F}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const DOWN: &str = "\u{E70D}";
    pub const UP: &str = "\u{E70E}";
    pub const RUN: &str = "\u{E8A7}";
    pub const END: &str = "\u{E711}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const LEAF: &str = "\u{EC0A}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PLAY: &str = "\u{E768}";
    pub const STOP: &str = "\u{E71A}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const APP: &str = "\u{E7C4}";
    pub const DISCONNECT: &str = "\u{E839}";
    pub const SIGN_OUT: &str = "\u{F3B1}";
    pub const CHECK: &str = "\u{E73E}";
    pub const DELETE: &str = "\u{E74D}";
    pub const COLUMNS: &str = "\u{E8A9}";
    pub const OPEN: &str = "\u{E8A7}";
}

pub fn text_at(p: &Painter, rect: Rect, align: Align, text: &str, font: FontId, color: Color32) -> f32 {
    let mut job = text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let g = p.layout_job(job);
    let x = match align {
        Align::Min => rect.left(),
        Align::Center => rect.center().x - g.size().x / 2.0,
        Align::Max => rect.right() - g.size().x,
    };
    let w = g.size().x;
    p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    w
}

/// Icon and label; quiet until hovered.
pub fn tool(ui: &mut Ui, p: &Palette, icon_text: &str, label: &str, enabled: bool) -> Response {
    let g = ui.painter().layout_no_wrap(label.into(), body(), p.text);
    let w = 10.0 + 15.0 + if label.is_empty() { 0.0 } else { 8.0 + g.size().x } + 10.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 30.0), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if enabled && (resp.hovered() || resp.has_focus()) {
        ui.painter().rect_filled(r, 7, if resp.is_pointer_button_down_on() { p.select } else { p.hover });
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(r, 7, Stroke::new(1.0, p.accent), StrokeKind::Inside);
    }
    let c = if enabled { p.text } else { p.text3.gamma_multiply(0.6) };
    ui.painter().text(pos2(r.left() + 17.5, r.center().y), Align2::CENTER_CENTER, icon_text, icon(14.0), c);
    if !label.is_empty() {
        ui.painter().galley_with_override_text_color(pos2(r.left() + 33.0, r.center().y - g.size().y / 2.0), g, c);
    }
    resp
}

pub fn separator(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(9.0, 30.0), Sense::hover());
    ui.painter().vline(r.center().x, r.shrink2(vec2(0.0, 7.0)).y_range(), Stroke::new(1.0, p.border));
}

pub fn toggle(ui: &mut Ui, p: &Palette, on: &mut bool, label: &str) -> Response {
    let (r, mut resp) = ui.allocate_exact_size(vec2(38.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, label));
    switch_at(ui, p, r, *on, resp.hovered() || resp.has_focus(), resp.id);
    resp
}

pub fn switch_at(ui: &Ui, p: &Palette, r: Rect, on: bool, hot: bool, id: Id) {
    let t = ui.ctx().animate_bool_responsive(id, on);
    let off = if hot { p.select_edge } else { p.select };
    ui.painter().rect(r, 10, off.lerp_to_gamma(p.accent, t), Stroke::new(1.0, p.border), StrokeKind::Inside);
    let x = lerp(r.left() + 10.0..=r.right() - 10.0, t);
    ui.painter().circle_filled(pos2(x, r.center().y), 6.0, if on && p.dark { Color32::from_rgb(40, 12, 28) } else if on { Color32::WHITE } else { p.text2 });
}

/// A row of mutually exclusive choices.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, p: &Palette, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    Frame::new().fill(p.hover).corner_radius(8).stroke(Stroke::new(1.0, p.border)).inner_margin(2).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // read left to right even where the layout runs the other way
            let mut order: Vec<_> = options.iter().collect();
            if ui.layout().prefer_right_to_left() {
                order.reverse();
            }
            for (v, label) in order {
                let on = *value == *v;
                let g = ui.painter().layout_no_wrap(label.to_string(), body(), if on { p.text } else { p.text2 });
                let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 22.0, 26.0), Sense::click());
                resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *label));
                if on {
                    ui.painter().rect(r, 6, p.select, Stroke::new(1.0, p.select_edge), StrokeKind::Inside);
                } else if resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(r, 6, p.hover);
                }
                let c = g.job.sections[0].format.color;
                ui.painter().galley(r.center() - g.size() / 2.0, g, c);
                if resp.clicked() && !on {
                    *value = *v;
                    changed = true;
                }
            }
        });
    });
    changed
}

pub struct Series<'a> {
    pub history: &'a History,
    pub color: Color32,
    pub filled: bool,
}

fn points(r: Rect, h: &History, max: f32) -> Vec<Pos2> {
    let n = h.0.len();
    h.0.iter().enumerate().map(|(i, v)| {
        // newest on the right edge
        let x = r.right() - (n - 1 - i) as f32 / (SAMPLES - 1) as f32 * r.width();
        pos2(x, r.bottom() - (v / max.max(f32::EPSILON)).clamp(0.0, 1.0) * r.height())
    }).collect()
}

/// Lines over a fill that fades towards the baseline.
pub fn plot(p: &Painter, r: Rect, series: &[Series], max: f32, width: f32) {
    let p = p.with_clip_rect(r.expand(1.0));
    for s in series {
        let pts = points(r, s.history, max);
        if s.filled && pts.len() > 1 {
            let mut m = Mesh::default();
            for q in &pts {
                let t = (r.bottom() - q.y) / r.height().max(1.0);
                m.colored_vertex(*q, s.color.gamma_multiply(0.10 + 0.24 * t));
                m.colored_vertex(pos2(q.x, r.bottom()), s.color.gamma_multiply(0.03));
            }
            for i in 0..pts.len() as u32 - 1 {
                m.add_triangle(i * 2, i * 2 + 1, i * 2 + 2);
                m.add_triangle(i * 2 + 1, i * 2 + 3, i * 2 + 2);
            }
            p.add(m);
        }
        if pts.len() > 1 {
            p.line(pts, Stroke::new(width, s.color));
        }
    }
}

/// Framed graph with grid lines and a readout under the pointer.
pub fn graph(ui: &mut Ui, pal: &Palette, r: Rect, series: &[Series], max: f32, readout: impl Fn(usize) -> String) {
    let resp = ui.interact(r, ui.scope_id().with(("graph", r.min.x as i32, r.min.y as i32)), Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, 8, pal.hover.gamma_multiply(0.5));
    let line = Stroke::new(1.0, pal.border.gamma_multiply(0.55));
    let rows = if r.height() > 90.0 { 4 } else { 2 };
    (1..rows).for_each(|i| _ = p.hline(r.x_range(), r.top() + r.height() * i as f32 / rows as f32, line));
    let inner = r.shrink(1.0);
    plot(&p, inner, series, max, 1.5);
    p.rect_stroke(r, 8, Stroke::new(1.0, pal.border), StrokeKind::Inside);
    if let (Some(pos), Some(first)) = (resp.hover_pos(), series.first()) {
        let back = ((inner.right() - pos.x) / inner.width() * (SAMPLES - 1) as f32).round() as usize;
        let n = first.history.0.len();
        if back < n {
            let i = n - 1 - back;
            let x = inner.right() - back as f32 / (SAMPLES - 1) as f32 * inner.width();
            p.vline(x, inner.y_range(), Stroke::new(1.0, pal.select_edge));
            for s in series {
                if let Some(q) = points(inner, s.history, max).get(i) {
                    p.circle_filled(*q, 3.0, s.color);
                }
            }
            resp.on_hover_text_at_pointer(readout(i));
        }
    }
}

pub fn stat(ui: &mut Ui, p: &Palette, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(label).font(small()).color(p.text2));
        ui.label(RichText::new(value).font(strong(18.0)).color(p.text));
    });
}
