//! One table for every page: sortable, resizable, scrolls both ways and draws only visible rows.

use super::theme::*;
use super::widgets::{glyph, text_at};
use egui::*;

pub struct Col {
    pub title: &'static str,
    pub width: f32,
    pub right: bool,
    pub shown: bool,
}

pub const fn col(title: &'static str, width: f32) -> Col {
    Col { title, width, right: false, shown: true }
}
pub const fn num(title: &'static str, width: f32) -> Col {
    Col { title, width, right: true, shown: true }
}
pub const fn hidden(c: Col) -> Col {
    Col { shown: false, ..c }
}

pub struct Table {
    id: &'static str,
    cols: &'static [Col],
    pub sort: usize,
    pub desc: bool,
    widths: Vec<f32>,
    shown: Vec<bool>,
    scroll_to: Option<usize>,
}

pub struct Row<'a> {
    pub painter: &'a Painter,
    pub index: usize,
    pub rect: Rect,
    cells: &'a [(usize, f32, f32)],
}

impl Row<'_> {
    /// (column, cell) for every shown column
    pub fn cells(&self) -> impl Iterator<Item = (usize, Rect)> + '_ {
        self.cells.iter().map(|&(c, x, w)| (c, Rect::from_min_size(pos2(self.rect.left() + x, self.rect.top()), vec2(w, self.rect.height()))))
    }

    pub fn text(&self, cell: Rect, right: bool, text: &str, color: Color32) {
        text_at(self.painter, cell.shrink2(vec2(10.0, 0.0)), if right { Align::Max } else { Align::Min }, text, body(), color);
    }

    pub fn heat(&self, cell: Rect, p: &Palette, load: f32) {
        self.painter.rect_filled(cell.shrink2(vec2(1.0, 1.0)), 5, p.heat(load));
    }
}

/// A pointer action on a row, with the distance from the row's left edge.
pub type Hit = Option<(usize, f32)>;

pub struct Output {
    pub response: Response,
    pub clicked: Hit,
    pub double: Hit,
    pub secondary: Hit,
    /// (row, column) under the pointer
    pub hovered: Option<(usize, usize)>,
}

pub const ROW: f32 = 30.0;
const HEAD: f32 = 34.0;

impl Table {
    pub fn new(id: &'static str, cols: &'static [Col], sort: usize, desc: bool) -> Self {
        Table { id, cols, sort, desc, widths: cols.iter().map(|c| c.width).collect(), shown: cols.iter().map(|c| c.shown).collect(), scroll_to: None }
    }

    pub fn reveal(&mut self, row: usize) {
        self.scroll_to = Some(row);
    }

    pub fn column_menu(&mut self, ui: &mut Ui) {
        for (i, c) in self.cols.iter().enumerate().skip(1) {
            ui.checkbox(&mut self.shown[i], c.title);
        }
    }

    /// `total` is a line above a column title, `is_row` says false for section headings.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, rows: usize, total: impl Fn(usize) -> String, is_row: impl Fn(usize) -> bool, selected: Option<usize>, draw: impl Fn(&Row)) -> Output {
        let area = ui.available_rect_before_wrap();
        let tall = (0..self.cols.len()).any(|c| self.shown[c] && !total(c).is_empty());
        let head_h = if tall { 50.0 } else { HEAD };
        let head = Rect::from_min_size(area.min, vec2(area.width(), head_h));
        let body_rect = Rect::from_min_max(pos2(area.left(), head.bottom() + 1.0), area.max);
        let pad = 8.0;

        // the first column takes what is left over
        let fixed: f32 = (1..self.cols.len()).filter(|&i| self.shown[i]).map(|i| self.widths[i]).sum();
        let first = self.widths[0].max(area.width() - 2.0 * pad - fixed);
        let mut x = 0.0;
        let cells: Vec<(usize, f32, f32)> = (0..self.cols.len()).filter(|&i| self.shown[i]).map(|i| {
            let w = if i == 0 { first } else { self.widths[i] };
            x += w;
            (i, x - w, w)
        }).collect();
        let width = x + 2.0 * pad;

