//! Live graphs: a list of devices on the left, the chosen one in detail on the right.

use super::*;
use crate::sys::gpu::Gpu;
use crate::sys::perf::{self, Cpu, Disk, History, Net};
use crate::ui::format::*;

#[derive(Default, Clone, Copy, PartialEq)]
enum Pick {
    #[default]
    Cpu,
    Memory,
    Disk(usize),
    Net(usize),
    Gpu(usize),
}

#[derive(Default)]
pub struct View {
    pick: Pick,
    per_core: bool,
    kernel: bool,
}

/// The next round number above the data, so the graph is neither flat nor jumpy.
fn ceiling(v: f32, floor: f32) -> f32 {
    let mut c = floor;
    while c < v * 1.05 {
        c *= 2.0;
    }
    c
}

fn net_max(n: &Net) -> f32 {
    ceiling(n.send.max().max(n.receive.max()), 100e3)
}

fn disk_name(d: &Disk) -> String {
    if d.letters.is_empty() { format!("Disk {}", d.index) } else { format!("Disk {} ({})", d.index, d.letters) }
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, s: &mut Shared) {
        let p = s.p;
        let snap = s.snap.clone();
        let f = &snap.perf;
        // a device can disappear while it is shown
        if match self.pick { Pick::Disk(i) => i >= f.disks.len(), Pick::Net(i) => i >= f.nets.len(), Pick::Gpu(i) => i >= f.gpus.len(), _ => false } {
            self.pick = Pick::Cpu;
        }
        toolbar(ui, &p, "Performance", |ui| {
            if tool(ui, &p, "\u{E9D9}", "Resource Monitor", true).clicked() {
                s.work(|| actions::open_target("resmon.exe"));
            }
            if self.pick == Pick::Cpu {
                separator(ui, &p);
                let mut k = self.kernel;
                ui.checkbox(&mut k, "Kernel time");
                self.kernel = k;
                ui.add_space(6.0);
                segmented(ui, &p, &mut self.per_core, &[(false, "Overall"), (true, "Per core")]);
            }
        });
        let area = ui.available_rect_before_wrap();
        let list_w = (area.width() * 0.3).clamp(170.0, 240.0);
        let list = Rect::from_min_size(area.min, vec2(list_w, area.height()));
        ui.painter().vline(list.right(), list.y_range(), Stroke::new(1.0, p.border));

        let mut left = ui.new_child(UiBuilder::new().id_salt("devices").max_rect(list.shrink(8.0)));
        ScrollArea::vertical().auto_shrink(false).show(&mut left, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let c = &f.cpu;
            self.card(ui, &p, Pick::Cpu, "CPU", &format!("{:.0}%  ·  {:.2} GHz", c.total.last(), c.mhz / 1000.0), &[(&c.total, p.cpu)], 100.0);
            let m = &f.memory;
            self.card(ui, &p, Pick::Memory, "Memory", &format!("{} of {}  ·  {:.0}%", bytes(m.in_use()), bytes(m.total), m.used.last()), &[(&m.used, p.memory)], 100.0);
            for (i, d) in f.disks.iter().enumerate() {
                self.card(ui, &p, Pick::Disk(i), &disk_name(d), &format!("{}  ·  {:.0}%", if d.facts.kind.is_empty() { "Disk" } else { d.facts.kind }, d.active.last()), &[(&d.active, p.disk)], 100.0);
            }
            for (i, n) in f.nets.iter().enumerate() {
                self.card(ui, &p, Pick::Net(i), &n.alias, &format!("↑ {}  ↓ {}", bit_rate(n.send.last() as f64), bit_rate(n.receive.last() as f64)), &[(&n.receive, p.net), (&n.send, p.net.gamma_multiply(0.55))], net_max(n));
            }
            for (i, g) in f.gpus.iter().enumerate() {
                let t = g.temperature.map(|t| format!("  ·  {t:.0} °C")).unwrap_or_default();
                self.card(ui, &p, Pick::Gpu(i), &format!("GPU {}", g.index), &format!("{:.0}%{t}", g.total.last()), &[(&g.total, p.gpu)], 100.0);
            }
        });

        let right = Rect::from_min_max(pos2(list.right() + 1.0, area.top()), area.max).shrink2(vec2(20.0, 14.0));
        let mut r = ui.new_child(UiBuilder::new().id_salt("device").max_rect(right).layout(Layout::top_down(Align::Min)));
        ScrollArea::vertical().id_salt("device").auto_shrink(false).show(&mut r, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            // leave room for the numbers under the graph
            let h = (right.height() - 250.0).clamp(150.0, 520.0);
            match self.pick {
                Pick::Cpu => self.cpu(ui, &p, &f.cpu, h),
                Pick::Memory => memory(ui, &p, &f.memory, h - 60.0),
                Pick::Disk(i) => disk(ui, &p, &f.disks[i], h),
                Pick::Net(i) => net(ui, &p, &f.nets[i], h),
                Pick::Gpu(i) => gpu(ui, &p, &f.gpus[i], h),
            }
        });
        ui.allocate_rect(area, Sense::hover());
    }

    #[allow(clippy::too_many_arguments)]
    fn card(&mut self, ui: &mut Ui, p: &Palette, pick: Pick, title: &str, value: &str, lines: &[(&History, Color32)], max: f32) {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, self.pick == pick, title));
        if resp.clicked() {
            self.pick = pick;
        }
        if self.pick == pick {
            ui.painter().rect(r, 9, p.select, Stroke::new(1.0, p.select_edge), StrokeKind::Inside);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r, 9, p.hover);
        }
        let g = Rect::from_min_size(r.min + vec2(9.0, 10.0), vec2(56.0, 38.0));
        ui.painter().rect_filled(g, 5, p.hover);
        let series: Vec<Series> = lines.iter().enumerate().map(|(i, l)| Series { history: l.0, color: l.1, filled: i == 0 }).collect();
        plot(ui.painter(), g.shrink(1.0), &series, max, 1.2);
        ui.painter().rect_stroke(g, 5, Stroke::new(1.0, p.border), StrokeKind::Inside);
        let t = Rect::from_min_max(pos2(g.right() + 10.0, r.top()), pos2(r.right() - 6.0, r.bottom()));
        text_at(ui.painter(), Rect::from_min_max(t.min + vec2(0.0, 9.0), pos2(t.right(), t.center().y + 1.0)), Align::Min, title, strong(13.0), p.text);
        text_at(ui.painter(), Rect::from_min_max(pos2(t.left(), t.center().y), t.max - vec2(0.0, 9.0)), Align::Min, value, small(), p.text2);
    }

    fn cpu(&self, ui: &mut Ui, p: &Palette, c: &Cpu, h: f32) {
        head(ui, p, "CPU", &c.facts.name);
        let r = space(ui, h);
        if self.per_core && !c.cores.is_empty() {
            let n = c.cores.len();
            let cols = columns(n, r.width() / r.height());
            let rows = n.div_ceil(cols);
            let gap = 5.0;
            let size = vec2((r.width() - gap * (cols - 1) as f32) / cols as f32, (r.height() - gap * (rows - 1) as f32) / rows as f32);
            for i in 0..n {
                let at = r.min + vec2((i % cols) as f32 * (size.x + gap), (i / cols) as f32 * (size.y + gap));
                let mut l = vec![Series { history: &c.cores[i], color: p.cpu, filled: true }];
                if self.kernel {
                    l.push(Series { history: &c.core_kernel[i], color: p.memory, filled: false });
                }
                graph(ui, p, Rect::from_min_size(at, size), &l, 100.0, |k| format!("CPU {i}: {:.0}%", c.cores[i].0[k]));
            }
        } else {
            let mut l = vec![Series { history: &c.total, color: p.cpu, filled: true }];
            if self.kernel {
                l.push(Series { history: &c.kernel, color: p.memory, filled: false });
            }
            graph(ui, p, r, &l, 100.0, |k| if self.kernel { format!("{:.0}%, kernel {:.0}%", c.total.0[k], c.kernel.0[k]) } else { format!("{:.0}%", c.total.0[k]) });
        }
        axis(ui, p);
        stats(ui, p, &[
            ("Load", format!("{:.0}%", c.total.last())),
            ("Speed", format!("{:.2} GHz", c.mhz / 1000.0)),
            ("Processes", c.processes.to_string()),
            ("Threads", c.threads.to_string()),
            ("Handles", c.handles.to_string()),
            ("Up time", uptime(c.uptime)),
        ]);
        let f = &c.facts;
        let cache = |i: usize| if f.cache[i] == 0 { String::new() } else { bytes(f.cache[i]) };
        facts(ui, p, &[
            ("Base speed", format!("{:.2} GHz", f.base_mhz as f32 / 1000.0)),
            ("Sockets", f.sockets.to_string()),
            ("Cores", f.cores.to_string()),
            ("Logical processors", f.logical.to_string()),
            ("Virtualization", if f.virtualization || f.hypervisor { "Enabled" } else { "Disabled" }.into()),
            ("L1 cache", cache(0)),
            ("L2 cache", cache(1)),
            ("L3 cache", cache(2)),
        ]);
    }
}

