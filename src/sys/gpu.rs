//! GPU load comes from the "GPU Engine" counters, whose instance names carry process, adapter and engine:
//! `pid_1234_luid_0x00000000_0x0000D3B2_phys_0_eng_0_engtype_3D`.

use super::pdh::*;
use super::perf::History;
use std::collections::HashMap;
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

#[derive(Clone, Default)]
pub struct Gpu {
    luid: u64,
    pub index: usize,
    pub name: String,
    pub driver: String,
    pub total: History,
    /// Busiest first; the list is fixed after an engine was first seen.
    pub engines: Vec<(String, History)>,
    pub dedicated: History,
    pub dedicated_total: u64,
    pub shared: History,
    pub shared_total: u64,
    pub temperature: Option<f32>,
}

#[derive(Default, Clone)]
pub struct ProcGpu {
    pub load: f32,
    pub engine: String,
    pub memory: u64,
}

pub struct GpuSampler {
    engine: Counter,
    process_memory: Counter,
    dedicated: Counter,
    shared: Counter,
    pub gpus: Vec<Gpu>,
    buf: Vec<u64>,
    names: Names,
    procs: HashMap<u32, ProcGpu>,
    engines: HashMap<(u64, u32), (String, f64)>,
}

/// PDH usually returns the same long UTF-16 names in the same order. Verify each
/// slot before reusing it, since processes can exit or change the order at any tick.
#[derive(Default)]
struct Names {
    slots: Vec<(Vec<u16>, Instance)>,
    next: usize,
}

impl Names {
    fn get(&mut self, name: &[u16]) -> &Instance {
        let index = self.next;
        self.next += 1;
        if index == self.slots.len() {
            self.slots.push((name.into(), parse(&String::from_utf16_lossy(name))));
        } else if self.slots[index].0 != name {
            let (key, instance) = &mut self.slots[index];
            key.clear();
            key.extend_from_slice(name);
            *instance = parse(&String::from_utf16_lossy(name));
        }
        &self.slots[index].1
    }

    fn finish(&mut self) {
        self.slots.truncate(self.next);
        self.next = 0;
    }
}

#[derive(Debug, PartialEq, Default)]
struct Instance {
    pid: u32,
    luid: u64,
    engine: u32,
    kind: String,
}

fn parse(name: &str) -> Instance {
    let mut out = Instance::default();
    let mut w = name.split('_');
    let hex = |s: Option<&str>| s.and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
    while let Some(k) = w.next() {
        match k {
            "pid" => out.pid = w.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "luid" => {
                let high = hex(w.next());
                out.luid = high << 32 | hex(w.next());
            }
            "eng" => out.engine = w.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "engtype" => out.kind = w.by_ref().collect::<Vec<_>>().join(" "),
            _ => {}
        }
    }
    out
}

fn friendly(kind: &str) -> String {
    match kind {
        "VideoDecode" => "Video decode".into(),
        "VideoEncode" => "Video encode".into(),
        "VideoProcessing" => "Video processing".into(),
        "" => "Other".into(),
        k => k.replace('_', " "),
    }
}

impl GpuSampler {
    pub fn new(pdh: &Pdh) -> Self {
        GpuSampler {
            engine: pdh.add(r"\GPU Engine(*)\Utilization Percentage"),
            process_memory: pdh.add(r"\GPU Process Memory(*)\Dedicated Usage"),
            dedicated: pdh.add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
            shared: pdh.add(r"\GPU Adapter Memory(*)\Shared Usage"),
            gpus: adapters(),
            buf: vec![],
            names: Names::default(),
            procs: HashMap::new(),
            engines: HashMap::new(),
        }
    }

    pub fn sample(&mut self, display: bool, details: bool) -> &HashMap<u32, ProcGpu> {
        let (procs, engines) = (&mut self.procs, &mut self.engines);
        procs.clear();
        engines.clear();
        let (buf, names, gpus) = (&mut self.buf, &mut self.names, &self.gpus);
        self.engine.read(buf, |name, v| {
            let i = names.get(name);
            let e = engines.entry((i.luid, i.engine)).or_insert_with(|| (friendly(&i.kind), 0.0));
            e.1 += v;
            if display && v > 0.05 {
                let p = procs.entry(i.pid).or_default();
                if v as f32 > p.load {
                    p.load = (v as f32).min(100.0);
                    let n = gpus.iter().position(|g| g.luid == i.luid).unwrap_or(0);
                    p.engine = format!("GPU {n} · {}", friendly(&i.kind));
                }
            }
        });
        if display {
            self.process_memory.read(buf, |name, v| {
                procs.entry(names.get(name).pid).or_default().memory += v as u64;
            });
        }
        let mut memory = |c: &Counter| {
            let mut m: HashMap<u64, f64> = HashMap::new();
            c.read(buf, |n, v| *m.entry(names.get(n).luid).or_default() += v);
            m
        };
        let (dedicated, shared) = (memory(&self.dedicated), memory(&self.shared));
        names.finish();
        for g in &mut self.gpus {
            // Several engines can share a type; like Task Manager, show the busiest of each.
            let mut by_type: HashMap<&str, f32> = HashMap::new();
            for ((_, _), (kind, v)) in engines.iter().filter(|(k, _)| k.0 == g.luid) {
                let e = by_type.entry(kind).or_default();
                *e = e.max((*v as f32).min(100.0));
            }
            g.total.push(by_type.values().copied().fold(0.0, f32::max));
            let mut new: Vec<&&str> = by_type.keys().filter(|k| !g.engines.iter().any(|e| e.0 == **k)).collect();
            new.sort_by_key(|k| (["3D", "Copy", "Video decode", "Video encode"].iter().position(|p| *p == **k).unwrap_or(9), k.to_string()));
            let new: Vec<_> = new.into_iter().map(|k| (k.to_string(), History::default())).collect();
            g.engines.extend(new);
            for (k, h) in &mut g.engines {
                h.push(by_type.get(k.as_str()).copied().unwrap_or(0.0));
            }
            g.dedicated.push(dedicated.get(&g.luid).copied().unwrap_or(0.0) as f32);
            g.shared.push(shared.get(&g.luid).copied().unwrap_or(0.0) as f32);
            if details { g.temperature = temperature(g.luid); }
        }
        procs
    }
}

