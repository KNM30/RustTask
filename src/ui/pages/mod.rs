pub mod details;
pub mod history;
pub mod performance;
pub mod processes;
pub mod services;
pub mod settings;
pub mod startup;
pub mod users;

use super::app::Shared;
use super::theme::*;
use super::widgets::*;
use crate::settings::Page;
use crate::sys::actions;
use crate::sys::process::{Proc, ProcKey, tree};
use crate::sys::sampler::Snapshot;
use egui::*;
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::{Arc, Weak};

/// The last result, kept until what it was made from changes. Pages draw on every mouse move, the
/// data changes once per sample.
pub struct Memo<K, T>(Option<(K, Rc<T>)>);

impl<K, T> Default for Memo<K, T> {
    fn default() -> Self {
        Memo(None)
    }
}

impl<K: PartialEq, T> Memo<K, T> {
    #[cfg(test)]
    pub fn last(&self) -> Option<&T> {
        self.0.as_ref().map(|x| &*x.1)
    }

    pub fn get(&mut self, key: K, make: impl FnOnce() -> T) -> Rc<T> {
        match &self.0 {
            Some((k, v)) if *k == key => v.clone(),
            _ => {
                let v = Rc::new(make());
                self.0 = Some((key, v.clone()));
                v
            }
        }
    }
}

type TableKey<T = Snapshot> = (SnapId<T>, String, usize, bool);

/// Names a snapshot without keeping its processes and their handles alive.
pub struct SnapId<T = Snapshot>(Weak<T>);

impl<T> SnapId<T> {
    pub fn of(s: &Arc<T>) -> Self {
        SnapId(Arc::downgrade(s))
    }
}

impl<T> PartialEq for SnapId<T> {
    fn eq(&self, o: &Self) -> bool {
        self.0.ptr_eq(&o.0)
    }
}

/// Page title on the left, its actions on the right.
pub fn toolbar(ui: &mut Ui, p: &Palette, title: &str, actions: impl FnOnce(&mut Ui)) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    text_at(ui.painter(), r.shrink2(vec2(18.0, 0.0)), Align::Min, title, strong(16.0), p.text);
    let mut c = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(8.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
    c.spacing_mut().item_spacing.x = 2.0;
    actions(&mut c);
    ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, p.border));
    ui.spacing_mut().item_spacing.y = 0.0;
}

pub fn empty(ui: &Ui, p: &Palette, s: &Shared, nothing: &str) {
    let q = s.search.trim();
    let t = if q.is_empty() { nothing.to_string() } else { format!("No matches for “{q}”") };
    ui.painter().text(ui.max_rect().center(), Align2::CENTER_CENTER, t, body(), p.text2);
}

pub fn by_name(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
    } else {
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

/// Delete pressed while no text field has the focus.
pub fn delete_pressed(ui: &Ui, s: &Shared) -> bool {
    s.dialog.is_none() && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Delete))
}

pub fn proc_icon(row: &super::table::Row, p: &Palette, x: f32, tex: Option<TextureId>) {
    let r = Rect::from_center_size(pos2(x + 8.0, row.rect.center().y), Vec2::splat(16.0));
    match tex {
        Some(t) => _ = row.painter.image(t, r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE),
        None => _ = row.painter.text(r.center(), Align2::CENTER_CENTER, glyph::APP, icon(14.0), p.text3),
    }
}

