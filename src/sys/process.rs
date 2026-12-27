//! One `NtQuerySystemInformation` call returns every process with its counters, without needing
//! a handle to any of them. Names, paths and users are looked up once per process and cached.

use super::win::*;
use std::collections::HashMap;
use std::sync::Arc;
use windows::Wdk::System::SystemInformation::*;
use windows::Wdk::System::Threading::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, PWSTR};

/// A process id alone is reused by Windows; with the start time it names one process for good.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ProcKey {
    pub pid: u32,
    pub start: i64,
}

#[derive(Clone)]
pub struct Window {
    pub hwnd: isize,
    pub title: String,
    pub hung: bool,
}

#[derive(Default)]
pub struct ProcInfo {
    pub image: String,
    pub path: String,
    pub description: String,
    pub usage_key: String,
    pub company: String,
    pub user: String,
    pub command: String,
    pub arch: &'static str,
    pub elevated: Option<bool>,
    pub handle: Option<Handle>,
}

#[derive(Clone)]
pub struct Proc {
    pub key: ProcKey,
    pub parent: u32,
    /// What to call it: file description, or the services a host runs.
    pub name: String,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    pub base_priority: i32,
    pub memory: u64,
    pub working_set: u64,
    pub commit: u64,
    /// Kernel + user time, 100 ns units.
    pub cpu_time: u64,
    pub io_bytes: u64,
    pub delta: (u64, u64),
    pub cpu: f32,
    pub io_rate: f64,
    pub net_rate: Option<f64>,
    pub gpu: f32,
    pub gpu_engine: String,
    pub gpu_memory: u64,
    pub suspended: bool,
    pub efficiency: bool,
    pub window: Option<Window>,
    pub info: Arc<ProcInfo>,
}

impl Proc {
    pub fn pid(&self) -> u32 {
        self.key.pid
    }

    pub fn status(&self) -> &'static str {
        if self.window.as_ref().is_some_and(|w| w.hung) {
            "Not responding"
        } else if self.suspended {
            "Suspended"
        } else if self.efficiency {
            "Efficiency mode"
        } else {
            ""
        }
    }

    pub fn priority(&self) -> &'static str {
        match self.base_priority {
            i32::MIN..=0 => "—",
            1..=4 => "Low",
            5..=6 => "Below normal",
            7..=9 => "Normal",
            10..=12 => "Above normal",
            13..=15 => "High",
            _ => "Realtime",
        }
    }
}

#[repr(C)]
struct NtProcess {
    next: u32,
    threads: u32,
    private_ws: i64,
    hard_faults: u32,
    threads_high: u32,
    cycles: u64,
    create: i64,
    user: i64,
    kernel: i64,
    name: UNICODE_STRING,
    base_priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    unique_key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_ws: usize,
    ws: usize,
    quotas: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
    private_pages: usize,
    ops: [i64; 3],
    bytes: [i64; 3],
}

#[repr(C)]
struct NtThread {
    times: [i64; 3],
    wait_time: u32,
    start: usize,
    client: [usize; 2],
    priority: i32,
    base_priority: i32,
    switches: u32,
    state: u32,
    wait_reason: u32,
}

const _: () = assert!(size_of::<NtProcess>() == 0x100 && size_of::<NtThread>() == 0x50);

struct Tracked {
    info: Arc<ProcInfo>,
    cpu_time: u64,
    io_bytes: u64,
    seen: bool,
}

#[derive(Default)]
pub struct Processes {
    buf: Vec<u64>,
    tracked: HashMap<ProcKey, Tracked>,
    files: HashMap<String, (String, String)>,
    users: HashMap<Vec<u8>, String>,
    drives: Vec<(String, String)>,
    drives_at: Option<std::time::Instant>,
    generation: bool,
}

impl Processes {
    #[cfg(test)]
    pub fn sample(&mut self, seconds: f64, cpus: usize) -> Vec<Proc> {
        self.collect(seconds, cpus, true)
    }

