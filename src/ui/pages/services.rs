use super::*;
use crate::sys::services::{self as sc, Op, Service};
use crate::ui::table::*;

const COLS: &[Col] = &[col("Name", 190.0), col("Description", 250.0), num("PID", 70.0), col("Status", 110.0), col("Group", 180.0)];

pub struct View {
    table: Table,
    rows: Memo<TableKey<Vec<Service>>, Vec<usize>>,
    selected: Option<String>,
    reveal: bool,
}

impl Default for View {
    fn default() -> Self {
        View { rows: Memo::default(), table: Table::new("services", COLS, 0, false), selected: None, reveal: false }
    }
}

impl View {
    pub fn reveal(&mut self, name: &str) {
        self.selected = Some(name.into());
        self.reveal = true;
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Shared, details: &mut details::View) {
        let p = s.p;
        let snap = s.snap.clone();
        let indices = self.rows.get((SnapId::of(&snap.services), s.search.clone(), self.table.sort, self.table.desc), || {
            let mut rows: Vec<usize> = (0..snap.services.len()).filter(|&i| {
                let x = &snap.services[i];
                s.search.trim().is_empty() || s.matches(&[&x.name, &x.display, &x.group, &x.pid.to_string()])
            }).collect();
            rows.sort_by(|&i, &j| {
                let (a, b) = (&snap.services[i], &snap.services[j]);
                let o = match self.table.sort {
                    1 => by_name(&a.display, &b.display),
                    2 => a.pid.cmp(&b.pid),
                    3 => a.state.cmp(b.state),
                    4 => by_name(&a.group, &b.group),
                    _ => Ordering::Equal,
                }.then_with(|| by_name(&a.name, &b.name));
                if self.table.desc { o.reverse() } else { o }
            });
            rows
        });
        let at = |i: usize| &snap.services[indices[i]];
        let selected = self.selected.as_ref().and_then(|k| indices.iter().position(|&i| snap.services[i].name == *k));
        if std::mem::take(&mut self.reveal) {
            selected.into_iter().for_each(|i| self.table.reveal(i));
        }
        let act = |s: &mut Shared, name: &str, op: Op| {
            let name = name.to_string();
            s.work(move || sc::control(&name, op));
        };
        toolbar(ui, &p, "Services", |ui| {
            if tool(ui, &p, glyph::OPEN, "Open Services", true).clicked() {
                s.work(|| actions::open_target("services.msc"));
            }
            separator(ui, &p);
            let state = selected.map_or("", |i| at(i).state);
            for (g, label, op, on) in [
                (glyph::REFRESH, "Restart", Op::Restart, state == "Running"),
                (glyph::STOP, "Stop", Op::Stop, state == "Running"),
                (glyph::PLAY, "Start", Op::Start, state == "Stopped"),
            ] {
                if tool(ui, &p, g, label, on).clicked() && let Some(i) = selected {
                    act(s, &at(i).name, op);
                }
            }
        });
        let out = self.table.show(ui, &p, indices.len(), |_| String::new(), |_| true, selected, |row| {
            let x = at(row.index);
            for (c, r) in row.cells() {
                match c {
                    0 => row.text(r, false, &x.name, p.text),
                    1 => row.text(r, false, &x.display, p.text2),
                    2 if x.pid == 0 => {}
                    2 => row.text(r, true, &x.pid.to_string(), p.text2),
                    3 => {
                        let on = x.state == "Running";
                        row.painter.circle_filled(pos2(r.left() + 14.0, r.center().y), 3.5, if on { p.good } else { p.text3.gamma_multiply(0.6) });
                        row.text(r.with_min_x(r.left() + 14.0), false, x.state, if on { p.text } else { p.text2 });
                    }
                    _ => row.text(r, false, &x.group, p.text2),
                }
            }
        });
        if indices.is_empty() {
            empty(ui, &p, s, "Reading services…");
        }
        if let Some((i, _)) = out.clicked.or(out.secondary) {
            self.selected = Some(at(i).name.clone());
        }
        if let Some(i) = navigate(ui, indices.len(), selected, |_| true) {
            self.selected = Some(at(i).name.clone());
            self.table.reveal(i);
        }
        out.response.context_menu(|ui| {
            let Some(x) = self.selected.as_ref().and_then(|k| indices.iter().map(|&i| &snap.services[i]).find(|r| r.name == *k)) else { return ui.close() };
            ui.set_min_width(180.0);
            for (label, op, on) in [("Start", Op::Start, x.state == "Stopped"), ("Stop", Op::Stop, x.state == "Running"), ("Restart", Op::Restart, x.state == "Running")] {
                if ui.add_enabled(on, Button::new(label)).clicked() {
                    act(s, &x.name, op);
                }
            }
            ui.separator();
            if ui.add_enabled(x.pid != 0, Button::new("Go to details")).clicked() && let Some(q) = snap.procs.iter().find(|q| q.pid() == x.pid) {
                details.reveal(q.key);
                s.go = Some(Page::Details);
            }
            if ui.button("Search online").clicked() {
                let (n, d) = (x.name.clone(), x.display.clone());
                s.work(move || actions::search_online(&n, &d));
            }
        });
    }
}
