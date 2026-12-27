//! The numbers behind the Performance page.

#![allow(non_upper_case_globals)] // Windows constants used as match patterns

use super::gpu::Gpu;
use super::pdh::*;
use super::win::*;
use std::collections::{HashMap, VecDeque};
use windows::Wdk::System::SystemInformation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

pub const SAMPLES: usize = 60;

/// The last minute of one measurement, oldest first.
#[derive(Clone, Default)]
pub struct History(pub VecDeque<f32>);

impl History {
    pub fn push(&mut self, v: f32) {
        if self.0.len() == SAMPLES {
            self.0.pop_front();
        }
        self.0.push_back(if v.is_finite() { v.max(0.0) } else { 0.0 });
    }

    pub fn last(&self) -> f32 {
        self.0.back().copied().unwrap_or(0.0)
    }

    pub fn max(&self) -> f32 {
        self.0.iter().copied().fold(0.0, f32::max)
    }
}

#[derive(Clone, Default)]
pub struct CpuFacts {
    pub name: String,
    pub base_mhz: u32,
    pub sockets: usize,
    pub cores: usize,
    pub logical: usize,
    pub virtualization: bool,
    pub hypervisor: bool,
    /// L1, L2, L3 in bytes
    pub cache: [u64; 3],
}

#[derive(Clone, Default)]
pub struct Cpu {
    pub facts: CpuFacts,
    pub total: History,
    pub kernel: History,
    pub cores: Vec<History>,
    pub core_kernel: Vec<History>,
    pub mhz: f64,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
    pub uptime: u64,
}

#[derive(Clone, Default)]
pub struct MemoryFacts {
    pub installed: u64,
    pub speed: u32,
    pub form: &'static str,
    pub used_slots: usize,
    pub slots: usize,
}

#[derive(Clone, Default)]
pub struct Memory {
    pub facts: MemoryFacts,
    pub used: History,
    pub total: u64,
    pub available: u64,
    pub commit: u64,
    pub commit_limit: u64,
    pub cached: u64,
    pub modified: u64,
    pub free: u64,
    pub compressed: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
}

impl Memory {
    pub fn in_use(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
}

#[derive(Clone, Default)]
pub struct DiskFacts {
    pub model: String,
    pub kind: &'static str,
    pub size: u64,
}

#[derive(Clone, Default)]
pub struct Disk {
    pub index: u32,
    pub letters: String,
    pub facts: DiskFacts,
    pub active: History,
    pub read: History,
    pub write: History,
    pub response_ms: f64,
}

#[derive(Clone, Default)]
pub struct Net {
    luid: u64,
    pub alias: String,
    pub adapter: String,
    pub wifi: bool,
    pub link: u64,
    pub ipv4: String,
    pub ipv6: String,
    pub send: History,
    pub receive: History,
    octets: (u64, u64),
}

#[derive(Clone, Default)]
pub struct Perf {
    pub cpu: Cpu,
    pub memory: Memory,
    pub disks: Vec<Disk>,
    pub nets: Vec<Net>,
    pub gpus: Vec<Gpu>,
}

struct Counters {
    speed: Counter,
    modified: Counter,
    standby: [Counter; 3],
    free: Counter,
    idle: Counter,
    response: Counter,
    read: Counter,
    write: Counter,
}

pub struct PerfSampler {
    pub perf: Perf,
    c: Counters,
    cores: Vec<[i64; 3]>,
    disk_buf: Vec<u64>,
    disk_values: HashMap<u32, [f64; 3]>,
    disk_facts: HashMap<u32, DiskFacts>,
    ticks: u64,
    /// Seconds since all adapters were listed.
    listed: f64,
}

// PDH names physical disks as "0 C: D:" and also reports a nonnumeric total.
fn disk_index(name: &[u16]) -> Option<u32> {
    let digits = name.split(|&c| c == 32).next()?;
    if digits.is_empty() { return None; }
    digits.iter().try_fold(0u32, |n, &c| {
        let d = c.checked_sub(48)?;
        if d > 9 { return None; }
        n.checked_mul(10)?.checked_add(d as u32)
    })
}

impl PerfSampler {
    pub fn new(pdh: &Pdh) -> Self {
        let mut perf = Perf::default();
        perf.cpu.facts = cpu_facts();
        perf.memory.facts = memory_facts();
        let disk = |c: &str| pdh.add(&format!(r"\PhysicalDisk(*)\{c}"));
        PerfSampler {
            perf,
            c: Counters {
                speed: pdh.add(r"\Processor Information(_Total)\% Processor Performance"),
                modified: pdh.add(r"\Memory\Modified Page List Bytes"),
                standby: ["Reserve", "Normal Priority", "Core"].map(|n| pdh.add(&format!(r"\Memory\Standby Cache {n} Bytes"))),
                free: pdh.add(r"\Memory\Free & Zero Page List Bytes"),
                idle: disk("% Idle Time"),
                response: disk("Avg. Disk sec/Transfer"),
                read: disk("Disk Read Bytes/sec"),
                write: disk("Disk Write Bytes/sec"),
            },
            cores: vec![],
            disk_buf: vec![],
            disk_values: HashMap::new(),
            disk_facts: HashMap::new(),
            ticks: 0,
            listed: f64::MAX,
        }
    }

