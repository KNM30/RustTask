//! The background thread. It measures once per interval and hands the UI a finished snapshot, so
//! drawing never waits on Windows.

use super::gpu::GpuSampler;
use super::pdh::Pdh;
use super::perf::{Perf, PerfSampler};
use super::process::{Proc, Processes};
use super::services::{self, Service};
use super::users::{self, Session};
use super::{netmon, win};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Totals per program, collected while RustTask runs and kept between runs.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Usage {
    pub name: String,
    pub path: String,
    pub cpu_time: u64,
    pub io: u64,
    pub network: u64,
}

#[derive(Default)]
pub struct Snapshot {
    pub procs: Vec<Proc>,
    pub perf: Perf,
    pub services: Vec<Service>,
    pub sessions: Vec<Session>,
    pub usage: Vec<Usage>,
    /// Per-process network needs administrator rights.
    pub net_known: bool,
}

impl Snapshot {
    /// False for the very first snapshot, which has processes but no totals yet.
    pub fn measured(&self) -> bool {
        self.perf.memory.total > 0
    }

    /// Part of the PC's memory, 0 to 1; 0 while the total is unknown.
    pub fn memory_share(&self, bytes: u64) -> f32 {
        if self.measured() { bytes as f32 / self.perf.memory.total as f32 } else { 0.0 }
    }
}

pub struct Sampler {
    latest: Arc<Mutex<Arc<Snapshot>>>,
    /// Milliseconds between samples; 0 = paused.
    pub interval: Arc<AtomicU64>,
    minimized: Arc<AtomicBool>,
    wake: Sender<Msg>,
}

enum Msg {
    Refresh,
    ClearUsage,
    Quit(Sender<()>),
}

/// Minimized, only the history needs feeding, and that can wait longer.
const MINIMIZED_MS: u64 = 4000;

/// Milliseconds until the next sample; 0 = paused.
fn pause(interval: u64, minimized: bool) -> u64 {
    if minimized && interval != 0 { interval.max(MINIMIZED_MS) } else { interval }
}

fn usage_file() -> PathBuf {
    win::data_dir().join("history.tsv")
}

fn parse_usage(text: &str) -> HashMap<String, Usage> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let [path, name, cpu, io, net] = f[..] else { return None };
            let u = Usage { name: name.into(), path: path.into(), cpu_time: cpu.parse().ok()?, io: io.parse().ok()?, network: net.parse().ok()? };
            Some((path.to_lowercase(), u))
        })
        .collect()
}

/// Programs kept from earlier runs. Installers and updaters run once from a new folder each time and
/// would otherwise pile up.
const KEEP: usize = 500;

/// Forgets the programs that used the least processor time.
fn trim_usage(m: &mut HashMap<String, Usage>) {
    if m.len() > KEEP {
        let mut all: Vec<_> = std::mem::take(m).into_iter().collect();
        all.sort_by_key(|(_, u)| std::cmp::Reverse(u.cpu_time));
        all.truncate(KEEP);
        m.extend(all);
    }
}

fn format_usage(m: &HashMap<String, Usage>) -> String {
    m.values().map(|u| format!("{}\t{}\t{}\t{}\t{}\n", u.path, u.name.replace(['\t', '\n'], " "), u.cpu_time, u.io, u.network)).collect()
}