/// The commands shared by Processes, Details and Users.
pub fn process_menu(ui: &mut Ui, s: &mut Shared, proc_: &Proc, details: Option<&mut details::View>, services: Option<&mut services::View>) {
    ui.set_min_width(210.0);
    let key = proc_.key;
    let name = proc_.name.clone();
    let path = proc_.info.path.clone();
    if let Some(w) = &proc_.window && ui.button("Switch to").clicked() {
        actions::switch_to(w.hwnd);
    }
    if ui.button("End process tree").clicked() {
        let keys = tree(&s.snap.procs, key);
        if keys.iter().any(|k| actions::is_critical(*k)) {
            s.dialog = Some(super::dialogs::Dialog::EndCritical { keys, name: name.clone() });
        } else {
            s.dialog = Some(super::dialogs::Dialog::EndTree { keys, name: name.clone() });
        }
    }
    let mut eco = proc_.efficiency;
    if ui.checkbox(&mut eco, "Efficiency mode").clicked() {
        s.work(move || actions::set_efficiency(&[key], eco));
        ui.close();
    }
    ui.separator();
    ui.menu_button("Set priority", |ui| {
        for (i, (label, _)) in actions::PRIORITIES.iter().enumerate() {
            if ui.radio(proc_.priority() == *label, *label).clicked() {
                s.work(move || actions::set_priority(key, i));
                ui.close();
            }
        }
    });
    if ui.button("Set affinity…").clicked() {
        match actions::affinity(key) {
            Ok((mask, system)) => s.dialog = Some(super::dialogs::Dialog::Affinity { key, name: name.clone(), mask, system }),
            Err(e) => s.report(Err(e)),
        }
    }
    if ui.button("Create memory dump").clicked() {
        let image = proc_.info.image.clone();
        s.work(move || actions::dump(key, &image));
    }
    ui.separator();
    if let Some(d) = details && ui.button("Go to details").clicked() {
        d.reveal(key);
        s.go = Some(Page::Details);
    }
    if let Some(v) = services {
        let hosted = s.snap.services.iter().find(|x| x.pid == key.pid && key.pid != 0).map(|x| x.name.clone());
        if let Some(n) = hosted && ui.button("Go to services").clicked() {
            v.reveal(&n);
            s.go = Some(Page::Services);
        }
    }
    let has = path.contains(":\\");
    if ui.add_enabled(has, Button::new("Open file location")).clicked() {
        let path = path.clone();
        s.work(move || actions::show_in_explorer(&path));
    }
    if ui.button("Search online").clicked() {
        let (i, n) = (proc_.info.image.clone(), proc_.info.description.clone());
        s.work(move || actions::search_online(&i, &n));
    }
    if ui.add_enabled(has, Button::new("Copy path")).clicked() {
        ui.ctx().copy_text(path.clone());
    }
    if ui.add_enabled(has, Button::new("Properties")).clicked() {
        let r = actions::properties(&path);
        s.report(r);
    }
}

/// End, efficiency mode and run: the buttons of the process pages.
pub fn process_tools(ui: &mut Ui, s: &mut Shared, selected: Option<(Vec<ProcKey>, String, bool)>, end_label: &str) {
    let p = s.p;
    let on = selected.is_some();
    if tool(ui, &p, glyph::END, end_label, on).on_hover_text("Delete").clicked() && let Some((k, n, _)) = selected.clone() {
        super::dialogs::end(s, k, n);
    }
    let eco = selected.as_ref().is_some_and(|x| x.2);
    if tool(ui, &p, glyph::LEAF, "Efficiency mode", on)
        .on_hover_text("Lowers priority and power use so other apps stay responsive")
        .clicked()
        && let Some((k, _, _)) = selected
    {
        s.work(move || actions::set_efficiency(&k, !eco));
    }
    separator(ui, &p);
    if tool(ui, &p, glyph::RUN, "Run new task", true).on_hover_text("Ctrl+N").clicked() {
        s.dialog = Some(super::dialogs::Dialog::run());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_and_unicode_order_like_lowercase_sort_keys() {
        let names = ["Host", "HOST", "host2", "1", "[x]", "\u{c9}diteur", "\u{130}", "\u{3a3}", "\u{39f}\u{3a3}"];
        for a in names {
            for b in names {
                assert_eq!(by_name(a, b), a.to_lowercase().cmp(&b.to_lowercase()));
            }
        }
    }

    #[test]
    fn a_memo_is_made_again_only_for_a_new_key() {
        let (a, b) = (Arc::new(Snapshot::default()), Arc::new(Snapshot::default()));
        let mut made = 0;
        let mut m = Memo::default();
        for (s, sort) in [(&a, 0), (&a, 0), (&b, 0), (&b, 1), (&b, 1)] {
            m.get((SnapId::of(s), sort), || made += 1);
        }
        assert_eq!(made, 3);
    }
}
