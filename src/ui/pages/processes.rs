//! Processes gathered into apps, background work and Windows.

use super::*;
use crate::ui::format::*;
use crate::ui::table::*;
use std::collections::{HashMap, HashSet};

const COLS: &[Col] = &[
    col("Name", 220.0), col("Status", 140.0), num("CPU", 78.0), num("Memory", 92.0), num("I/O", 92.0), num("Network", 92.0), num("GPU", 74.0),
    hidden(col("GPU engine", 150.0)), hidden(num("PID", 70.0)), hidden(col("Publisher", 170.0)), hidden(col("Process name", 150.0)),
    hidden(col("Command line", 320.0)),
];

pub struct View {
    table: Table,
    /// (process, is it the whole group?)
    selected: Option<(ProcKey, bool)>,
    open: HashSet<ProcKey>,
    list: Memo<ListKey, List>,
}

/// Snapshot, search, sorted column, descending, sections, open groups
type ListKey = (SnapId, String, usize, bool, bool, HashSet<ProcKey>);

/// What the table shows, in order. Numbers are places in the snapshot's process list or in `groups`.
struct List {
    groups: Vec<Group>,
    sums: HashMap<usize, Sum>,
    lines: Vec<Line>,
}

impl Default for View {
    fn default() -> Self {
        View { table: Table::new("processes", COLS, 0, false), selected: None, open: HashSet::new(), list: Memo::default() }
    }
}

#[derive(Debug, PartialEq)]
pub struct Group {
    pub root: usize,
    /// Root first.
    pub members: Vec<usize>,
    /// 0 apps, 1 background, 2 Windows
    pub section: usize,
}

const SECTIONS: [&str; 3] = ["Apps", "Background processes", "Windows processes"];

/// These start everything else, so being their child says nothing about belonging together.
fn launcher(image: &str) -> bool {
    ["explorer.exe", "services.exe", "svchost.exe", "wininit.exe", "winlogon.exe", "csrss.exe", "smss.exe", "system", "system idle process", "sihost.exe", "userinit.exe", "runtimebroker.exe", "taskhostw.exe", "dwm.exe", "lsass.exe"]
        .iter().any(|name| image.eq_ignore_ascii_case(name))
}

pub fn group(procs: &[Proc]) -> Vec<Group> {
    let by_pid: HashMap<u32, usize> = procs.iter().enumerate().map(|(i, p)| (p.pid(), i)).collect();
    let launchers: Vec<_> = procs.iter().map(|p| launcher(&p.info.image)).collect();
    let owner = |i: usize| -> Option<usize> {
        let c = &procs[i];
        let j = *by_pid.get(&c.parent)?;
        let p = &procs[j];
        // An older child means the parent's id was reused.
        if j == i || p.key.start > c.key.start || launchers[j] {
            return None;
        }
        // A window of its own makes it an app, unless it is another copy of the same program.
        (c.window.is_none() || (c.info.path == p.info.path && !c.info.path.is_empty())).then_some(j)
    };
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut roots = vec![None; procs.len()];
    let mut path = Vec::new();
    for i in (0..procs.len()).filter(|&i| procs[i].pid() != 0) {
        let mut root = i;
        while roots[root].is_none() {
            // Mark as visited before following the parent, even for malformed cycles.
            roots[root] = Some(root);
            path.push(root);
            let Some(j) = owner(root) else { break };
            root = j;
        }
        root = roots[root].unwrap();
        for m in path.drain(..) { roots[m] = Some(root); }
        groups.entry(root).or_default().push(i);
    }
    let windir = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into()).to_lowercase() + "\\";
    let mut out: Vec<Group> = groups
        .into_iter()
        .map(|(root, mut members)| {
            members.sort_by(|&a, &b| (a != root).cmp(&(b != root))
                .then_with(|| by_name(&procs[a].name, &procs[b].name))
                .then_with(|| procs[a].pid().cmp(&procs[b].pid())));
            let path = &procs[root].info.path;
            let section = if members.iter().any(|&m| procs[m].window.is_some()) { 0 } else if path.is_empty() || path.to_lowercase().starts_with(&windir) { 2 } else { 1 };
            Group { root, members, section }
        })
        .collect();
    out.sort_by_key(|g| procs[g.root].pid());
    out
}

#[derive(Default, Clone)]
struct Sum {
    cpu: f32,
    memory: u64,
    io: f64,
    net: f64,
    gpu: f32,
    engine: String,
}

