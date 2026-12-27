//! Every process on its own line, with everything Windows says about it.

use super::*;
use crate::ui::format::*;
use crate::ui::table::*;

const COLS: &[Col] = &[
    col("Name", 190.0), num("PID", 64.0), col("Status", 140.0), col("User", 110.0), num("CPU", 66.0), num("CPU time", 84.0), num("Memory", 88.0),
    num("Threads", 72.0), num("Handles", 74.0), col("Architecture", 92.0), col("Description", 220.0),
    hidden(num("Working set", 96.0)), hidden(num("Commit size", 96.0)), hidden(num("Session", 70.0)), hidden(num("Parent PID", 80.0)),
    hidden(col("Priority", 100.0)), hidden(col("Elevated", 76.0)), hidden(num("GPU", 66.0)), hidden(col("GPU engine", 150.0)),
    hidden(num("GPU memory", 96.0)), hidden(num("I/O total", 90.0)), hidden(col("Publisher", 180.0)), hidden(col("Command line", 360.0)), hidden(col("Path", 340.0)),
];

pub struct View {
    table: Table,
    selected: Option<ProcKey>,
    reveal: bool,
    /// Places in the snapshot's process list, for: snapshot, search, sorted column, descending
    rows: Memo<(SnapId, String, usize, bool), Vec<usize>>,
}

impl Default for View {
    fn default() -> Self {
        View { table: Table::new("details", COLS, 0, false), selected: None, reveal: false, rows: Memo::default() }
    }
}

fn order(c: usize, a: &Proc, b: &Proc) -> Ordering {
    match c {
        1 => a.pid().cmp(&b.pid()),
        2 => b.status().cmp(a.status()),
        3 => by_name(&a.info.user, &b.info.user),
        4 => a.cpu.total_cmp(&b.cpu),
        5 => a.cpu_time.cmp(&b.cpu_time),
        6 => a.memory.cmp(&b.memory),
        7 => a.threads.cmp(&b.threads),
        8 => a.handles.cmp(&b.handles),
        9 => a.info.arch.cmp(b.info.arch),
        10 => by_name(&a.name, &b.name),
        11 => a.working_set.cmp(&b.working_set),
        12 => a.commit.cmp(&b.commit),
        13 => a.session.cmp(&b.session),
        14 => a.parent.cmp(&b.parent),
        15 => a.base_priority.cmp(&b.base_priority),
        16 => a.info.elevated.cmp(&b.info.elevated),
        17 => a.gpu.total_cmp(&b.gpu),
        18 => a.gpu_engine.cmp(&b.gpu_engine),
        19 => a.gpu_memory.cmp(&b.gpu_memory),
        20 => a.io_bytes.cmp(&b.io_bytes),
        21 => by_name(&a.info.company, &b.info.company),
        22 => by_name(&a.info.command, &b.info.command),
        23 => by_name(&a.info.path, &b.info.path),
        _ => by_name(&a.info.image, &b.info.image),
    }
    .then(a.pid().cmp(&b.pid()))
}

impl View {
    #[cfg(test)]
    pub fn shown(&self) -> usize {
        self.rows.last().map_or(0, |r| r.len())
    }