        let mut child = ui.new_child(UiBuilder::new().id_salt(self.id).max_rect(body_rect));
        child.set_clip_rect(body_rect.intersect(ui.clip_rect()));
        let offset_id = ui.scope_id().with((self.id, "offset"));
        let mut area_widget = ScrollArea::both().id_salt(self.id).auto_shrink(false);
        if let Some(row) = self.scroll_to.take() {
            let top = ui.data(|d| d.get_temp::<Vec2>(offset_id)).unwrap_or_default().y;
            let (a, b) = (row as f32 * ROW, (row + 1) as f32 * ROW);
            if a < top {
                area_widget = area_widget.vertical_scroll_offset(a);
            } else if b > top + body_rect.height() {
                area_widget = area_widget.vertical_scroll_offset(b - body_rect.height());
            }
        }
        let out = area_widget.show_viewport(&mut child, |ui, view| {
            ui.set_min_size(vec2(width, rows as f32 * ROW + 6.0));
            let origin = ui.min_rect().min;
            let full = Rect::from_min_size(origin, vec2(width.max(view.width()), (rows as f32 * ROW + 6.0).max(view.height())));
            let resp = ui.interact(full, ui.scope_id().with("rows"), Sense::click());
            let at = |pos: Option<Pos2>| -> Hit {
                let q = pos?;
                let i = ((q.y - origin.y - 3.0) / ROW).floor();
                (i >= 0.0 && (i as usize) < rows).then_some((i as usize, q.x - origin.x - pad))
            };
            let hover = at(resp.hover_pos());
            let a = ((view.top() - 3.0) / ROW).floor().max(0.0) as usize;
            let b = ((view.bottom() / ROW).ceil() as usize + 1).min(rows);
            for i in a..b {
                let rect = Rect::from_min_size(origin + vec2(pad, 3.0 + i as f32 * ROW), vec2(width - 2.0 * pad, ROW));
                if is_row(i) {
                    if selected == Some(i) {
                        ui.painter().rect(rect, 7, p.select, Stroke::new(1.0, p.select_edge), StrokeKind::Inside);
                    } else if hover.is_some_and(|h| h.0 == i) {
                        ui.painter().rect_filled(rect, 7, p.hover);
                    }
                }
                draw(&Row { painter: ui.painter(), index: i, rect, cells: &cells });
            }
            let q = at(resp.interact_pointer_pos());
            Output {
                clicked: q.filter(|_| resp.clicked()),
                double: q.filter(|_| resp.double_clicked()),
                secondary: q.filter(|_| resp.secondary_clicked()),
                hovered: hover.and_then(|(i, x)| cells.iter().find(|c| x >= c.1 && x < c.1 + c.2).map(|c| (i, c.0))),
                response: resp,
            }
        });
        ui.data_mut(|d| d.insert_temp(offset_id, out.state.clamped_offset()));