fn sum<'a>(it: impl Iterator<Item = &'a Proc>) -> Sum {
    let mut s = Sum::default();
    let mut top = 0.0;
    for p in it {
        s.cpu += p.cpu;
        s.memory += p.memory;
        s.io += p.io_rate;
        s.net += p.net_rate.unwrap_or(0.0);
        s.gpu += p.gpu;
        if p.gpu > top {
            top = p.gpu;
            s.engine = p.gpu_engine.clone();
        }
    }
    s.gpu = s.gpu.min(100.0);
    s
}

fn order(c: usize, a: (&Proc, &Sum), b: (&Proc, &Sum)) -> Ordering {
    let ((p, s), (q, t)) = (a, b);
    match c {
        1 => q.status().cmp(p.status()),
        2 => s.cpu.total_cmp(&t.cpu),
        3 => s.memory.cmp(&t.memory),
        4 => s.io.total_cmp(&t.io),
        5 => s.net.total_cmp(&t.net),
        6 => s.gpu.total_cmp(&t.gpu),
        7 => s.engine.cmp(&t.engine),
        8 => p.pid().cmp(&q.pid()),
        9 => by_name(&p.info.company, &q.info.company),
        10 => by_name(&p.info.image, &q.info.image),
        11 => by_name(&p.info.command, &q.info.command),
        _ => Ordering::Equal,
    }
    .then_with(|| if c == 0 { by_name(&p.name, &q.name) } else { by_name(&q.name, &p.name) })
}

enum Line {
    Section(usize, usize),
    Group(usize),
    Member(usize),
}

impl View {
    #[cfg(test)]
    pub fn shown(&self) -> usize {
        self.list.last().map_or(0, |l| l.lines.len())
    }