    pub fn sample(&mut self, seconds: f64) {
        self.cpu();
        self.memory();
        self.disks();
        self.nets(seconds);
        self.ticks += 1;
    }

    fn cpu(&mut self) {
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct Core {
            idle: i64,
            kernel: i64,
            user: i64,
            dpc: i64,
            interrupt: i64,
            count: u32,
        }
        let cpu = &mut self.perf.cpu;
        let mut raw = [Core::default(); 256];
        let mut len = 0u32;
        let st = unsafe { NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(8), raw.as_mut_ptr() as _, (raw.len() * size_of::<Core>()) as u32, &mut len) };
        if st.is_ok() {
            let raw = &raw[..len as usize / size_of::<Core>()];
            // "kernel" includes idle time
            let now = raw.iter().map(|c| [c.idle, c.kernel, c.user]);
            if self.cores.len() == raw.len() {
                cpu.cores.resize_with(now.len(), Default::default);
                cpu.core_kernel.resize_with(now.len(), Default::default);
                let mut sum = [0i64; 3];
                for (i, (a, b)) in self.cores.iter_mut().zip(now).enumerate() {
                    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                    *a = b;
                    let (busy, kernel) = load(d);
                    cpu.cores[i].push(busy);
                    cpu.core_kernel[i].push(kernel);
                    (0..3).for_each(|k| sum[k] += d[k]);
                }
                let (busy, kernel) = load(sum);
                cpu.total.push(busy);
                cpu.kernel.push(kernel);
            } else {
                self.cores.clear();
                self.cores.extend(now);
            }
        }
        cpu.mhz = self.c.speed.value().unwrap_or(100.0) / 100.0 * cpu.facts.base_mhz as f64;
        cpu.uptime = unsafe { GetTickCount64() } / 1000;
    }

    fn memory(&mut self) {
        let mut p = PERFORMANCE_INFORMATION::default();
        if unsafe { GetPerformanceInfo(&mut p, size_of_val(&p) as u32) }.is_err() {
            return;
        }
        let page = p.PageSize as u64;
        let m = &mut self.perf.memory;
        m.total = p.PhysicalTotal as u64 * page;
        m.available = p.PhysicalAvailable as u64 * page;
        m.commit = p.CommitTotal as u64 * page;
        m.commit_limit = p.CommitLimit as u64 * page;
        m.paged_pool = p.KernelPaged as u64 * page;
        m.nonpaged_pool = p.KernelNonpaged as u64 * page;
        m.modified = self.c.modified.value().unwrap_or(0.0) as u64;
        m.free = self.c.free.value().unwrap_or(0.0) as u64;
        m.cached = m.modified + self.c.standby.iter().filter_map(|c| c.value()).sum::<f64>() as u64;
        m.used.push(m.in_use() as f32 / m.total.max(1) as f32 * 100.0);
        let c = &mut self.perf.cpu;
        (c.processes, c.threads, c.handles) = (p.ProcessCount, p.ThreadCount, p.HandleCount);
    }

