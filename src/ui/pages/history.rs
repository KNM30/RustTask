//! What each program has used since RustTask began counting.

use super::*;
use crate::ui::format::*;
use crate::ui::table::*;

const COLS: &[Col] = &[col("Name", 260.0), num("CPU time", 120.0), num("I/O", 120.0), num("Network", 120.0)];

pub struct View {
    table: Table,
    selected: Option<String>,
}

impl Default for View {
    fn default() -> Self {
        View { table: Table::new("history", COLS, 1, true), selected: None }
    }
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, s: &mut Shared) {
        let p = s.p;
        toolbar(ui, &p, "App history", |ui| {
            if tool(ui, &p, glyph::DELETE, "Delete history", true).clicked() {
                s.dialog = Some(crate::ui::dialogs::Dialog::ClearHistory);
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            ui.label(RichText::new("Totals per app, counted while RustTask is open.").color(p.text2));
        });
        ui.add_space(4.0);
        let snap = s.snap.clone();
        let mut rows: Vec<_> = snap.usage.iter().filter(|u| s.matches(&[&u.name, &u.path])).collect();
        rows.sort_by(|a, b| {
            let o = match self.table.sort {
                1 => a.cpu_time.cmp(&b.cpu_time),
                2 => a.io.cmp(&b.io),
                3 => a.network.cmp(&b.network),
                _ => by_name(&a.name, &b.name),
            }.then_with(|| b.path.cmp(&a.path));
            if self.table.desc { o.reverse() } else { o }
        });
        let max = |f: fn(&crate::sys::sampler::Usage) -> u64| snap.usage.iter().map(f).max().unwrap_or(1).max(1) as f32;
        let (cpu, io, net) = (max(|u| u.cpu_time), max(|u| u.io), max(|u| u.network));
        let tex: Vec<_> = rows.iter().map(|r| s.icons.get(&r.path)).collect();
        let selected = self.selected.as_ref().and_then(|k| rows.iter().position(|r| r.path == *k));
        let out = self.table.show(ui, &p, rows.len(), |_| String::new(), |_| true, selected, |row| {
            let u = rows[row.index];
            for (c, r) in row.cells() {
                match c {
                    0 => {
                        proc_icon(row, &p, r.left() + 10.0, tex[row.index]);
                        text_at(row.painter, r.with_min_x(r.left() + 34.0), Align::Min, &u.name, body(), p.text);
                    }
                    1 => { row.heat(r, &p, u.cpu_time as f32 / cpu * 0.6); row.text(r, true, &cpu_time(u.cpu_time), p.text) }
                    2 => { row.heat(r, &p, u.io as f32 / io * 0.6); row.text(r, true, &bytes(u.io), p.text) }
                    _ if u.network == 0 && !snap.net_known => row.text(r, true, "—", p.text3),
                    _ => { row.heat(r, &p, u.network as f32 / net * 0.6); row.text(r, true, &bytes(u.network), p.text) }
                }
            }
        });
        if rows.is_empty() {
            empty(ui, &p, s, "Nothing counted yet");
        }
        if let Some((i, _)) = out.clicked.or(out.secondary) {
            self.selected = Some(rows[i].path.clone());
        }
        if let Some(i) = navigate(ui, rows.len(), selected, |_| true) {
            self.selected = Some(rows[i].path.clone());
            self.table.reveal(i);
        }
        out.response.context_menu(|ui| {
            let Some(path) = self.selected.clone() else { return ui.close() };
            if ui.button("Open file location").clicked() {
                s.work(move || actions::show_in_explorer(&path));
            }
        });
    }
}