fn adapters() -> Vec<Gpu> {
    let mut out = vec![];
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        for i in 0.. {
            let Ok(a) = f.EnumAdapters1(i) else { break };
            let Ok(d) = a.GetDesc1() else { continue };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let luid = (d.AdapterLuid.HighPart as u32 as u64) << 32 | d.AdapterLuid.LowPart as u64;
            if out.iter().any(|g: &Gpu| g.luid == luid) {
                continue;
            }
            let v = a.CheckInterfaceSupport(&IDXGIDevice::IID).unwrap_or(0) as u64;
            out.push(Gpu {
                luid,
                index: out.len(),
                name: super::win::from_wide(&d.Description),
                driver: if v == 0 { String::new() } else { format!("{}.{}.{}.{}", v >> 48, v >> 32 & 0xFFFF, v >> 16 & 0xFFFF, v & 0xFFFF) },
                dedicated_total: d.DedicatedVideoMemory as u64,
                shared_total: d.SharedSystemMemory as u64,
                ..Default::default()
            });
        }
    }
    out
}

fn temperature(luid: u64) -> Option<f32> {
    unsafe {
        let mut o = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: LUID { LowPart: luid as u32, HighPart: (luid >> 32) as i32 }, hAdapter: 0 };
        D3DKMTOpenAdapterFromLuid(&mut o).ok().ok()?;
        let mut d = D3DKMT_ADAPTER_PERFDATA::default();
        let mut q = D3DKMT_QUERYADAPTERINFO { hAdapter: o.hAdapter, Type: KMTQAITYPE_ADAPTERPERFDATA, pPrivateDriverData: &mut d as *mut _ as _, PrivateDriverDataSize: size_of_val(&d) as u32 };
        let ok = D3DKMTQueryAdapterInfo(&mut q).is_ok();
        _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: o.hAdapter });
        // tenths of a degree; integrated GPUs report 0
        (ok && d.Temperature > 0).then_some(d.Temperature as f32 / 10.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_names_match_and_do_not_pile_up() {
        let wide = |pid: u32| format!("pid_{pid}_luid_0x0_0x1_phys_0_eng_0_engtype_3D").encode_utf16().collect::<Vec<_>>();
        let mut n = Names::default();
        for pids in [vec![7, 8, 9], vec![7, 8, 9], vec![9, 7], vec![], vec![11]] {
            for &pid in &pids {
                assert_eq!(n.get(&wide(pid)).pid, pid);
            }
            n.finish();
            assert_eq!(n.slots.len(), pids.len());
        }
    }

    #[test]
    fn a_kept_buffer_reads_the_same_instances() {
        let pdh = Pdh::new();
        let c = pdh.add(r"\Process(*)\ID Process");
        pdh.collect();
        let want = c.each();
        assert!(want.len() > 10);
        // too small, then grown, then reused
        let mut buf = vec![0; 4];
        for _ in 0..2 {
            let mut got = vec![];
            c.read(&mut buf, |n, v| got.push((String::from_utf16_lossy(n), v)));
            assert_eq!(got, want);
        }
    }

    #[test]
    fn instance_names_carry_process_adapter_and_engine() {
        let i = parse("pid_1234_luid_0x00000001_0x0000D3B2_phys_0_eng_3_engtype_VideoDecode");
        assert_eq!(i, Instance { pid: 1234, luid: 0x1_0000_D3B2, engine: 3, kind: "VideoDecode".into() });
        assert_eq!(parse("luid_0x00000000_0x0000D3B2_phys_0").luid, 0xD3B2);
        assert_eq!(friendly(&parse("pid_1_luid_0x0_0x1_phys_0_eng_1_engtype_Compute_0").kind), "Compute 0");
    }
}