    fn disks(&mut self) {
        let values = &mut self.disk_values;
        values.clear();
        for (column, counter) in [self.c.response, self.c.read, self.c.write].iter().enumerate() {
            counter.read(&mut self.disk_buf, |name, value| {
                if let Some(index) = disk_index(name) {
                    values.entry(index).or_default()[column] = value;
                }
            });
        }
        let mut seen = vec![];
        self.c.idle.read(&mut self.disk_buf, |name, idle| {
            let Some(index) = disk_index(name) else { return };
            let letters = name.splitn(2, |&c| c == 32).nth(1).unwrap_or_default();
            seen.push(index);
            let disks = &mut self.perf.disks;
            let i = disks.iter().position(|d| d.index == index).unwrap_or_else(|| {
                disks.push(Disk { index, ..Default::default() });
                disks.len() - 1
            });
            let d = &mut disks[i];
            d.letters = String::from_utf16_lossy(letters);
            d.facts = self.disk_facts.entry(index).or_insert_with(|| disk_facts(index)).clone();
            let [response, read, write] = values.get(&index).copied().unwrap_or_default();
            d.active.push((100.0 - idle).clamp(0.0, 100.0) as f32);
            d.read.push(read as f32);
            d.write.push(write as f32);
            d.response_ms = response * 1000.0;
        });
        if !seen.is_empty() {
            self.perf.disks.retain(|d| seen.contains(&d.index));
            self.disk_facts.retain(|i, _| seen.contains(i));
            self.perf.disks.sort_by_key(|d| d.index);
        }
    }

    fn nets(&mut self, seconds: f64) {
        self.listed += seconds;
        // Listing every adapter is slow, so in between only the known ones are read.
        let known = if self.listed < LIST_ADAPTERS { self.perf.nets.iter().map(|n| adapter(n.luid)).collect::<Option<Vec<_>>>() } else { None };
        let rows = match known {
            Some(rows) if !rows.is_empty() => rows,
            _ => {
                let Some(rows) = adapters() else { return };
                self.listed = 0.0;
                rows
            }
        };
        let mut seen = vec![];
        let mut added = false;
        for r in &rows {
            let luid = unsafe { r.InterfaceLuid.Value };
            seen.push(luid);
            let nets = &mut self.perf.nets;
            let i = nets.iter().position(|n| n.luid == luid).unwrap_or_else(|| {
                added = true;
                nets.push(Net { luid, octets: (r.OutOctets, r.InOctets), ..Default::default() });
                nets.len() - 1
            });
            let n = &mut nets[i];
            n.alias = from_wide(&r.Alias);
            n.adapter = from_wide(&r.Description);
            n.wifi = r.Type == 71;
            n.link = r.ReceiveLinkSpeed;
            let rate = |now: u64, before: u64| (now.saturating_sub(before) as f64 * 8.0 / seconds.max(0.001)) as f32;
            n.send.push(rate(r.OutOctets, n.octets.0));
            n.receive.push(rate(r.InOctets, n.octets.1));
            n.octets = (r.OutOctets, r.InOctets);
        }
        self.perf.nets.retain(|n| seen.contains(&n.luid));
        let addresses = if added || self.ticks.is_multiple_of(10) { Some(addresses()) } else { None };
        for n in &mut self.perf.nets {
            if let Some(a) = &addresses {
                (n.ipv4, n.ipv6) = a.get(&n.luid).cloned().unwrap_or_default();
            }
        }
    }
}