impl Sampler {
    pub fn start(ctx: egui::Context, interval_ms: u64) -> Self {
        let latest = Arc::new(Mutex::new(Arc::new(Snapshot::default())));
        let interval = Arc::new(AtomicU64::new(interval_ms));
        let minimized = Arc::new(AtomicBool::new(false));
        let (wake, inbox) = channel();
        let (l, i, m) = (latest.clone(), interval.clone(), minimized.clone());
        std::thread::spawn(move || {
            // Loading the performance counters is the slowest step of the start and up to Windows,
            // so the processes are shown first.
            let mut last = Instant::now();
            let mut procs = Processes::default();
            let list = procs.sample(0.0, 1);
            let mut usage = parse_usage(&std::fs::read_to_string(usage_file()).unwrap_or_default());
            trim_usage(&mut usage);
            *l.lock().unwrap() = Arc::new(Snapshot { procs: list, usage: usage.values().cloned().collect(), ..Default::default() });
            ctx.request_repaint();
            let pdh = Pdh::new();
            let mut perf = PerfSampler::new(&pdh);
            let mut gpu = GpuSampler::new(&pdh);
            let mut groups = HashMap::new();
            let (mut services, mut sessions) = (vec![], vec![]);
            let tracing = win::is_elevated() && netmon::start();
            let mut previous: HashMap<_, (u64, u64)> = HashMap::new();
            let (mut saved, mut slow) = (Instant::now(), None::<Instant>);
            let mut first = true;
            loop {
                let secs = last.elapsed().as_secs_f64();
                last = Instant::now();
                pdh.collect();
                perf.sample(secs);
                let on_gpu = gpu.sample();
                let cpus = perf.perf.cpu.facts.logical;
                let mut list = procs.sample(secs, cpus);
                let net = if tracing { netmon::take() } else { HashMap::new() };
                // These change rarely, so ask less often.
                if slow.is_none_or(|s| s.elapsed() > Duration::from_secs(3)) {
                    services = services::list(&mut groups);
                    sessions = users::sessions();
                    slow = Some(Instant::now());
                }
                let mut hosted: HashMap<u32, Vec<&Service>> = HashMap::new();
                services.iter().filter(|s| s.pid != 0).for_each(|s| hosted.entry(s.pid).or_default().push(s));
                let mut now = HashMap::with_capacity(list.len());
                for p in &mut list {
                    if let Some(g) = on_gpu.get(&p.pid()) {
                        (p.gpu, p.gpu_engine, p.gpu_memory) = (g.load, g.engine.clone(), g.memory);
                    }
                    let bytes = net.get(&p.pid()).copied().unwrap_or(0);
                    p.net_rate = tracing.then_some(bytes as f64 * 8.0 / secs.max(0.001));
                    if p.image.eq_ignore_ascii_case("svchost.exe") && let Some(s) = hosted.get(&p.pid()) {
                        p.name = if let [one] = s[..] { format!("Service Host: {}", one.display) } else { format!("Service Host: {} ({} services)", s[0].group, s.len()) };
                    }
                    if p.image == "Memory Compression" {
                        perf.perf.memory.compressed = p.working_set;
                    }
                    let (c0, i0) = previous.get(&p.key).copied().unwrap_or(if first { (p.cpu_time, p.io_bytes) } else { (0, 0) });
                    now.insert(p.key, (p.cpu_time, p.io_bytes));
                    let (c, i) = (p.cpu_time.saturating_sub(c0), p.io_bytes.saturating_sub(i0));
                    if !p.info.path.is_empty() && (c > 0 || i > 0 || bytes > 0) {
                        let u = usage.entry(p.info.path.to_lowercase()).or_insert_with(|| Usage { path: p.info.path.clone(), ..Default::default() });
                        u.name = p.info.description.clone();
                        (u.cpu_time, u.io, u.network) = (u.cpu_time + c, u.io + i, u.network + bytes);
                    }
                }
                previous = now;
                perf.perf.gpus = gpu.gpus.clone();
                *l.lock().unwrap() = Arc::new(Snapshot {
                    procs: list,
                    perf: perf.perf.clone(),
                    services: services.clone(),
                    sessions: sessions.clone(),
                    usage: usage.values().cloned().collect(),
                    net_known: tracing,
                });
                if !m.load(Relaxed) {
                    // With a delay egui draws one frame; a plain request draws two.
                    ctx.request_repaint_after(Duration::from_millis(1));
                }
                if saved.elapsed() > Duration::from_secs(120) {
                    _ = std::fs::write(usage_file(), format_usage(&usage));
                    saved = Instant::now();
                }
                // The first rates need a second reading; don't make people wait a full interval for it.
                let ms = if first { 250 } else { pause(i.load(Relaxed), m.load(Relaxed)) };
                first = false;
                let msg = if ms == 0 { inbox.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { inbox.recv_timeout(Duration::from_millis(ms).saturating_sub(last.elapsed())) };
                match msg {
                    Err(RecvTimeoutError::Timeout) => {}
                    Ok(Msg::Refresh) => slow = None,
                    Ok(Msg::ClearUsage) => usage.clear(),
                    Ok(Msg::Quit(done)) => {
                        _ = std::fs::write(usage_file(), format_usage(&usage));
                        netmon::stop();
                        _ = done.send(());
                        return;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Sampler { latest, interval, minimized, wake }
    }

    pub fn latest(&self) -> Arc<Snapshot> {
        self.latest.lock().unwrap().clone()
    }

    pub fn refresh(&self) {
        _ = self.wake.send(Msg::Refresh);
    }

    /// Slows sampling down while minimized, and catches up at once when the window comes back.
    pub fn set_minimized(&self, on: bool) {
        if self.minimized.swap(on, Relaxed) && !on && self.interval.load(Relaxed) != 0 {
            self.refresh();
        }
    }

    pub fn clear_usage(&self) {
        _ = self.wake.send(Msg::ClearUsage);
    }

    /// Saves the history and ends the trace session.
    pub fn quit(&self) {
        let (tx, rx) = channel();
        if self.wake.send(Msg::Quit(tx)).is_ok() {
            _ = rx.recv_timeout(Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimized_samples_slowly_but_stays_paused() {
        assert_eq!([500, 1000, 4000, 0].map(|i| pause(i, true)), [4000, 4000, 4000, 0]);
        assert_eq!([500, 1000, 4000, 0].map(|i| pause(i, false)), [500, 1000, 4000, 0]);
    }

    #[test]
    fn long_histories_lose_their_smallest_programs() {
        let mut m: HashMap<_, _> = (0..KEEP as u64 + 20).map(|n| (n.to_string(), Usage { cpu_time: n, ..Default::default() })).collect();
        trim_usage(&mut m);
        assert_eq!((m.len(), m.values().map(|u| u.cpu_time).min()), (KEEP, Some(20)));
        let before = m.clone();
        trim_usage(&mut m);
        assert_eq!(m, before);
    }

    #[test]
    fn usage_survives_a_restart_and_bad_lines() {
        let u = Usage { name: "A\tB".into(), path: r"C:\A.exe".into(), cpu_time: 5, io: 6, network: 7 };
        let text = format_usage(&HashMap::from([("k".to_string(), u.clone())])) + "garbage\n1\t2\n";
        let back = parse_usage(&text);
        assert_eq!(back.len(), 1);
        assert_eq!(back[r"c:\a.exe"], Usage { name: "A B".into(), ..u });
    }
}