    /// `seconds` is the time since the previous call, `cpus` the number of logical processors.
    pub fn collect(&mut self, seconds: f64, cpus: usize, display: bool) -> Vec<Proc> {
        let mut need = 0u32;
        if self.buf.is_empty() {
            self.buf = vec![0; 128 * 1024];
        }
        loop {
            let len = (self.buf.len() * 8) as u32;
            let st = unsafe { NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(5), self.buf.as_mut_ptr() as _, len, &mut need) };
            if st == STATUS_INFO_LENGTH_MISMATCH {
                self.buf = vec![0; (need as usize / 8) + 16 * 1024];
            } else if st.is_ok() {
                break;
            } else {
                return vec![];
            }
        }
        let mut windows = if display { app_windows() } else { HashMap::new() };
        let base = self.buf.as_ptr() as *const u8;
        let mut offset = 0usize;
        let first = self.tracked.is_empty();
        let mut out = Vec::with_capacity(self.tracked.len().max(400));
        // Flip the mark only on successful queries. All surviving entries have the previous mark.
        self.generation = !self.generation;
        let generation = self.generation;
        let secs = seconds.max(0.001);
        loop {
            // The kernel filled the buffer with a chain of these, each followed by its threads.
            let p = unsafe { &*(base.add(offset) as *const NtProcess) };
            let suspended = display && p.threads != 0 && unsafe {
                let threads = std::slice::from_raw_parts(base.add(offset + size_of::<NtProcess>()) as *const NtThread, p.threads as usize);
                threads.iter().all(|t| t.state == 5 && t.wait_reason == 5)
            };
            let pid = p.pid as u32;
            let key = ProcKey { pid, start: p.create };
            let cpu_time = (p.user + p.kernel) as u64;
            let io_bytes = p.bytes.iter().sum::<i64>() as u64;
            let (info, delta) = if let Some(old) = self.tracked.get_mut(&key) {
                let delta = (cpu_time.saturating_sub(old.cpu_time), io_bytes.saturating_sub(old.io_bytes));
                (old.cpu_time, old.io_bytes, old.seen) = (cpu_time, io_bytes, generation);
                (old.info.clone(), delta)
            } else {
                let image = if pid == 0 {
                    "System Idle Process".into()
                } else if p.name.Buffer.is_null() {
                    String::new()
                } else {
                    unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(p.name.Buffer.0, p.name.Length as usize / 2)) }
                };
                let info = Arc::new(self.load_info(pid, image));
                self.tracked.insert(key, Tracked { info: info.clone(), cpu_time, io_bytes, seen: generation });
                // For processes started since the first snapshot, all counters are new.
                (info, if first { (0, 0) } else { (cpu_time, io_bytes) })
            };
            let efficiency = display && info.handle.as_ref().is_some_and(|h| efficiency_mode(h.0));
            out.push(Proc {
                key,
                parent: p.parent as u32,
                name: if info.description.is_empty() { info.image.clone() } else { info.description.clone() },
                threads: p.threads,
                handles: p.handles,
                session: p.session,
                base_priority: p.base_priority,
                memory: p.private_ws as u64,
                working_set: p.ws as u64,
                commit: p.pagefile as u64,
                cpu_time,
                io_bytes,
                delta,
                cpu: (delta.0 as f64 / 1e7 / secs / cpus.max(1) as f64 * 100.0).min(100.0) as f32,
                io_rate: delta.1 as f64 / secs,
                net_rate: None,
                gpu: 0.0,
                gpu_engine: String::new(),
                gpu_memory: 0,
                suspended,
                efficiency,
                window: windows.remove(&pid),
                info,
            });
            if p.next == 0 {
                break;
            }
            offset += p.next as usize;
        }
        self.tracked.retain(|_, p| p.seen == generation);
        out
    }

    fn load_info(&mut self, pid: u32, image: String) -> ProcInfo {
        if pid == 0 || pid == 4 {
            return ProcInfo {
                image,
                description: if pid == 4 { "System".into() } else { String::new() },
                user: "SYSTEM".into(),
                ..Default::default()
            };
        }
        // Only new processes need a DOS path. Periodically rediscover mounted drives.
        if self.drives_at.is_none_or(|t| t.elapsed().as_secs() >= 10) {
            self.drives = drive_map();
            self.drives_at = Some(std::time::Instant::now());
        }
        let path = self.image_path(pid);
        let (description, company) = if path.is_empty() { Default::default() } else {
            if self.files.len() >= 2048 && !self.files.contains_key(&path) {
                let live: std::collections::HashSet<_> = self.tracked.values().map(|p| p.info.path.as_str()).collect();
                self.files.retain(|file, _| live.contains(file.as_str()));
                if self.files.len() >= 2048 { self.files.clear(); }
            }
            self.files.entry(path.clone()).or_insert_with(|| file_strings(&path)).clone()
        };
        let handle = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok();
        let h = handle.as_ref().map(|h| h.0);
        ProcInfo {
            usage_key: path.to_lowercase(),
            description: if description.trim().is_empty() { image.trim_end_matches(".exe").into() } else { description.trim().into() },
            image,
            company,
            user: h.and_then(|h| self.user(h)).unwrap_or_default(),
            command: h.and_then(command_line).unwrap_or_default(),
            arch: h.map(architecture).unwrap_or(""),
            elevated: h.and_then(token_elevated),
            path,
            handle,
        }
    }

    /// Works for every process, including protected ones that cannot be opened.
    fn image_path(&self, pid: u32) -> String {
        #[repr(C)]
        struct IdInfo {
            pid: usize,
            name: UNICODE_STRING,
        }
        let mut buf = [0u16; 1024];
        let mut q = IdInfo { pid: pid as usize, name: UNICODE_STRING { Length: 0, MaximumLength: 2048, Buffer: PWSTR(buf.as_mut_ptr()) } };
        let st = unsafe { NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(88), &mut q as *mut _ as _, size_of::<IdInfo>() as u32, &mut 0) };
        if st.is_err() {
            return String::new();
        }
        dos_path(&String::from_utf16_lossy(&buf[..(q.name.Length as usize / 2).min(buf.len())]), &self.drives)
    }

    fn user(&mut self, process: HANDLE) -> Option<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let token = Handle(token);
            let mut buf = [0u64; 32];
            let mut n = 0;
            GetTokenInformation(token.0, TokenUser, Some(buf.as_mut_ptr() as _), size_of_val(&buf) as u32, &mut n).ok()?;
            let sid = (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid;
            let bytes = std::slice::from_raw_parts(sid.0 as *const u8, GetLengthSid(sid) as usize).to_vec();
            if let Some(u) = self.users.get(&bytes) {
                return Some(u.clone());
            }
            let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
            let (mut nl, mut dl, mut kind) = (256, 256, SID_NAME_USE::default());
            LookupAccountSidW(None, sid, Some(PWSTR(name.as_mut_ptr())), &mut nl, Some(PWSTR(domain.as_mut_ptr())), &mut dl, &mut kind).ok()?;
            let u = from_wide(&name);
            self.users.insert(bytes, u.clone());
            Some(u)
        }
    }
}

