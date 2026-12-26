use super::*;
use crate::sys::startup::{self, Entry};
use crate::ui::table::*;
use std::sync::mpsc::{Receiver, channel};

const COLS: &[Col] = &[col("Name", 230.0), col("Publisher", 190.0), col("Status", 110.0), col("Source", 180.0), hidden(col("Command", 380.0))];

pub struct View {
    table: Table,
    entries: Option<Vec<Entry>>,
    loading: Option<Receiver<Vec<Entry>>>,
    selected: Option<String>,
}

impl Default for View {
    fn default() -> Self {
        View { table: Table::new("startup", COLS, 0, false), entries: None, loading: None, selected: None }
    }
}

fn id(e: &Entry) -> String {
    format!("{}|{}|{}", e.source, e.command, e.name)
}

impl View {
    pub fn reload(&mut self) {
        self.entries = None;
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Shared) {
        let p = s.p;
        if let Some(rx) = &self.loading {
            if let Ok(e) = rx.try_recv() {
                self.entries = Some(e);
                self.loading = None;
            }
        } else if self.entries.is_none() {
            let (tx, rx) = channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                _ = tx.send(startup::list());
                ctx.request_repaint();
            });
            self.loading = Some(rx);
        }
        let ready = self.entries.is_some();
        let all = self.entries.clone().unwrap_or_default();
        let mut rows: Vec<&Entry> = all.iter().filter(|e| s.matches(&[&e.name, &e.publisher, &e.command])).collect();
        rows.sort_by(|a, b| {
            let o = match self.table.sort {
                1 => by_name(&a.publisher, &b.publisher),
                2 => b.enabled.cmp(&a.enabled),
                3 => a.source.cmp(b.source),
                4 => by_name(&a.command, &b.command),
                _ => Ordering::Equal,
            }.then_with(|| by_name(&a.name, &b.name));
            if self.table.desc { o.reverse() } else { o }
        });
        let selected = self.selected.as_ref().and_then(|k| rows.iter().position(|r| id(r) == *k));
        let mut switch: Option<Entry> = None;
        toolbar(ui, &p, "Startup apps", |ui| {
            let on = selected.is_some_and(|i| rows[i].enabled);
            let (g, t) = if on { (glyph::PAUSE, "Disable") } else { (glyph::PLAY, "Enable") };
            if tool(ui, &p, g, t, selected.is_some()).clicked() {
                switch = selected.map(|i| rows[i].clone());
            }
        });
        let tex: Vec<_> = rows.iter().map(|r| s.icons.get(&r.path)).collect();
        let out = self.table.show(ui, &p, rows.len(), |_| String::new(), |_| true, selected, |row| {
            let e = rows[row.index];
            for (c, r) in row.cells() {
                match c {
                    0 => {
                        proc_icon(row, &p, r.left() + 10.0, tex[row.index]);
                        text_at(row.painter, r.with_min_x(r.left() + 34.0), Align::Min, &e.name, body(), if e.enabled { p.text } else { p.text2 });
                    }
                    1 => row.text(r, false, if e.publisher.is_empty() { "—" } else { &e.publisher }, p.text2),
                    2 => {
                        row.painter.circle_filled(pos2(r.left() + 14.0, r.center().y), 3.5, if e.enabled { p.good } else { p.text3.gamma_multiply(0.6) });
                        row.text(r.with_min_x(r.left() + 14.0), false, if e.enabled { "Enabled" } else { "Disabled" }, if e.enabled { p.text } else { p.text2 });
                    }
                    3 => row.text(r, false, e.source, p.text2),
                    _ => row.text(r, false, &e.command, p.text2),
                }
            }
        });
        if rows.is_empty() {
            empty(ui, &p, s, if ready { "Nothing starts with Windows" } else { "Looking for startup apps…" });
        }
        if let Some((i, _)) = out.clicked.or(out.secondary) {
            self.selected = Some(id(rows[i]));
        }
        if let Some(i) = navigate(ui, rows.len(), selected, |_| true) {
            self.selected = Some(id(rows[i]));
            self.table.reveal(i);
        }
        out.response.context_menu(|ui| {
            let Some(e) = self.selected.as_ref().and_then(|k| rows.iter().find(|r| id(r) == *k)) else { return ui.close() };
            ui.set_min_width(180.0);
            if ui.button(if e.enabled { "Disable" } else { "Enable" }).clicked() {
                switch = Some((*e).clone());
            }
            ui.separator();
            let has = e.path.contains(":\\");
            if ui.add_enabled(has, Button::new("Open file location")).clicked() {
                let path = e.path.clone();
                s.work(move || actions::show_in_explorer(&path));
            }
            if ui.button("Copy command").clicked() {
                ui.ctx().copy_text(e.command.clone());
            }
            if ui.add_enabled(has, Button::new("Properties")).clicked() {
                let r = actions::properties(&e.path);
                s.report(r);
            }
        });
        if let Some(e) = switch {
            let r = startup::set_enabled(&e, !e.enabled);
            if r.is_ok() && let Some(x) = self.entries.iter_mut().flatten().find(|x| id(x) == id(&e)) {
                x.enabled = !e.enabled;
            }
            s.report(r);
        }
    }
}
