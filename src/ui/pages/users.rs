use super::*;
use crate::ui::dialogs::Dialog;
use crate::ui::format::*;
use crate::ui::table::*;
use std::collections::HashSet;

const COLS: &[Col] = &[col("User", 260.0), col("Status", 140.0), num("CPU", 90.0), num("Memory", 100.0), num("I/O", 100.0), num("GPU", 80.0)];

pub struct View {
    table: Table,
    rows: Memo<(TableKey, HashSet<u32>), Vec<RowData>>,
    open: HashSet<u32>,
    selected: Option<Id_>,
}

#[derive(Clone, Copy, PartialEq)]
enum Id_ {
    Session(u32),
    Proc(ProcKey),
}

impl Default for View {
    fn default() -> Self {
        View { rows: Memo::default(), table: Table::new("users", COLS, 3, true), open: HashSet::new(), selected: None }
    }
}

#[derive(Default, Clone, Copy)]
struct Totals {
    count: usize,
    cpu: f32,
    memory: u64,
    io: f64,
    gpu: f32,
}

impl Totals {
    fn add(&mut self, p: &Proc) {
        self.count += 1;
        self.cpu += p.cpu;
        self.memory += p.memory;
        self.io += p.io_rate;
        self.gpu += p.gpu;
    }
}

enum RowData {
    Session(usize, Totals),
    Proc(usize),
}

