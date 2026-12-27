//! The background thread. It measures once per interval and hands the UI a finished snapshot, so
//! drawing never waits on Windows.

use crate::settings::Page;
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
    pub services: Arc<Vec<Service>>,
    pub sessions: Arc<Vec<Session>>,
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
    page: Page,
}

enum Msg {
    Page(Page),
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

fn trim_inactive(usage: &mut HashMap<String, Usage>, protected: &std::collections::HashSet<String>) {
    let mut cold: Vec<_> = usage.iter().filter(|(path, _)| !protected.contains(*path))
        .map(|(path, u)| (u.cpu_time, path.clone())).collect();
    cold.sort_unstable();
    for (_, path) in cold.into_iter().take(usage.len().saturating_sub(KEEP)) {
        usage.remove(&path);
    }
}

fn host_names(rows: &[Service]) -> HashMap<u32, String> {
    let mut hosts = HashMap::new();
    for service in rows.iter().filter(|s| s.pid != 0) {
        hosts.entry(service.pid).or_insert((service, 0)).1 += 1;
    }
    hosts.into_iter().map(|(pid, (s, count))| {
        let name = if count == 1 { format!("Service Host: {}", s.display) } else { format!("Service Host: {} ({count} services)", s.group) };
        (pid, name)
    }).collect()
}

fn format_usage(m: &HashMap<String, Usage>) -> String {
    m.values().map(|u| format!("{}\t{}\t{}\t{}\t{}\n", u.path, u.name.replace(['\t', '\n'], " "), u.cpu_time, u.io, u.network)).collect()
}

#[derive(Debug, PartialEq)]
struct Plan {
    processes: bool,
    services: bool,
    sessions: bool,
    hardware: bool,
}

fn plan(page: Page, minimized: bool, paused: bool) -> Plan {
    // A manual refresh while paused must leave data available to every page.
    let full = paused || !minimized && matches!(page, Page::Processes | Page::Details | Page::Users);
    Plan {
        processes: full,
        services: full || !minimized && page == Page::Services,
        sessions: paused || !minimized && page == Page::Users,
        hardware: paused || !minimized && page == Page::Performance,
    }
}

impl Sampler {
    pub fn start(ctx: egui::Context, interval_ms: u64, page: Page) -> Self {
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
            let mut page = page;
            let list = procs.collect(0.0, 1, plan(page, false, interval_ms == 0).processes);
            let mut usage = parse_usage(&std::fs::read_to_string(usage_file()).unwrap_or_default());
            trim_usage(&mut usage);
            *l.lock().unwrap() = Arc::new(Snapshot { procs: list, usage: usage.values().cloned().collect(), ..Default::default() });
            ctx.request_repaint();
            // Overlap the first service configuration reads with PDH initialization.
            let mut preload = plan(page, false, interval_ms == 0).services.then(|| std::thread::spawn(|| {
                let mut cache = services::Cache::default();
                let rows = services::list(&mut cache);
                (cache, rows)
            }));
            let pdh = Pdh::new();
            let mut perf = PerfSampler::new(&pdh);
            let mut gpu = GpuSampler::new(&pdh);
            let mut cache = services::Cache::default();
            let (mut services, mut sessions) = (Arc::new(vec![]), Arc::new(vec![]));
            let mut hosted = HashMap::new();
            let tracing = win::is_elevated() && netmon::start();
            let mut net = HashMap::new();
            let mut recent = std::collections::HashSet::new();
            let (mut saved, mut slow) = (Instant::now(), None::<Instant>);
            let mut first = true;
            loop {
                let secs = last.elapsed().as_secs_f64();
                last = Instant::now();
                let minimized = m.load(Relaxed);
                let paused = i.load(Relaxed) == 0;
                let work = plan(page, minimized, paused);
                pdh.collect();
                perf.sample(secs);
                let on_gpu = gpu.sample(work.processes, work.hardware);
                let cpus = perf.perf.cpu.facts.logical;
                let mut list = procs.collect(secs, cpus, work.processes);
                if tracing { netmon::take(&mut net); }
                if slow.is_none_or(|s| s.elapsed() > Duration::from_secs(3)) {
                    if work.services {
                        let rows = if let Some(job) = preload.take() {
                            let (loaded, rows) = job.join().unwrap();
                            cache = loaded;
                            rows
                        } else {
                            services::list(&mut cache)
                        };
                        if *services != rows {
                            hosted = host_names(&rows);
                            services = Arc::new(rows);
                        }
                    }
                    if work.sessions { sessions = Arc::new(users::sessions()); }
                    slow = Some(Instant::now());
                }
                for p in &mut list {
                    if let Some(g) = on_gpu.get(&p.pid()) {
                        (p.gpu, p.gpu_engine, p.gpu_memory) = (g.load, g.engine.clone(), g.memory);
                    }
                    let bytes = net.get(&p.pid()).copied().unwrap_or(0);
                    p.net_rate = tracing.then_some(bytes as f64 * 8.0 / secs.max(0.001));
                    if work.processes && p.info.image.eq_ignore_ascii_case("svchost.exe") && let Some(name) = hosted.get(&p.pid()) {
                        p.name.clone_from(name);
                    }
                    if p.info.image == "Memory Compression" {
                        perf.perf.memory.compressed = p.working_set;
                    }
                    let (c, io) = if first { (0, 0) } else { p.delta };
                    let key = &p.info.usage_key;
                    if !key.is_empty() && (c > 0 || io > 0 || bytes > 0) {
                        if !recent.contains(key) { recent.insert(key.clone()); }
                        let u = match usage.get_mut(key) {
                            Some(u) => u,
                            None => usage.entry(key.clone()).or_insert_with(|| Usage { path: p.info.path.clone(), ..Default::default() }),
                        };
                        u.name.clone_from(&p.info.description);
                        (u.cpu_time, u.io, u.network) = (u.cpu_time + c, u.io + io, u.network + bytes);
                    }
                }
                if saved.elapsed() > Duration::from_secs(120) {
                    if usage.len() > KEEP {
                        recent.extend(list.iter().map(|p| p.info.usage_key.clone()));
                        trim_inactive(&mut usage, &recent);
                    }
                    recent.clear();
                    _ = std::fs::write(usage_file(), format_usage(&usage));
                    saved = Instant::now();
                }
                if !minimized || paused {
                    let mut metrics = perf.perf.clone();
                    metrics.gpus.clone_from(&gpu.gpus);
                    let snapshot = Arc::new(Snapshot {
                        procs: list,
                        perf: metrics,
                        services: services.clone(),
                        sessions: sessions.clone(),
                        usage: if paused || page == Page::History { usage.values().cloned().collect() } else { vec![] },
                        net_known: tracing,
                    });
                    // Drop the old snapshot outside the lock, even if the UI held Ctrl.
                    let old = std::mem::replace(&mut *l.lock().unwrap(), snapshot);
                    drop(old);
                }
                #[cfg(test)]
                if std::env::var_os("RUSTTASK_TIMINGS").is_some() {
                    println!("sample_us {}", last.elapsed().as_micros());
                }
                if !m.load(Relaxed) {
                    // With a delay egui draws one frame; a plain request draws two.
                    ctx.request_repaint_after(Duration::from_millis(1));
                }
                // The first rates need a second reading; don't make people wait a full interval for it.
                let ms = if first { 250 } else { pause(i.load(Relaxed), m.load(Relaxed)) };
                first = false;
                loop {
                    let msg = if ms == 0 { inbox.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { inbox.recv_timeout(Duration::from_millis(ms).saturating_sub(last.elapsed())) };
                    match msg {
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(Msg::Page(next)) => {
                            page = next;
                            // Settings and Startup can draw from any snapshot. Keep the current
                            // deadline instead of adding an extra graph point on navigation.
                            if i.load(Relaxed) == 0 || matches!(page, Page::Settings | Page::Startup) { continue; }
                            slow = None;
                        }
                        Ok(Msg::Refresh) => slow = None,
                        Ok(Msg::ClearUsage) => { usage.clear(); recent.clear(); }
                        Ok(Msg::Quit(done)) => {
                            _ = std::fs::write(usage_file(), format_usage(&usage));
                            if tracing { netmon::stop(); }
                            _ = done.send(());
                            return;
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    break;
                }
            }
        });
        Sampler { latest, interval, minimized, wake, page }
    }

    pub fn latest(&self) -> Arc<Snapshot> {
        self.latest.lock().unwrap().clone()
    }

    pub fn set_page(&mut self, page: Page) {
        if self.page != page {
            self.page = page;
            _ = self.wake.send(Msg::Page(page));
        }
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
    fn page_demand_and_pause() {
        let light = Plan { processes: false, services: false, sessions: false, hardware: false };
        for page in Page::ALL {
            assert_eq!(plan(page, true, false), light);
            assert_eq!(plan(page, false, true), Plan { processes: true, services: true, sessions: true, hardware: true });
        }
        assert_eq!(plan(Page::Settings, false, false), light);
        assert!(plan(Page::Users, false, false).sessions);
        assert!(plan(Page::Services, false, false).services);
        assert!(plan(Page::Performance, false, false).hardware);
    }

    #[test]
    fn recent_history_is_protected_during_trimming() {
        let mut usage = (0..KEEP + 2).map(|i| (i.to_string(), Usage { cpu_time: i as u64, ..Default::default() })).collect();
        trim_inactive(&mut usage, &["0".to_string()].into());
        assert_eq!(usage.len(), KEEP);
        assert!(usage.contains_key("0") && !usage.contains_key("1") && !usage.contains_key("2"));
    }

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