fn drive_map() -> Vec<(String, String)> {
    let mut out = vec![];
    for l in b'A'..=b'Z' {
        let d = format!("{}:", l as char);
        let mut buf = [0u16; 512];
        if unsafe { QueryDosDeviceW(PCWSTR(wide(&d).as_ptr()), Some(&mut buf)) } > 0 {
            out.push((from_wide(&buf), d));
        }
    }
    out
}

/// `\Device\HarddiskVolume3\x` → `C:\x`
fn dos_path(nt: &str, drives: &[(String, String)]) -> String {
    for (dev, letter) in drives {
        if let Some(r) = nt.strip_prefix(dev.as_str()) && r.starts_with('\\') {
            return format!("{letter}{r}");
        }
    }
    // Registry, Memory Compression and the like have a bare name, not a file.
    if nt.starts_with('\\') { nt.into() } else { String::new() }
}

/// (FileDescription, CompanyName) from the version resource.
pub fn file_strings(path: &str) -> (String, String) {
    unsafe {
        let w = wide(path);
        let len = GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), None);
        if len == 0 {
            return Default::default();
        }
        let mut data = vec![0u8; len as usize];
        if GetFileVersionInfoW(PCWSTR(w.as_ptr()), None, len, data.as_mut_ptr() as _).is_err() {
            return Default::default();
        }
        let query = |key: &str| -> Option<&[u16]> {
            let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
            let ok = VerQueryValueW(data.as_ptr() as _, PCWSTR(wide(key).as_ptr()), &mut p, &mut n).as_bool();
            (ok && !p.is_null() && n > 0).then(|| std::slice::from_raw_parts(p as *const u16, n as usize))
        };
        let mut langs: Vec<String> = vec![];
        if let Some(t) = query(r"\VarFileInfo\Translation") && t.len() >= 2 {
            langs.push(format!("{:04x}{:04x}", t[0], t[1]));
        }
        langs.extend(["040904b0".into(), "040904e4".into()]);
        let get = |field: &str| langs.iter().find_map(|l| query(&format!(r"\StringFileInfo\{l}\{field}")).map(from_wide)).unwrap_or_default();
        (get("FileDescription"), get("CompanyName"))
    }
}