/// Seconds until a newly connected adapter is noticed, at most (or one sample, if that is longer).
const LIST_ADAPTERS: f64 = 5.0;

/// A connected network card, as opposed to the many virtual layers Windows stacks on one.
fn real(r: &MIB_IF_ROW2) -> bool {
    // bit 0: hardware interface, bit 1: a filter driver stacked on one
    let flags = r.InterfaceAndOperStatusFlags._bitfield;
    r.OperStatus == IfOperStatusUp && flags & 1 != 0 && flags & 2 == 0 && r.Type != MIB_IF_TYPE_LOOPBACK
}

fn adapters() -> Option<Vec<MIB_IF_ROW2>> {
    unsafe {
        let mut table = std::ptr::null_mut();
        if GetIfTable2(&mut table).is_err() {
            return None;
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let out = rows.iter().filter(|r| real(r)).copied().collect();
        FreeMibTable(table as _);
        Some(out)
    }
}

/// None once the adapter is gone or disconnected.
fn adapter(luid: u64) -> Option<MIB_IF_ROW2> {
    let mut r = MIB_IF_ROW2::default();
    r.InterfaceLuid.Value = luid;
    (unsafe { GetIfEntry2(&mut r) }.is_ok() && real(&r)).then_some(r)
}

/// (busy %, kernel %) from idle, kernel-including-idle and user time.
fn load([idle, kernel, user]: [i64; 3]) -> (f32, f32) {
    let all = (kernel + user).max(1) as f32;
    let pct = |v: i64| (v as f32 / all * 100.0).clamp(0.0, 100.0);
    (pct(kernel + user - idle), pct(kernel - idle))
}

fn cpu_facts() -> CpuFacts {
    let key = Key::open(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", KEY_READ);
    let mut f = CpuFacts {
        name: key.as_ref().and_then(|k| k.string("ProcessorNameString")).unwrap_or_default().trim().into(),
        base_mhz: key.as_ref().and_then(|k| k.dword("~MHz")).unwrap_or(0),
        ..Default::default()
    };
    unsafe {
        f.virtualization = IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED).as_bool();
        #[cfg(target_arch = "x86_64")]
        {
            // Under Hyper-V the firmware flag reads false although virtualization is on.
            f.hypervisor = std::arch::x86_64::__cpuid(1).ecx & (1 << 31) != 0;
        }
        let mut len = 0;
        _ = GetLogicalProcessorInformationEx(RelationAll, None, &mut len);
        let mut buf = vec![0u64; len as usize / 8 + 1];
        if GetLogicalProcessorInformationEx(RelationAll, Some(buf.as_mut_ptr() as _), &mut len).is_ok() {
            let base = buf.as_ptr() as *const u8;
            let mut at = 0;
            while at < len as usize {
                let i = &*(base.add(at) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX);
                match i.Relationship {
                    RelationProcessorPackage => f.sockets += 1,
                    RelationProcessorCore => {
                        f.cores += 1;
                        f.logical += i.Anonymous.Processor.GroupMask[0].Mask.count_ones() as usize;
                    }
                    RelationCache => {
                        let c = &i.Anonymous.Cache;
                        if let Some(l) = f.cache.get_mut((c.Level as usize).wrapping_sub(1)) {
                            *l += c.CacheSize as u64;
                        }
                    }
                    _ => {}
                }
                at += i.Size as usize;
            }
        }
    }
    f
}

fn memory_facts() -> MemoryFacts {
    let mut kb = 0;
    unsafe { _ = GetPhysicallyInstalledSystemMemory(&mut kb) };
    let provider = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    let len = unsafe { GetSystemFirmwareTable(provider, 0, None) };
    let mut buf = vec![0u8; len as usize];
    unsafe { GetSystemFirmwareTable(provider, 0, Some(&mut buf)) };
    let mut f = smbios_memory(buf.get(8..).unwrap_or(&[]));
    f.installed = kb * 1024;
    f
}

/// Memory modules are SMBIOS structures of type 17.
fn smbios_memory(t: &[u8]) -> MemoryFacts {
    let mut f = MemoryFacts::default();
    let mut at = 0;
    while at + 4 <= t.len() {
        let (kind, len) = (t[at], t[at + 1] as usize);
        if len < 4 || at + len > t.len() || kind == 127 {
            break;
        }
        let s = &t[at..at + len];
        let word = |o: usize| s.get(o..o + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        if kind == 17 {
            f.slots += 1;
            if word(0x0C) != 0 {
                f.used_slots += 1;
                // the configured speed when the board reports it, else the module's rated speed
                f.speed = f.speed.max(if word(0x20) != 0 { word(0x20) } else { word(0x15) } as u32);
                f.form = match s.get(0x0E) {
                    Some(0x09) => "DIMM",
                    Some(0x0D) => "SODIMM",
                    Some(0x05) => "Chip",
                    Some(0x0B) => "Row of chips",
                    Some(0x10) => "Die",
                    _ => f.form,
                };
            }
        }
        // strings follow the structure and end with two NULs
        at += len;
        while at + 1 < t.len() && (t[at] != 0 || t[at + 1] != 0) {
            at += 1;
        }
        at += 2;
    }
    f
}

fn disk_facts(index: u32) -> DiskFacts {
    let mut f = DiskFacts::default();
    unsafe {
        // Access 0 is enough to ask about the drive and needs no administrator rights.
        let path = wide(&format!(r"\\.\PhysicalDrive{index}"));
        let Ok(h) = CreateFileW(PCWSTR(path.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None).map(Handle) else { return f };
        let mut n = 0;
        let mut q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, ..Default::default() };
        let qlen = size_of_val(&q) as u32;
        let mut buf = [0u64; 256];
        if DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q as *const _ as _), qlen, Some(buf.as_mut_ptr() as _), 2048, Some(&mut n), None).is_ok() {
            let d = &*(buf.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR);
            let bytes = std::slice::from_raw_parts(buf.as_ptr() as *const u8, 2048);
            let text = |o: u32| if o == 0 { String::new() } else {
                bytes[(o as usize).min(2048)..].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect::<String>().trim().to_string()
            };
            f.model = format!("{} {}", text(d.VendorIdOffset), text(d.ProductIdOffset)).trim().to_string();
            f.kind = match d.BusType {
                BusTypeNvme => "NVMe SSD",
                BusTypeUsb => "USB",
                _ => "",
            };
        }
        if f.kind.is_empty() {
            q.PropertyId = StorageDeviceSeekPenaltyProperty;
            let mut s = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
            if DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q as *const _ as _), qlen, Some(&mut s as *mut _ as _), size_of_val(&s) as u32, Some(&mut n), None).is_ok() {
                f.kind = if s.IncursSeekPenalty { "HDD" } else { "SSD" };
            }
        }
        if DeviceIoControl(h.0, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, 0, Some(buf.as_mut_ptr() as _), 2048, Some(&mut n), None).is_ok() {
            f.size = (*(buf.as_ptr() as *const DISK_GEOMETRY_EX)).DiskSize as u64;
        }
    }
    f
}

