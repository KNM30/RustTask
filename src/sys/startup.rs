//! What Windows starts at sign-in: Run keys, the Startup folders and packaged apps. Switching an
//! entry off writes the same `StartupApproved` record Task Manager writes; the entry itself stays.

use super::actions::Outcome;
use super::process::file_strings;
use super::win::*;
use std::path::Path;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, Interface, PCWSTR};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const PACKAGED: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

const REPOSITORY: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

#[derive(Clone, PartialEq, Debug)]
enum Switch {
    /// machine-wide?, StartupApproved subkey, value name
    Approved(bool, &'static str, String),
    /// full key of the startup task
    Packaged(String),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub publisher: String,
    pub path: String,
    pub command: String,
    pub source: &'static str,
    pub enabled: bool,
    switch: Switch,
}

impl Entry {
    pub fn machine_wide(&self) -> bool {
        matches!(self.switch, Switch::Approved(true, ..))
    }
}

fn root(machine: bool) -> HKEY {
    if machine { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER }
}

/// Even first byte: on. Odd: switched off. No record: on.
fn approved(record: Option<&[u8]>) -> bool {
    record.and_then(|d| d.first()).is_none_or(|b| b & 1 == 0)
}

pub fn list() -> Vec<Entry> {
    unsafe { _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut out = vec![];
    let is_on = |machine: bool, sub: &str, name: &str| {
        let r = Key::open(root(machine), &format!(r"{APPROVED}\{sub}"), KEY_READ).and_then(|k| k.get(name));
        approved(r.as_ref().map(|r| r.1.as_slice()))
    };
    for (machine, key, sub, source) in [
        (false, RUN, "Run", "Registry, this user"),
        (true, RUN, "Run", "Registry, all users"),
        (true, RUN32, "Run32", "Registry, all users"),
    ] {
        let Some(k) = Key::open(root(machine), key, KEY_READ) else { continue };
        for value in k.value_names().into_iter().filter(|n| !n.is_empty()) {
            let Some(command) = k.string(&value).filter(|c| !c.trim().is_empty()) else { continue };
            let (path, _) = split_command(&expand_env(&command), |p| Path::new(p).is_file());
            out.push(entry(&value, path, command, source, is_on(machine, sub, &value), Switch::Approved(machine, sub, value.clone())));
        }
    }
    for (machine, folder, source) in [(false, &FOLDERID_Startup, "Startup folder, this user"), (true, &FOLDERID_CommonStartup, "Startup folder, all users")] {
        let Some(dir) = known_folder(folder) else { continue };
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let file = f.file_name().to_string_lossy().into_owned();
            if file.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let full = f.path().to_string_lossy().into_owned();
            let target = if file.to_lowercase().ends_with(".lnk") { link_target(&full).unwrap_or(full.clone()) } else { full.clone() };
            let stem = f.path().file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(file.clone());
            out.push(entry(&stem, target, full, source, is_on(machine, "StartupFolder", &file), Switch::Approved(machine, "StartupFolder", file)));
        }
    }
    if let Some(k) = Key::open(HKEY_CURRENT_USER, PACKAGED, KEY_READ) {
        let titles = package_titles();
        for family in k.subkeys() {
            let Some(p) = Key::open(HKEY_CURRENT_USER, &format!(r"{PACKAGED}\{family}"), KEY_READ) else { continue };
            for task in p.subkeys() {
                let full = format!(r"{PACKAGED}\{family}\{task}");
                let Some(state) = Key::open(HKEY_CURRENT_USER, &full, KEY_READ).and_then(|t| t.dword("State")) else { continue };
                out.push(Entry {
                    name: titles.get(&family).cloned().unwrap_or_else(|| package_name(&family)),
                    publisher: String::new(),
                    path: String::new(),
                    command: format!("{family} ({task})"),
                    source: "Store app",
                    // 2 = on, 4 = on by policy
                    enabled: state == 2 || state == 4,
                    switch: Switch::Packaged(full),
                });
            }
        }
    }
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

fn entry(name: &str, path: String, command: String, source: &'static str, enabled: bool, switch: Switch) -> Entry {
    let (description, publisher) = file_strings(&path);
    Entry { name: if description.trim().is_empty() { name.into() } else { description.trim().into() }, publisher, path, command, source, enabled, switch }
}

/// `Name_1.2.3.4_x64__hash` → `Name_hash`
fn family_of(full: &str) -> Option<String> {
    Some(format!("{}_{}", full.split('_').next()?, full.rsplit('_').next()?))
}

/// The names Start shows, by package family.
fn package_titles() -> std::collections::HashMap<String, String> {
    let Some(k) = Key::open(HKEY_CURRENT_USER, REPOSITORY, KEY_READ) else { return Default::default() };
    let title = |full: &str| -> Option<String> {
        let raw = Key::open(HKEY_CURRENT_USER, &format!(r"{REPOSITORY}\{full}"), KEY_READ)?.string("DisplayName")?;
        if !raw.starts_with('@') {
            return Some(raw);
        }
        let mut buf = [0u16; 256];
        unsafe { SHLoadIndirectString(PCWSTR(wide(&raw).as_ptr()), &mut buf, None) }.ok()?;
        Some(from_wide(&buf))
    };
    k.subkeys().iter().filter_map(|f| Some((family_of(f)?, title(f).filter(|t| !t.is_empty() && !t.starts_with("ms-resource:"))?))).collect()
}

/// `Microsoft.WindowsTerminal_8wekyb3d8bbwe` → `WindowsTerminal`
fn package_name(family: &str) -> String {
    let id = family.split('_').next().unwrap_or(family);
    let last = id.rsplit('.').next().unwrap_or(id);
    if last.len() > 2 { last.into() } else { id.into() }
}

fn known_folder(id: &GUID) -> Option<String> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = from_pwstr(p);
        CoTaskMemFree(Some(p.0 as _));
        Some(s)
    }
}