fn command_line(h: HANDLE) -> Option<String> {
    let mut need = 0u32;
    unsafe {
        _ = NtQueryInformationProcess(h, PROCESSINFOCLASS(60), std::ptr::null_mut(), 0, &mut need);
        if need == 0 {
            return None;
        }
        let mut buf = vec![0u64; need as usize / 8 + 1];
        NtQueryInformationProcess(h, PROCESSINFOCLASS(60), buf.as_mut_ptr() as _, need, &mut need).ok().ok()?;
        let s = &*(buf.as_ptr() as *const UNICODE_STRING);
        (!s.Buffer.is_null()).then(|| String::from_utf16_lossy(std::slice::from_raw_parts(s.Buffer.0, s.Length as usize / 2)))
    }
}

fn architecture(h: HANDLE) -> &'static str {
    let (mut p, mut n) = (IMAGE_FILE_MACHINE::default(), IMAGE_FILE_MACHINE::default());
    if unsafe { IsWow64Process2(h, &mut p, Some(&mut n)) }.is_err() {
        return "";
    }
    match if p == IMAGE_FILE_MACHINE_UNKNOWN { n } else { p } {
        IMAGE_FILE_MACHINE_AMD64 => "x64",
        IMAGE_FILE_MACHINE_I386 => "x86",
        IMAGE_FILE_MACHINE_ARM64 => "ARM64",
        _ => "",
    }
}

pub fn efficiency_mode(h: HANDLE) -> bool {
    let mut s = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    unsafe {
        GetProcessInformation(h, ProcessPowerThrottling, &mut s as *mut _ as _, size_of_val(&s) as u32).is_ok()
            && s.ControlMask & speed != 0
            && s.StateMask & speed != 0
            && GetPriorityClass(h) == IDLE_PRIORITY_CLASS.0
    }
}

/// The windows a person would call an app: visible, titled, and not owned by another window.
fn app_windows() -> HashMap<u32, Window> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let map = &mut *(l.0 as *mut HashMap<u32, Window>);
            let mut title = [0u16; 512];
            // Reads the cached caption. GetWindowTextW would wait on the UI thread for RustTask's own window.
            if !IsWindowVisible(h).as_bool() || InternalGetWindowText(h, &mut title) == 0 || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                return true.into();
            }
            if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                return true.into();
            }
            let mut cloaked = 0u32;
            _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            // 2 = cloaked by the shell: a store app in the background, or a window on another virtual desktop
            if cloaked != 0 {
                return true.into();
            }
            let mut class = [0u16; 64];
            GetClassNameW(h, &mut class);
            let class = from_wide(&class);
            if class == "Progman" {
                return true.into();
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if class == "ApplicationFrameWindow" {
                // The frame belongs to ApplicationFrameHost; the app is the process behind the child window.
                let mut find = (pid, 0u32);
                _ = EnumChildWindows(Some(h), Some(child), LPARAM(&mut find as *mut _ as isize));
                if find.1 == 0 {
                    return true.into(); // a suspended app has left its frame behind
                }
                pid = find.1;
            }
            map.entry(pid).or_insert_with(|| Window { hwnd: h.0 as isize, title: from_wide(&title), hung: IsHungAppWindow(h).as_bool() });
        }
        true.into()
    }
    unsafe extern "system" fn child(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let f = &mut *(l.0 as *mut (u32, u32));
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != f.0 {
                f.1 = pid;
                return false.into();
            }
        }
        true.into()
    }
    let mut map = HashMap::new();
    unsafe { _ = EnumWindows(Some(each), LPARAM(&mut map as *mut _ as isize)) };
    map
}