    pub fn reveal(&mut self, key: ProcKey) {
        self.selected = Some(key);
        self.reveal = true;
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Shared, services: &mut services::View) {
        let snap = s.snap.clone();
        let p = s.p;
        let (sort, desc) = (self.table.sort, self.table.desc);
        let indices = self.rows.get((SnapId::of(&snap), s.search.clone(), sort, desc), || {
            let mut rows: Vec<usize> = (0..snap.procs.len()).filter(|&i| {
                let x = &snap.procs[i];
                s.search.trim().is_empty() || s.matches(&[&x.name, &x.info.image, &x.pid().to_string(), &x.info.company, &x.info.user])
            }).collect();
            rows.sort_by(|&a, &b| {
                let (a, b) = (&snap.procs[a], &snap.procs[b]);
                if desc { order(sort, b, a) } else { order(sort, a, b) }
            });
            rows
        });
        let at = |i: usize| &snap.procs[indices[i]];
        let find = |k: Option<ProcKey>| k.and_then(|k| indices.iter().position(|&i| snap.procs[i].key == k));
        let selected = find(self.selected);
        if self.reveal && !indices.is_empty() {
            self.reveal = false;
            selected.into_iter().for_each(|i| self.table.reveal(i));
        }
        toolbar(ui, &p, "Details", |ui| {
            let more = tool(ui, &p, glyph::COLUMNS, "Columns", true);
            Popup::menu(&more).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_min_width(180.0);
                ScrollArea::vertical().max_height(420.0).show(ui, |ui| self.table.column_menu(ui));
            });
            process_tools(ui, s, selected.map(|i| (vec![at(i).key], at(i).info.image.clone(), at(i).efficiency)), "End task");
        });
        let out = self.table.show(ui, &p, indices.len(), |_| String::new(), |_| true, selected, |row| {
            let x = at(row.index);
            for (c, r) in row.cells() {
                let n = |t: String| row.text(r, true, &t, p.text);
                let t = |t: &str| row.text(r, false, t, p.text2);
                match c {
                    0 => {
                        proc_icon(row, &p, r.left() + 10.0, s.icons.get(&x.info.path));
                        text_at(row.painter, r.with_min_x(r.left() + 34.0), Align::Min, &x.info.image, body(), p.text);
                    }
                    1 => n(x.pid().to_string()),
                    2 if x.status().is_empty() => t("Running"),
                    2 => super::processes::status(row, r, &p, x),
                    3 => t(if x.info.user.is_empty() { "—" } else { &x.info.user }),
                    4 => {
                        if x.pid() != 0 {
                            row.heat(r, &p, x.cpu / 100.0);
                        }
                        n(percent(x.cpu))
                    }
                    5 => n(cpu_time(x.cpu_time)),
                    6 => { row.heat(r, &p, snap.memory_share(x.memory) * 2.0); n(bytes(x.memory)) }
                    7 => n(x.threads.to_string()),
                    8 => n(x.handles.to_string()),
                    9 => t(x.info.arch),
                    10 => t(&x.name),
                    11 => n(bytes(x.working_set)),
                    12 => n(bytes(x.commit)),
                    13 => n(x.session.to_string()),
                    14 => n(x.parent.to_string()),
                    15 => t(x.priority()),
                    16 => t(match x.info.elevated { Some(true) => "Yes", Some(false) => "No", None => "—" }),
                    17 => { row.heat(r, &p, x.gpu / 100.0); n(percent(x.gpu)) }
                    18 => t(&x.gpu_engine),
                    19 => n(bytes(x.gpu_memory)),
                    20 => n(bytes(x.io_bytes)),
                    21 => t(&x.info.company),
                    22 => t(&x.info.command),
                    _ => t(&x.info.path),
                }
            }
        });
        if indices.is_empty() {
            empty(ui, &p, s, "Reading processes…");
        }
        if let Some((i, _)) = out.clicked.or(out.secondary) {
            self.selected = Some(at(i).key);
        } else if out.response.clicked() {
            self.selected = None;
        }
        if let Some(i) = navigate(ui, indices.len(), selected, |_| true) {
            self.selected = Some(at(i).key);
            self.table.reveal(i);
        }
        if delete_pressed(ui, s) && let Some(i) = selected {
            crate::ui::dialogs::end(s, vec![at(i).key], at(i).info.image.clone());
        }
        out.response.context_menu(|ui| {
            let Some(i) = find(self.selected) else { return ui.close() };
            if ui.button("End task").clicked() {
                crate::ui::dialogs::end(s, vec![at(i).key], at(i).info.image.clone());
            }
            process_menu(ui, s, at(i), None, Some(services));
        });
    }
}