fn link_target(lnk: &str) -> Option<String> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(PCWSTR(wide(lnk).as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        l.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        Some(from_wide(&buf)).filter(|s| !s.is_empty())
    }
}

fn record(enabled: bool, now: u64) -> [u8; 12] {
    let mut d = [0u8; 12];
    d[0] = if enabled { 2 } else { 3 };
    if !enabled {
        // when it was switched off
        d[4..].copy_from_slice(&now.to_le_bytes());
    }
    d
}

pub fn set_enabled(e: &Entry, on: bool) -> Outcome {
    match &e.switch {
        Switch::Approved(machine, sub, value) => {
            let t = unsafe { GetSystemTimeAsFileTime() };
            let now = (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
            Key::create(root(*machine), &format!(r"{APPROVED}\{sub}")).and_then(|k| k.set(value, REG_BINARY, &record(on, now))).map_err(|e| explain(&e))?;
        }
        Switch::Packaged(key) => {
            let state = if on { 2u32 } else { 1 };
            Key::create(HKEY_CURRENT_USER, key).and_then(|k| k.set("State", REG_DWORD, &state.to_le_bytes())).map_err(|e| explain(&e))?;
        }
    }
    Ok(format!("{} {} at sign-in", e.name, if on { "will start" } else { "won't start" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_machine_startup_switches_affect_all_users() {
        let mut e = Entry {
            name: "Test".into(), publisher: String::new(), path: String::new(), command: String::new(),
            source: "Run", enabled: true, switch: Switch::Approved(true, "Run", "Test".into()),
        };
        assert!(e.machine_wide());
        e.switch = Switch::Approved(false, "Run", "Test".into());
        assert!(!e.machine_wide());
        e.switch = Switch::Packaged("Test".into());
        assert!(!e.machine_wide());
    }

    #[test]
    fn records_match_what_task_manager_writes() {
        assert!(approved(None) && approved(Some(&[2])) && approved(Some(&[6])));
        assert!(!approved(Some(&[3])) && !approved(Some(&[7])));
        assert!(approved(Some(&record(true, 9))) && !approved(Some(&record(false, 9))));
        assert_eq!(record(false, 0x0102)[4..6], [2, 1]);
    }

    #[test]
    fn package_families_become_names() {
        assert_eq!(package_name("Microsoft.WindowsTerminal_8wekyb3d8bbwe"), "WindowsTerminal");
        assert_eq!(family_of("Microsoft.X_1.2.0.0_x64__8wek").unwrap(), "Microsoft.X_8wek");
        assert_eq!(package_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0"), "SpotifyMusic");
    }

    #[test]
    fn listing_only_reads() {
        for e in list() {
            assert!(!e.name.is_empty() && !e.command.is_empty(), "{e:?}");
        }
    }
}