enum Line<'a> {
    Session(&'a crate::sys::users::Session, Totals),
    Proc(&'a Proc),
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, s: &mut Shared) {
        let p = s.p;
        let snap = s.snap.clone();
        let key = (SnapId::of(&snap), s.search.clone(), self.table.sort, self.table.desc);
        let rows = self.rows.get((key, self.open.clone()), || {
            let mut lines = vec![];
            for (j, u) in snap.sessions.iter().enumerate() {
                let hit = s.matches(&[&u.user]);
                let expanded = self.open.contains(&u.id) || !hit;
                let mut totals = Totals::default();
                let mut list = vec![];
                for (i, x) in snap.procs.iter().enumerate().filter(|(_, x)| x.session == u.id && x.pid() != 0) {
                    totals.add(x);
                    if expanded && (hit || s.matches(&[&x.name, &x.info.image, &x.pid().to_string(), &x.info.company])) {
                        list.push(i);
                    }
                }
                if !hit && list.is_empty() { continue; }
                list.sort_by(|&i, &j| {
                    let (a, b) = (&snap.procs[i], &snap.procs[j]);
                    let o = match self.table.sort {
                        1 => b.status().cmp(a.status()),
                        2 => a.cpu.total_cmp(&b.cpu),
                        3 => a.memory.cmp(&b.memory),
                        4 => a.io_rate.total_cmp(&b.io_rate),
                        5 => a.gpu.total_cmp(&b.gpu),
                        _ => by_name(&a.name, &b.name),
                    }.then(a.pid().cmp(&b.pid()));
                    if self.table.desc { o.reverse() } else { o }
                });
                lines.push(RowData::Session(j, totals));
                lines.extend(list.into_iter().map(RowData::Proc));
            }
            lines
        });
        let lines: Vec<_> = rows.iter().map(|row| match *row {
            RowData::Session(i, totals) => Line::Session(&snap.sessions[i], totals),
            RowData::Proc(i) => Line::Proc(&snap.procs[i]),
        }).collect();
        let id = |l: &Line| match l {
            Line::Session(u, _) => Id_::Session(u.id),
            Line::Proc(x) => Id_::Proc(x.key),
        };
        let selected = self.selected.and_then(|k| lines.iter().position(|l| id(l) == k));
        toolbar(ui, &p, "Users", |ui| {
            let session = selected.and_then(|i| match &lines[i] { Line::Session(u, _) => Some((u.id, u.user.clone())), _ => None });
            let proc_ = selected.and_then(|i| match &lines[i] { Line::Proc(x) => Some((x.key, x.name.clone())), _ => None });
            if let Some((key, name)) = proc_ {
                if tool(ui, &p, glyph::END, "End task", true).clicked() {
                    crate::ui::dialogs::end(s, vec![key], name);
                }
                return;
            }
            if tool(ui, &p, glyph::SIGN_OUT, "Sign out", session.is_some()).clicked() && let Some((id, user)) = session.clone() {
                s.dialog = Some(Dialog::SignOut { id, user });
            }
            if tool(ui, &p, glyph::DISCONNECT, "Disconnect", session.is_some()).clicked() && let Some((id, user)) = session {
                s.dialog = Some(Dialog::Disconnect { id, user });
            }
        });
        let open = &self.open;
        let out = self.table.show(ui, &p, lines.len(), |_| String::new(), |_| true, selected, |row| {
            let (own, one) = match &lines[row.index] {
                Line::Session(_, v) => (*v, None),
                Line::Proc(x) => { let mut t = Totals::default(); t.add(x); (t, Some(*x)) },
            };
            for (c, r) in row.cells() {
                match (c, &lines[row.index]) {
                    (0, Line::Session(u, v)) => {
                        row.painter.text(pos2(r.left() + 14.0, r.center().y), Align2::CENTER_CENTER, if open.contains(&u.id) { glyph::DOWN } else { glyph::RIGHT }, icon(9.0), p.text2);
                        row.painter.text(pos2(r.left() + 36.0, r.center().y), Align2::CENTER_CENTER, "\u{E77B}", icon(15.0), p.accent);
                        let q = r.with_min_x(r.left() + 52.0);
                        let w = text_at(row.painter, q, Align::Min, &u.user, strong(13.0), p.text);
                        text_at(row.painter, q.with_min_x(q.left() + w + 7.0), Align::Min, &v.count.to_string(), small(), p.text3);
                    }
                    (0, Line::Proc(x)) => {
                        proc_icon(row, &p, r.left() + 50.0, s.icons.get(&x.info.path));
                        text_at(row.painter, r.with_min_x(r.left() + 74.0), Align::Min, &x.name, body(), p.text);
                    }
                    (1, Line::Session(u, _)) => row.text(r, false, u.state, p.text2),
                    (1, _) => super::processes::status(row, r, &p, one.unwrap()),
                    (2, _) => { let v: f32 = own.cpu; row.heat(r, &p, v / 100.0); row.text(r, true, &percent(v), p.text) }
                    (3, _) => { let v: u64 = own.memory; row.heat(r, &p, snap.memory_share(v)); row.text(r, true, &bytes(v), p.text) }
                    (4, _) => { let v: f64 = own.io; row.heat(r, &p, (v / 200e6) as f32); row.text(r, true, &byte_rate(v), p.text) }
                    _ => { let v = own.gpu.min(100.0); row.heat(r, &p, v / 100.0); row.text(r, true, &percent(v), p.text) }
                }
            }
        });
        if lines.is_empty() {
            empty(ui, &p, s, "Reading sessions…");
        }
        let mut flip = None;
        if let Some((i, x)) = out.clicked.or(out.secondary) {
            self.selected = Some(id(&lines[i]));
            if out.clicked.is_some() && x < 26.0 {
                flip = Some(i);
            }
        }
        if let Some((i, x)) = out.double && x >= 26.0 {
            flip = Some(i);
        }
        if let Some(Line::Session(u, _)) = flip.map(|i| &lines[i]) && !self.open.remove(&u.id) {
            self.open.insert(u.id);
        }
        if let Some(i) = navigate(ui, lines.len(), selected, |_| true) {
            self.selected = Some(id(&lines[i]));
            self.table.reveal(i);
        }
        if delete_pressed(ui, s) && let Some(Line::Proc(x)) = selected.map(|i| &lines[i]) {
            crate::ui::dialogs::end(s, vec![x.key], x.name.clone());
        }
        out.response.context_menu(|ui| {
            match self.selected.and_then(|k| lines.iter().find(|l| id(l) == k)) {
                Some(Line::Session(u, _)) => {
                    if ui.button("Disconnect").clicked() {
                        s.dialog = Some(Dialog::Disconnect { id: u.id, user: u.user.clone() });
                    }
                    if ui.button("Sign out").clicked() {
                        s.dialog = Some(Dialog::SignOut { id: u.id, user: u.user.clone() });
                    }
                }
                Some(Line::Proc(x)) => {
                    if ui.button("End task").clicked() {
                        crate::ui::dialogs::end(s, vec![x.key], x.name.clone());
                    }
                    process_menu(ui, s, x, None, None);
                }
                None => ui.close(),
            }
        });
    }
}