/// Columns that make the small graphs roughly 1.6 times as wide as tall.
fn columns(n: usize, aspect: f32) -> usize {
    (1..=n).min_by(|&a, &b| {
        let miss = |c: usize| {
            let rows = n.div_ceil(c);
            let shape = aspect * rows as f32 / c as f32;
            (shape / 1.6).ln().abs() + (c * rows - n) as f32 * 0.4
        };
        miss(a).total_cmp(&miss(b))
    }).unwrap_or(1)
}

fn memory(ui: &mut Ui, p: &Palette, m: &perf::Memory, h: f32) {
    head(ui, p, "Memory", &bytes(m.facts.installed.max(m.total)));
    let r = space(ui, h);
    graph(ui, p, r, &[Series { history: &m.used, color: p.memory, filled: true }], 100.0, |k| format!("{:.0}%  ·  {}", m.used.0[k], bytes((m.used.0[k] as f64 / 100.0 * m.total as f64) as u64)));
    axis(ui, p);
    // what the memory holds right now
    let bar = space(ui, 26.0);
    let parts = [
        ("In use", m.in_use().saturating_sub(m.modified), 0.75),
        ("Modified", m.modified, 0.5),
        ("Standby", m.cached.saturating_sub(m.modified), 0.24),
        ("Free", m.free, 0.05),
    ];
    let sum: u64 = parts.iter().map(|x| x.1).sum::<u64>().max(1);
    let mut x = bar.left();
    for (name, v, a) in parts {
        let w = bar.width() * (v as f64 / sum as f64) as f32;
        let r = Rect::from_min_size(pos2(x, bar.top()), vec2(w, bar.height()));
        ui.painter().rect_filled(r.shrink2(vec2(0.75, 0.0)), 4, p.memory.gamma_multiply(a));
        ui.interact(r, ui.scope_id().with(("part", name)), Sense::hover()).on_hover_text(format!("{name}: {}", bytes(v)));
        if w > 90.0 {
            let c = if a > 0.6 { if p.dark { Color32::from_rgb(24, 14, 44) } else { Color32::WHITE } } else { p.text };
            text_at(ui.painter(), r.shrink2(vec2(8.0, 0.0)), Align::Min, name, small(), c);
        }
        x += w;
    }
    stats(ui, p, &[
        ("In use", bytes(m.in_use())),
        ("Compressed", bytes(m.compressed)),
        ("Available", bytes(m.available)),
        ("Committed", format!("{} of {}", bytes(m.commit), bytes(m.commit_limit))),
        ("Cached", bytes(m.cached)),
    ]);
    let f = &m.facts;
    facts(ui, p, &[
        ("Speed", if f.speed == 0 { String::new() } else { format!("{} MT/s", f.speed) }),
        ("Slots used", if f.slots == 0 { String::new() } else { format!("{} of {}", f.used_slots, f.slots) }),
        ("Form factor", f.form.into()),
        ("Hardware reserved", bytes(f.installed.saturating_sub(m.total))),
        ("Paged pool", bytes(m.paged_pool)),
        ("Non-paged pool", bytes(m.nonpaged_pool)),
    ]);
}