    fn list(&self, s: &Shared) -> List {
        let snap = &s.snap;
        let groups = group(&snap.procs);
        let mut order_: Vec<(usize, Sum)> = groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.members.iter().any(|&m| {
                let x = &snap.procs[m];
                s.search.trim().is_empty() || s.matches(&[&x.name, &x.info.image, &x.pid().to_string(), &x.info.company, x.window.as_ref().map_or("", |w| &w.title)])
            }))
            .map(|(i, g)| (i, sum(g.members.iter().map(|&m| &snap.procs[m]))))
            .collect();
        order_.sort_by(|a, b| {
            let (g, h) = (&groups[a.0], &groups[b.0]);
            let sections = if s.settings.group { g.section.cmp(&h.section) } else { Ordering::Equal };
            if !sections.is_eq() { return sections; }
            let o = order(self.table.sort, (&snap.procs[g.root], &a.1), (&snap.procs[h.root], &b.1));
            if self.table.desc { o.reverse() } else { o }
        });
        let sums: HashMap<usize, Sum> = order_.iter().cloned().collect();
        let mut lines = vec![];
        let mut section = usize::MAX;
        for (i, _) in &order_ {
            let g = &groups[*i];
            if s.settings.group && g.section != section {
                section = g.section;
                lines.push(Line::Section(section, order_.iter().filter(|(j, _)| groups[*j].section == section).count()));
            }
            lines.push(Line::Group(*i));
            if g.members.len() > 1 && self.open.contains(&snap.procs[g.root].key) {
                lines.extend(g.members.iter().map(|&m| Line::Member(m)));
            }
        }
        List { groups, sums, lines }
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Shared, details: &mut details::View, services: &mut services::View) {
        let snap = s.snap.clone();
        let p = s.p;
        let key = (SnapId::of(&snap), s.search.clone(), self.table.sort, self.table.desc, s.settings.group, self.open.clone());
        let mut memo = std::mem::take(&mut self.list);
        let list = memo.get(key, || self.list(s));
        self.list = memo;
        let List { groups, sums, lines } = &*list;
        let id_of = |l: &Line| match l {
            Line::Section(..) => None,
            Line::Group(g) => Some((snap.procs[groups[*g].root].key, true)),
            Line::Member(m) => Some((snap.procs[*m].key, false)),
        };
        let is_row = |i: usize| id_of(&lines[i]).is_some();
        let selected = self.selected.and_then(|sel| lines.iter().position(|l| id_of(l) == Some(sel)));
        let targets = |i: usize| -> Option<(Vec<ProcKey>, String, bool)> {
            match &lines[i] {
                Line::Section(..) => None,
                Line::Group(g) => {
                    let g = &groups[*g];
                    let r = &snap.procs[g.root];
                    Some((g.members.iter().map(|&m| snap.procs[m].key).collect(), r.name.clone(), r.efficiency))
                }
                Line::Member(m) => Some((vec![snap.procs[*m].key], snap.procs[*m].name.clone(), snap.procs[*m].efficiency)),
            }
        };

        toolbar(ui, &p, "Processes", |ui| {
            let sel = selected.and_then(targets);
            let explorer = sel.as_ref().filter(|_| selected.is_some_and(|i| match &lines[i] {
                Line::Group(g) => snap.procs[groups[*g].root].info.image.eq_ignore_ascii_case("explorer.exe"),
                _ => false,
            })).map(|x| x.0.clone());
            if let Some(keys) = explorer && tool(ui, &p, glyph::REFRESH, "Restart", true).clicked() {
                s.work(move || actions::restart_explorer(&keys));
            }
            process_tools(ui, s, sel, "End task");
        });

        let perf = &snap.perf;
        let total = |c: usize| match c {
            2..=6 if !snap.measured() => "—".into(),
            2 => format!("{:.0}%", perf.cpu.total.last()),
            3 => format!("{:.0}%", perf.memory.used.last()),
            4 => byte_rate(snap.procs.iter().map(|p| p.io_rate).sum()),
            5 => bit_rate(perf.nets.iter().map(|n| (n.send.last() + n.receive.last()) as f64).sum()),
            6 => format!("{:.0}%", perf.gpus.iter().map(|g| g.total.last()).fold(0.0, f32::max)),
            _ => String::new(),
        };
        let open = &self.open;
        let out = self.table.show(ui, &p, lines.len(), total, is_row, selected, |row| {
            let (proc_, sums_, group) = match &lines[row.index] {
                Line::Section(n, count) => {
                    let r = row.rect.shrink2(vec2(10.0, 0.0));
                    let w = text_at(row.painter, r, Align::Min, SECTIONS[*n], strong(13.0), p.text);
                    text_at(row.painter, r.with_min_x(r.left() + w + 8.0), Align::Min, &count.to_string(), small(), p.text3);
                    return;
                }
                Line::Group(g) => (&snap.procs[groups[*g].root], sums[g].clone(), Some(&groups[*g])),
                Line::Member(m) => (&snap.procs[*m], sum(std::iter::once(&snap.procs[*m])), None),
            };
            for (c, r) in row.cells() {
                match c {
                    0 => {
                        let mut x = r.left() + 8.0;
                        if group.is_some_and(|g| g.members.len() > 1) {
                            let g = if open.contains(&proc_.key) { glyph::DOWN } else { glyph::RIGHT };
                            row.painter.text(pos2(x + 6.0, r.center().y), Align2::CENTER_CENTER, g, icon(9.0), p.text2);
                        }
                        x += if group.is_some() { 20.0 } else { 42.0 };
                        proc_icon(row, &p, x, s.icons.get(&proc_.info.path));
                        let r = r.with_min_x(x + 24.0);
                        let title = proc_.window.as_ref().filter(|_| group.is_none_or(|g| g.members.len() == 1)).map(|w| w.title.as_str()).filter(|t| !t.is_empty() && *t != proc_.name);
                        let mut w = text_at(row.painter, r, Align::Min, &proc_.name, body(), p.text);
                        if let Some(g) = group.filter(|g| g.members.len() > 1) {
                            w += 7.0 + text_at(row.painter, r.with_min_x(r.left() + w + 7.0), Align::Min, &g.members.len().to_string(), small(), p.text3);
                        }
                        if let Some(t) = title && r.width() - w > 60.0 {
                            text_at(row.painter, Rect::from_min_max(pos2(r.left() + w + 10.0, r.top()), pos2(r.right() - 10.0, r.bottom())), Align::Min, t, small(), p.text3);
                        }
                    }
                    1 => status(row, r, &p, proc_),
                    2 => { row.heat(r, &p, sums_.cpu / 100.0); row.text(r, true, &percent(sums_.cpu), p.text) }
                    3 => { row.heat(r, &p, snap.memory_share(sums_.memory) * 2.0); row.text(r, true, &bytes(sums_.memory), p.text) }
                    4 => { row.heat(r, &p, (sums_.io / 200e6) as f32); row.text(r, true, &byte_rate(sums_.io), p.text) }
                    5 if !snap.net_known => row.text(r, true, "—", p.text3),
                    5 => { row.heat(r, &p, (sums_.net / 100e6) as f32); row.text(r, true, &bit_rate(sums_.net), p.text) }
                    6 => { row.heat(r, &p, sums_.gpu / 100.0); row.text(r, true, &percent(sums_.gpu), p.text) }
                    7 => row.text(r, false, &sums_.engine, p.text2),
                    8 => row.text(r, true, &proc_.pid().to_string(), p.text2),
                    9 => row.text(r, false, &proc_.info.company, p.text2),
                    10 => row.text(r, false, &proc_.info.image, p.text2),
                    _ => row.text(r, false, &proc_.info.command, p.text2),
                }
            }
        });
        if lines.is_empty() {
            empty(ui, &p, s, "Reading processes…");
        }

        let mut flip = None;
        if let Some((i, x)) = out.clicked.or(out.secondary) {
            self.selected = id_of(&lines[i]);
            if out.clicked.is_some() && x < 26.0 {
                flip = Some(i);
            }
        } else if out.response.clicked() {
            self.selected = None;
        }
        if let Some((i, x)) = out.double && x >= 26.0 {
            flip = Some(i);
        }
        if let Some(i) = navigate(ui, lines.len(), selected, is_row) {
            self.selected = id_of(&lines[i]);
            self.table.reveal(i);
        }
        if let Some(i) = selected && !ui.ctx().egui_wants_keyboard_input() {
            let key = self.selected.map(|x| x.0).unwrap_or_default();
            let (left, right) = ui.input(|i| (i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
            if (left && self.open.contains(&key)) || (right && !self.open.contains(&key)) {
                flip = Some(i);
            }
        }
        if let Some(Line::Group(g)) = flip.map(|i| &lines[i]) && groups[*g].members.len() > 1 {
            let k = snap.procs[groups[*g].root].key;
            if !self.open.remove(&k) {
                self.open.insert(k);
            }
        }
        if delete_pressed(ui, s) && let Some((k, n, _)) = selected.and_then(targets) {
            crate::ui::dialogs::end(s, k, n);
        }
        if let Some((i, 5)) = out.hovered && !snap.net_known && is_row(i) {
            out.response.clone().on_hover_text_at_pointer("Run as administrator to see network use per process");
        }
        out.response.context_menu(|ui| {
            let Some(i) = self.selected.and_then(|sel| lines.iter().position(|l| id_of(l) == Some(sel))) else { return ui.close() };
            if ui.button("End task").clicked() && let Some((k, n, _)) = targets(i) {
                crate::ui::dialogs::end(s, k, n);
            }
            let m = match &lines[i] { Line::Group(g) => groups[*g].root, Line::Member(m) => *m, _ => return };
            process_menu(ui, s, &snap.procs[m], Some(details), Some(services));
        });
        self.open.retain(|k| snap.procs.iter().any(|p| p.key == *k));
    }
}

pub fn status(row: &Row, r: Rect, p: &Palette, x: &Proc) {
    let (g, c) = match x.status() {
        "" => return,
        "Efficiency mode" => (glyph::LEAF, p.good),
        "Suspended" => (glyph::PAUSE, p.text3),
        _ => ("\u{E7BA}", p.danger),
    };
    row.painter.text(pos2(r.left() + 16.0, r.center().y), Align2::CENTER_CENTER, g, icon(12.0), c);
    row.text(r.with_min_x(r.left() + 18.0), false, x.status(), p.text2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::process::{Window, tests::fake};

    #[test]
    fn grouping_resolves_deep_chains_and_equal_time_cycles() {
        let mut list: Vec<_> = (1..=500).rev().map(|pid| fake(pid, pid - 1, pid as i64, "helper.exe")).collect();
        let groups = group(&list);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].members.len(), 500);
        assert_eq!(list[groups[0].root].pid(), 1);
        list = vec![fake(1, 2, 1, "a"), fake(2, 1, 1, "b")];
        assert_eq!(group(&list)[0].members.len(), 2);
    }

    #[test]
    fn helpers_join_their_app_and_apps_stand_alone() {
        let w = |mut p: Proc| {
            p.window = Some(Window { hwnd: 1, title: "t".into(), hung: false });
            p
        };
        let mut sys = fake(9, 1, 5, "thing.exe");
        sys.info = std::sync::Arc::new(crate::sys::process::ProcInfo { path: std::env::var("SystemRoot").unwrap() + r"\thing.exe", ..Default::default() });
        let procs = vec![
            fake(1, 0, 1, "explorer.exe"),
            w(fake(2, 1, 10, "browser.exe")),
            fake(3, 2, 11, "browser.exe"),
            fake(4, 3, 12, "crash.exe"),
            w(fake(5, 2, 13, "editor.exe")),
            fake(6, 1, 14, "updater.exe"),
            fake(7, 2, 3, "older.exe"),
            sys,
        ];
        let g = group(&procs);
        let find = |i: usize| g.iter().find(|g| g.root == i).unwrap();
        assert_eq!((find(1).members.clone(), find(1).section), (vec![1, 2, 3], 0));
        assert_eq!((find(4).members.len(), find(4).section), (1, 0));
        assert_eq!(find(5).section, 1);
        assert_eq!(find(6).members, [6], "a child older than its parent is not a child");
        assert_eq!(find(7).section, 2);
        assert_eq!(g.iter().map(|g| g.members.len()).sum::<usize>(), procs.len());
    }
}