/// `root` and everything it started, children first. A parent id only counts when the parent is
/// older than the child: otherwise the id was reused.
pub fn tree(procs: &[Proc], root: ProcKey) -> Vec<ProcKey> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let p = out[i];
        for c in procs {
            if c.parent == p.pid && c.key.start >= p.start && c.pid() != 0 && !out.contains(&c.key) {
                out.push(c.key);
            }
        }
        i += 1;
    }
    out.reverse();
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn fake(pid: u32, parent: u32, start: i64, image: &str) -> Proc {
        Proc {
            key: ProcKey { pid, start }, parent, name: image.into(), threads: 1, handles: 1, session: 1,
            base_priority: 8, memory: 10, working_set: 10, commit: 10, cpu_time: 0, io_bytes: 0, delta: (0, 0), cpu: 1.0, io_rate: 0.0,
            net_rate: None, gpu: 0.0, gpu_engine: String::new(), gpu_memory: 0, suspended: false, efficiency: false, window: None,
            info: Arc::new(ProcInfo { image: image.into(), path: format!(r"C:\Apps\{image}"), ..Default::default() }),
        }
    }

    #[test]
    fn a_tree_ends_children_first_and_ignores_reused_parent_ids() {
        let p = [fake(10, 1, 100, "a"), fake(11, 10, 110, "b"), fake(12, 11, 120, "c"), fake(13, 10, 50, "older")];
        assert_eq!(tree(&p, p[0].key).iter().map(|k| k.pid).collect::<Vec<_>>(), [12, 11, 10]);
    }

    #[test]
    fn device_paths_become_drive_letters() {
        let d = [(r"\Device\HarddiskVolume1".to_string(), "D:".to_string()), (r"\Device\HarddiskVolume10".into(), "C:".into())];
        assert_eq!(dos_path(r"\Device\HarddiskVolume10\a.exe", &d), r"C:\a.exe");
        assert_eq!(dos_path("Registry", &d), "");
    }

    #[test]
    fn a_busy_window_of_our_own_is_listed_without_waiting() {
        use std::sync::mpsc::channel;
        use std::time::Duration;
        use windows::core::w;
        let (made, ready) = channel();
        let (finish, finished) = channel::<()>();
        let owner = std::thread::spawn(move || unsafe {
            // Off screen, and this thread never answers messages.
            let h = CreateWindowExW(WS_EX_NOACTIVATE, w!("STATIC"), w!("RustTask busy test"), WS_POPUP | WS_VISIBLE, -32000, -32000, 10, 10, None, None, None, None).unwrap();
            made.send(()).unwrap();
            _ = finished.recv();
            _ = DestroyWindow(h);
        });
        ready.recv().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || tx.send(app_windows()));
        let map = rx.recv_timeout(Duration::from_secs(5));
        drop(finish);
        owner.join().unwrap();
        assert_eq!(map.expect("waited on the busy window")[&std::process::id()].title, "RustTask busy test");
    }

    #[test]
    fn tracking_reuses_live_metadata_and_drops_stale_processes() {
        let mut ps = Processes::default();
        let pid = std::process::id();
        let list = ps.collect(1.0, 1, true);
        let me = list.iter().find(|p| p.pid() == pid).unwrap();
        let stale = ProcKey { pid, start: me.key.start - 1 };
        ps.tracked.insert(stale, Tracked {
            info: me.info.clone(), cpu_time: u64::MAX, io_bytes: u64::MAX, seen: ps.generation,
        });
        let next = ps.collect(1.0, 1, false);
        let still_here = next.iter().find(|p| p.key == me.key).unwrap();
        assert!(Arc::ptr_eq(&me.info, &still_here.info));
        assert!(!me.info.image.is_empty());
        assert!(!ps.tracked.contains_key(&stale));
        assert_eq!(ps.tracked.len(), next.len());
    }

    #[test]
    fn accounting_continues_when_display_details_are_skipped() {
        let mut ps = Processes::default();
        let mut previous = (0, 0);
        for (i, display) in [true, false, false, true].into_iter().enumerate() {
            let list = ps.collect(1.0, 1, display);
            let me = list.iter().find(|p| p.pid() == std::process::id()).unwrap();
            let now = (me.cpu_time, me.io_bytes);
            let expected = if i == 0 { (0, 0) } else { (now.0 - previous.0, now.1 - previous.1) };
            assert_eq!(me.delta, expected);
            assert_eq!(me.info.usage_key, me.info.path.to_lowercase());
            if !display { assert!(list.iter().all(|p| p.window.is_none() && !p.efficiency)); }
            previous = now;
        }
    }

    #[test]
    fn finds_this_process_with_its_details() {
        let mut ps = Processes::default();
        ps.sample(1.0, 8);
        let list = ps.sample(1.0, 8);
        let me = list.iter().find(|p| p.pid() == std::process::id()).unwrap();
        assert_eq!(me.info.path.to_lowercase(), std::env::current_exe().unwrap().to_string_lossy().to_lowercase());
        assert!(!me.info.user.is_empty() && !me.info.command.is_empty() && me.memory > 0 && me.threads > 0);
        assert!(!me.info.arch.is_empty() && me.priority() == "Normal", "{}", me.base_priority);
        assert!(list.iter().filter(|p| !p.info.path.is_empty()).count() > list.len() / 2);
    }
}