fn disk(ui: &mut Ui, p: &Palette, d: &Disk, h: f32) {
    head(ui, p, &disk_name(d), &d.facts.model);
    caption(ui, p, "Active time", "100%");
    let r = space(ui, h * 0.55);
    graph(ui, p, r, &[Series { history: &d.active, color: p.disk, filled: true }], 100.0, |k| format!("{:.0}%", d.active.0[k]));
    let max = ceiling(d.read.max().max(d.write.max()), 1024.0 * 1024.0);
    ui.add_space(4.0);
    caption(ui, p, "Transfer rate", &byte_rate(max as f64));
    let r = space(ui, h * 0.35);
    graph(ui, p, r, &[Series { history: &d.read, color: p.disk, filled: true }, Series { history: &d.write, color: p.net, filled: false }], max, |k| {
        format!("Read {}\nWrite {}", byte_rate(d.read.0[k] as f64), byte_rate(d.write.0[k] as f64))
    });
    legend(ui, p, &[("Read", p.disk), ("Write", p.net)]);
    stats(ui, p, &[
        ("Active time", format!("{:.0}%", d.active.last())),
        ("Response time", format!("{:.1} ms", d.response_ms)),
        ("Read", byte_rate(d.read.last() as f64)),
        ("Write", byte_rate(d.write.last() as f64)),
    ]);
    facts(ui, p, &[("Capacity", bytes(d.facts.size)), ("Type", d.facts.kind.into())]);
}