/// First IPv4 and IPv6 address of every adapter, by interface LUID.
fn addresses() -> HashMap<u64, (String, String)> {
    let mut out: HashMap<u64, (String, String)> = HashMap::new();
    let mut len = 32 * 1024u32;
    unsafe {
        let mut buf = vec![0u64; len as usize / 8];
        for _ in 0..3 {
            let r = GetAdaptersAddresses(AF_UNSPEC.0 as u32, GAA_FLAG_SKIP_DNS_SERVER | GAA_FLAG_SKIP_MULTICAST, None, Some(buf.as_mut_ptr() as _), &mut len);
            match r {
                0 => break,
                111 => buf = vec![0; len as usize / 8 + 1],
                _ => return out,
            }
        }
        let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !a.is_null() {
            let e = out.entry((*a).Luid.Value).or_default();
            let mut u = (*a).FirstUnicastAddress;
            while !u.is_null() {
                let s = (*u).Address.lpSockaddr;
                if (*s).sa_family == AF_INET && e.0.is_empty() {
                    e.0 = std::net::Ipv4Addr::from(u32::from_be((*(s as *const SOCKADDR_IN)).sin_addr.S_un.S_addr)).to_string();
                } else if (*s).sa_family == AF_INET6 && e.1.is_empty() {
                    e.1 = std::net::Ipv6Addr::from((*(s as *const SOCKADDR_IN6)).sin6_addr.u.Byte).to_string();
                }
                u = (*u).Next;
            }
            a = (*a).Next;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_disk_numbers() {
        let parse = |name: &str| disk_index(&name.encode_utf16().collect::<Vec<_>>());
        assert_eq!(parse("12 C: D:"), Some(12));
        assert_eq!(parse("0"), Some(0));
        for name in ["_Total", "", "1a", "99999999999"] { assert_eq!(parse(name), None); }
    }

    #[test]
    fn history_keeps_one_minute() {
        let mut h = History::default();
        (0..70).for_each(|i| h.push(i as f32));
        assert_eq!((h.0.len(), h.0[0], h.last(), h.max()), (60, 10.0, 69.0, 69.0));
        h.push(f32::NAN);
        assert_eq!(h.last(), 0.0);
    }

    #[test]
    fn idle_time_is_not_load() {
        assert_eq!(load([50, 75, 25]), (50.0, 25.0));
        assert_eq!(load([0, 0, 0]), (0.0, 0.0));
    }

    #[test]
    fn smbios_counts_slots_and_reads_speed() {
        let module = |size: u16, configured: u16| {
            let mut s = vec![0u8; 0x22];
            (s[0], s[1], s[0x0E]) = (17, 0x22, 0x0D);
            s[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
            s[0x15..0x17].copy_from_slice(&5600u16.to_le_bytes());
            s[0x20..0x22].copy_from_slice(&configured.to_le_bytes());
            s.extend(b"BANK 0\0\0");
            s
        };
        let t = [module(16384, 4800), module(0, 0), vec![127, 4, 0, 0, 0, 0]].concat();
        let f = smbios_memory(&t);
        assert_eq!((f.slots, f.used_slots, f.speed, f.form), (2, 1, 4800, "SODIMM"));
        smbios_memory(&t[..t.len() / 3]);
    }

    #[test]
    fn one_adapter_reads_like_the_full_list() {
        for r in adapters().unwrap() {
            let one = adapter(unsafe { r.InterfaceLuid.Value }).unwrap();
            assert_eq!((one.Alias, one.Description, one.Type), (r.Alias, r.Description, r.Type));
            assert!(one.InOctets >= r.InOctets && one.OutOctets >= r.OutOctets);
        }
        assert!(adapter(u64::MAX).is_none());
    }

    #[test]
    fn reads_this_pc() {
        let pdh = Pdh::new();
        let mut s = PerfSampler::new(&pdh);
        for _ in 0..3 {
            pdh.collect();
            s.sample(0.3);
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        let p = &s.perf;
        assert!(p.cpu.facts.cores > 0 && p.cpu.facts.logical >= p.cpu.facts.cores && p.cpu.facts.logical == p.cpu.cores.len());
        assert!(!p.cpu.facts.name.is_empty() && p.cpu.mhz > 100.0 && p.cpu.processes > 10);
        assert!(p.memory.total > 1 << 30 && p.memory.available < p.memory.total && p.memory.cached > 0);
        assert!(!p.disks.is_empty() && p.disks[0].facts.size > 0 && !p.disks[0].facts.model.is_empty());
    }
}