        // header, following the horizontal scroll
        let hp = ui.painter_at(head);
        let left = head.left() + pad - out.state.clamped_offset().x;
        for (n, &(c, x, w)) in cells.iter().enumerate() {
            let r = Rect::from_min_size(pos2(left + x, head.top()), vec2(w, head_h));
            let resp = ui.interact(r.intersect(head), ui.scope_id().with((self.id, "head", c)), Sense::click());
            let active = self.sort == c;
            if resp.hovered() {
                hp.rect_filled(r.shrink2(vec2(1.0, 4.0)), 6, p.hover);
            }
            let align = if self.cols[c].right { Align::Max } else { Align::Min };
            let mut cell = r.shrink2(vec2(10.0, 0.0));
            if tall {
                let t = total(c);
                if !t.is_empty() {
                    text_at(&hp, Rect::from_min_max(pos2(cell.left(), r.top() + 6.0), pos2(cell.right(), r.top() + 27.0)), align, &t, strong(15.0), p.text);
                }
                cell.min.y = r.top() + 25.0;
                cell.max.y = r.bottom() - 5.0;
            }
            let color = if active { p.text } else { p.text2 };
            let arrow = if self.desc { glyph::DOWN } else { glyph::UP };
            if self.cols[c].right {
                if active {
                    let used = text_at(&hp, cell, align, self.cols[c].title, small(), color);
                    hp.text(pos2(cell.right() - used - 9.0, cell.center().y), Align2::CENTER_CENTER, arrow, icon(8.0), color);
                } else {
                    text_at(&hp, cell, align, self.cols[c].title, small(), color);
                }
            } else {
                let used = text_at(&hp, cell, align, self.cols[c].title, small(), color);
                if active {
                    hp.text(pos2(cell.left() + used + 10.0, cell.center().y), Align2::CENTER_CENTER, arrow, icon(8.0), color);
                }
            }
            if resp.clicked() {
                if active {
                    self.desc = !self.desc;
                } else {
                    // biggest numbers first, names from A
                    (self.sort, self.desc) = (c, self.cols[c].right);
                }
            }
            resp.context_menu(|ui| {
                ui.set_min_width(170.0);
                self.column_menu(ui);
            });
            // The first column has no width of its own, so its edge resizes the next one the other way.
            let edge = Rect::from_center_size(pos2(r.right(), r.center().y), vec2(8.0, head_h));
            let grab = ui.interact(edge.intersect(head), ui.scope_id().with((self.id, "edge", c)), Sense::drag()).on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
            if grab.hovered() || grab.dragged() {
                hp.vline(r.right(), r.shrink2(vec2(0.0, 8.0)).y_range(), Stroke::new(2.0, p.select_edge));
            }
            if grab.dragged() {
                let d = grab.drag_delta().x;
                let (target, d) = if c == 0 { (cells.get(n + 1).map(|c| c.0), -d) } else { (Some(c), d) };
                if let Some(t) = target {
                    self.widths[t] = (self.widths[t] + d).clamp(50.0, 900.0);
                }
            }
        }
        ui.painter().hline(area.x_range(), head.bottom(), Stroke::new(1.0, p.border));
        ui.allocate_rect(area, Sense::hover());
        out.inner
    }
}

/// Moves a selection with the arrow, Page, Home and End keys, skipping headings.
pub fn navigate(ui: &Ui, rows: usize, current: Option<usize>, is_row: impl Fn(usize) -> bool) -> Option<usize> {
    if rows == 0 || ui.ctx().egui_wants_keyboard_input() || Popup::is_any_open(ui.ctx()) {
        return None;
    }
    let (delta, end) = ui.input(|i| {
        let k = |k| i.key_pressed(k) && i.modifiers.is_none();
        let d = k(Key::ArrowDown) as i64 - k(Key::ArrowUp) as i64 + 12 * (k(Key::PageDown) as i64 - k(Key::PageUp) as i64);
        (d, if k(Key::Home) { Some(0) } else if k(Key::End) { Some(rows - 1) } else { None })
    });
    step(rows, current, delta, end, is_row)
}

fn step(rows: usize, current: Option<usize>, delta: i64, end: Option<usize>, is_row: impl Fn(usize) -> bool) -> Option<usize> {
    if delta == 0 && end.is_none() {
        return None;
    }
    let from = current.map(|c| c as i64).unwrap_or(if delta >= 0 { -1 } else { rows as i64 });
    let to = end.unwrap_or((from + delta).clamp(0, rows as i64 - 1) as usize);
    let down = end.map_or(delta > 0, |e| e == 0);
    let find = |down: bool| if down { (to..rows).find(|&i| is_row(i)) } else { (0..=to).rev().find(|&i| is_row(i)) };
    find(down).or_else(|| find(!down))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_skip_headings_and_stop_at_the_ends() {
        let row = |i: usize| i != 0 && i != 3;
        assert_eq!(step(6, None, 1, None, row), Some(1));
        assert_eq!(step(6, Some(2), 1, None, row), Some(4));
        assert_eq!(step(6, Some(4), -1, None, row), Some(2));
        assert_eq!(step(6, Some(1), -1, None, row), Some(1));
        assert_eq!(step(6, Some(5), 1, None, row), Some(5));
        assert_eq!(step(6, Some(5), 0, Some(0), row), Some(1));
        assert_eq!(step(6, Some(1), 0, None, row), None);
    }
}