fn net(ui: &mut Ui, p: &Palette, n: &Net, h: f32) {
    head(ui, p, &n.alias, &n.adapter);
    let max = net_max(n);
    caption(ui, p, "Throughput", &bit_rate(max as f64));
    let light = p.gpu;
    let r = space(ui, h);
    graph(ui, p, r, &[Series { history: &n.receive, color: p.net, filled: true }, Series { history: &n.send, color: light, filled: false }], max, |k| {
        format!("Receive {}\nSend {}", bit_rate(n.receive.0[k] as f64), bit_rate(n.send.0[k] as f64))
    });
    legend(ui, p, &[("Receive", p.net), ("Send", light)]);
    stats(ui, p, &[("Send", bit_rate(n.send.last() as f64)), ("Receive", bit_rate(n.receive.last() as f64))]);
    facts(ui, p, &[
        ("Connection type", if n.wifi { "Wi-Fi" } else { "Ethernet" }.into()),
        ("Link speed", bit_rate(n.link as f64)),
        ("IPv4 address", n.ipv4.clone()),
        ("IPv6 address", n.ipv6.clone()),
    ]);
}

fn gpu(ui: &mut Ui, p: &Palette, g: &Gpu, h: f32) {
    head(ui, p, &format!("GPU {}", g.index), &g.name);
    // the four engines worth watching: those with the most work lately
    let mut order: Vec<usize> = (0..g.engines.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse((g.engines[i].1.max() > 0.5) as u8), i));
    order.truncate(4);
    order.sort();
    let gap = 12.0;
    let w = (ui.available_width() - gap) / 2.0;
    for pair in order.chunks(2) {
        let r = space(ui, h * 0.3 + 18.0);
        for (n, &i) in pair.iter().enumerate() {
            let (name, hist) = &g.engines[i];
            let cell = Rect::from_min_size(pos2(r.left() + n as f32 * (w + gap), r.top()), vec2(w, r.height()));
            let top = Rect::from_min_size(cell.min, vec2(w, 18.0));
            text_at(ui.painter(), top, Align::Min, name, small(), p.text2);
            text_at(ui.painter(), top, Align::Max, &format!("{:.0}%", hist.last()), small(), p.text2);
            graph(ui, p, cell.with_min_y(top.bottom()), &[Series { history: hist, color: p.gpu, filled: true }], 100.0, |k| format!("{:.0}%", hist.0[k]));
        }
    }
    let (hist, total, name) = if g.dedicated_total > 256 << 20 { (&g.dedicated, g.dedicated_total, "Dedicated memory") } else { (&g.shared, g.shared_total, "Shared memory") };
    caption(ui, p, name, &bytes(total));
    let r = space(ui, h * 0.2);
    graph(ui, p, r, &[Series { history: hist, color: p.memory, filled: true }], total as f32, |k| bytes(hist.0[k] as u64));
    stats(ui, p, &[
        ("Load", format!("{:.0}%", g.total.last())),
        ("Dedicated memory", format!("{} of {}", bytes(g.dedicated.last() as u64), bytes(g.dedicated_total))),
        ("Shared memory", format!("{} of {}", bytes(g.shared.last() as u64), bytes(g.shared_total))),
        ("Temperature", g.temperature.map_or("—".into(), |t| format!("{t:.0} °C"))),
    ]);
    facts(ui, p, &[("Driver version", g.driver.clone())]);
}

fn head(ui: &mut Ui, p: &Palette, title: &str, model: &str) {
    let r = space(ui, 30.0);
    let w = text_at(ui.painter(), r, Align::Min, title, strong(20.0), p.text);
    text_at(ui.painter(), r.with_min_x(r.left() + w + 24.0), Align::Max, model, body(), p.text2);
}

fn space(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate_exact_size(vec2(ui.available_width(), h.max(20.0)), Sense::hover()).0
}

fn caption(ui: &mut Ui, p: &Palette, left: &str, right: &str) {
    let r = space(ui, 20.0);
    text_at(ui.painter(), r, Align::Min, left, small(), p.text2);
    text_at(ui.painter(), r, Align::Max, right, small(), p.text3);
}

fn axis(ui: &mut Ui, p: &Palette) {
    caption(ui, p, "60 samples", "Now");
}

fn legend(ui: &mut Ui, p: &Palette, items: &[(&str, Color32)]) {
    let r = space(ui, 20.0);
    let mut x = r.left();
    for (t, c) in items {
        ui.painter().hline(x..=x + 14.0, r.center().y, Stroke::new(2.0, *c));
        x += 20.0 + text_at(ui.painter(), r.with_min_x(x + 20.0), Align::Min, t, small(), p.text2) + 18.0;
    }
}

fn stats(ui: &mut Ui, p: &Palette, items: &[(&str, String)]) {
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(28.0, 10.0);
        for (k, v) in items {
            stat(ui, p, k, v);
        }
    });
    ui.add_space(8.0);
}

/// Label and value pairs in as many columns as fit.
fn facts(ui: &mut Ui, p: &Palette, items: &[(&str, String)]) {
    let items: Vec<_> = items.iter().filter(|i| !i.1.is_empty()).collect();
    let cols = ((ui.available_width() / 270.0) as usize).clamp(1, 3);
    let w = ui.available_width() / cols as f32;
    for line in items.chunks(cols) {
        let r = space(ui, 20.0);
        for (n, (k, v)) in line.iter().enumerate() {
            let c = Rect::from_min_size(pos2(r.left() + n as f32 * w, r.top()), vec2(w - 16.0, r.height()));
            text_at(ui.painter(), c, Align::Min, k, body(), p.text2);
            text_at(ui.painter(), c.with_min_x(c.left() + 128.0), Align::Min, v, body(), p.text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_ceilings_double_until_the_data_fits() {
        assert_eq!(ceiling(0.0, 100.0), 100.0);
        assert_eq!(ceiling(150.0, 100.0), 200.0);
        assert_eq!(ceiling(200.0, 100.0), 400.0);
    }

    #[test]
    fn core_grids_leave_few_gaps() {
        for n in [1, 4, 6, 8, 12, 16, 24, 32, 128] {
            let c = columns(n, 1.8);
            assert!(c >= 1 && c <= n && c * n.div_ceil(c) - n < c, "{n} {c}");
        }
        assert_eq!((columns(16, 1.6), columns(8, 2.0)), (4, 4));
    }
}
