//! Things done to other processes. Every call checks the start time first, so a reused process id
//! never ends the wrong program.

use super::process::{ProcKey, efficiency_mode};
use super::win::*;
use std::path::Path;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

pub type Outcome = Result<String, String>;

fn open(key: ProcKey, access: PROCESS_ACCESS_RIGHTS) -> Result<Handle, String> {
    let h = open_process(key.pid, access | PROCESS_QUERY_LIMITED_INFORMATION).map_err(|e| {
        if e.code() == ERROR_INVALID_PARAMETER.to_hresult() { "That process has already ended.".into() } else { explain(&e) }
    })?;
    let (mut c, mut e, mut k, mut u) = Default::default();
    unsafe { GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u) }.map_err(|e| explain(&e))?;
    let start = ((c.dwHighDateTime as i64) << 32) | c.dwLowDateTime as i64;
    if start != key.start { Err("That process has already ended.".into()) } else { Ok(h) }
}

/// Ending one of these stops Windows itself.
pub fn is_critical(key: ProcKey) -> bool {
    if key.pid <= 4 {
        return true;
    }
    let mut c = BOOL(0);
    open_process(key.pid, PROCESS_QUERY_LIMITED_INFORMATION).is_ok_and(|h| unsafe { IsProcessCritical(h.0, &mut c) }.is_ok() && c.as_bool())
}

pub fn end(keys: &[ProcKey], name: &str) -> Outcome {
    let mut failed = None;
    let mut ended = 0;
    for &k in keys {
        let r = open(k, PROCESS_TERMINATE).and_then(|h| unsafe { TerminateProcess(h.0, 1) }.map_err(|e| explain(&e)));
        match r {
            Ok(()) => ended += 1,
            // Children often exit by themselves once their parent is gone.
            Err(e) if e.contains("already ended") => {}
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) if ended > 0 => Err(format!("Ended {ended} of {} processes. {e}", keys.len())),
        Some(e) => Err(format!("Couldn't end {name}. {e}")),
        None => Ok(format!("Ended {name}")),
    }
}

pub const PRIORITIES: [(&str, PROCESS_CREATION_FLAGS); 6] = [
    ("Realtime", REALTIME_PRIORITY_CLASS),
    ("High", HIGH_PRIORITY_CLASS),
    ("Above normal", ABOVE_NORMAL_PRIORITY_CLASS),
    ("Normal", NORMAL_PRIORITY_CLASS),
    ("Below normal", BELOW_NORMAL_PRIORITY_CLASS),
    ("Low", IDLE_PRIORITY_CLASS),
];

pub fn set_priority(key: ProcKey, index: usize) -> Outcome {
    let (label, class) = PRIORITIES[index];
    let h = open(key, PROCESS_SET_INFORMATION)?;
    unsafe { SetPriorityClass(h.0, class) }.map_err(|e| explain(&e))?;
    // Without the privilege for Realtime, Windows quietly settles for High.
    let got = unsafe { GetPriorityClass(h.0) };
    let got = PRIORITIES.iter().find(|p| p.1.0 == got).map_or(label, |p| p.0);
    if got == label { Ok(format!("Priority set to {label}")) } else { Err(format!("Windows set the priority to {got}. {label} needs administrator rights.")) }
}

pub fn set_efficiency(keys: &[ProcKey], on: bool) -> Outcome {
    let mut result = Ok(if on { "Efficiency mode on" } else { "Efficiency mode off" }.to_string());
    for &k in keys {
        let one = || -> Result<(), String> {
            let h = open(k, PROCESS_SET_INFORMATION)?;
            let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
            let s = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: if on { speed } else { 0 },
                StateMask: if on { speed } else { 0 },
            };
            unsafe {
                SetPriorityClass(h.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }).map_err(|e| explain(&e))?;
                SetProcessInformation(h.0, ProcessPowerThrottling, &s as *const _ as _, size_of_val(&s) as u32).map_err(|e| explain(&e))?;
            }
            if efficiency_mode(h.0) == on { Ok(()) } else { Err("Windows didn't apply efficiency mode.".into()) }
        };
        if let Err(e) = one() {
            result = Err(e);
        }
    }
    result
}

/// (process mask, system mask)
pub fn affinity(key: ProcKey) -> Result<(usize, usize), String> {
    let h = open(key, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut p, mut s) = (0, 0);
    unsafe { GetProcessAffinityMask(h.0, &mut p, &mut s) }.map_err(|e| explain(&e))?;
    Ok((p, s))
}

pub fn set_affinity(key: ProcKey, mask: usize) -> Outcome {
    let h = open(key, PROCESS_SET_INFORMATION)?;
    unsafe { SetProcessAffinityMask(h.0, mask) }.map_err(|e| explain(&e))?;
    Ok(format!("Affinity set to {} processors", mask.count_ones()))
}

/// Writes a full memory dump to the temp folder and shows it in Explorer.
pub fn dump(key: ProcKey, image: &str) -> Outcome {
    let h = open(key, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE)?;
    let stem = image.trim_end_matches(".exe");
    let path = (0..).map(|n| std::env::temp_dir().join(if n == 0 { format!("{stem}.DMP") } else { format!("{stem} ({n}).DMP") })).find(|p| !p.exists()).unwrap();
    let text = path.to_string_lossy().into_owned();
    let written = unsafe {
        let f = CreateFileW(PCWSTR(wide(&text).as_ptr()), GENERIC_WRITE.0, FILE_SHARE_NONE, None, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, None).map_err(|e| explain(&e))?;
        let f = Handle(f);
        MiniDumpWriteDump(h.0, key.pid, f.0, MiniDumpWithFullMemory | MiniDumpWithHandleData | MiniDumpWithThreadInfo | MiniDumpWithUnloadedModules, None, None, None)
    };
    if let Err(e) = written {
        _ = std::fs::remove_file(&path);
        return Err(format!("Couldn't write the dump. {}", explain(&e)));
    }
    _ = show_in_explorer(&text);
    Ok(format!("Dump saved to {text}"))
}

pub fn switch_to(hwnd: isize) {
    unsafe { SwitchToThisWindow(HWND(hwnd as _), true) }
}

fn shell(verb: PCWSTR, file: &str, args: &str) -> Result<(), String> {
    let (f, a) = (wide(file), wide(args));
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let r = unsafe { ShellExecuteW(None, verb, PCWSTR(f.as_ptr()), PCWSTR(a.as_ptr()), PCWSTR(wide(&home).as_ptr()), SW_SHOWNORMAL) };
    match r.0 as usize {
        33.. => Ok(()),
        2 | 3 => Err(format!("Windows can't find “{file}”.")),
        5 => Err("Access denied, or the request was cancelled.".into()),
        n => Err(format!("Windows couldn't open “{file}” (code {n}).")),
    }
}

pub fn show_in_explorer(path: &str) -> Outcome {
    shell(w!("open"), "explorer.exe", &format!("/select,\"{path}\""))?;
    Ok(String::new())
}

pub fn open_target(target: &str) -> Outcome {
    shell(w!("open"), target, "")?;
    Ok(String::new())
}

pub fn search_online(image: &str, description: &str) -> Outcome {
    let q: String = format!("{image} {description}").bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    open_target(&format!("https://www.bing.com/search?q={q}"))
}

/// Needs a thread with a message loop, so call it from the UI thread.
pub fn properties(path: &str) -> Outcome {
    let p = wide(path);
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        lpVerb: w!("properties"),
        lpFile: PCWSTR(p.as_ptr()),
        nShow: SW_SHOW.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut i) }.map_err(|e| explain(&e))?;
    Ok(String::new())
}

pub fn run(command: &str, admin: bool) -> Outcome {
    let command = expand_env(command.trim());
    let (file, args) = split_command(&command, |p| Path::new(p).exists());
    shell(if admin { w!("runas") } else { PCWSTR::null() }, &file, &args)?;
    Ok(format!("Started {file}"))
}

/// Starts an elevated copy that takes over from this one.
pub fn restart_as_admin() -> Outcome {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    shell(w!("runas"), &exe.to_string_lossy(), "--replace")?;
    Ok(String::new())
}

/// Explorer comes back by itself after it is ended; start it only if it doesn't.
pub fn restart_explorer(keys: &[ProcKey]) -> Outcome {
    end(keys, "Windows Explorer")?;
    std::thread::sleep(std::time::Duration::from_millis(1500));
    if unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.is_err() {
        shell(PCWSTR::null(), "explorer.exe", "")?;
    }
    Ok("Restarted Windows Explorer".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::process::Processes;
    use std::os::windows::process::CommandExt;

    /// A harmless child process for the tests to act on.
    fn child() -> (std::process::Child, ProcKey) {
        let c = std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).spawn().unwrap();
        let key = Processes::default().sample(1.0, 1).iter().find(|p| p.pid() == c.id()).unwrap().key;
        (c, key)
    }

    #[test]
    fn ends_only_the_process_that_was_meant() {
        let (mut c, key) = child();
        assert!(end(&[ProcKey { start: key.start - 1, ..key }], "x").is_ok());
        assert!(c.try_wait().unwrap().is_none(), "a stale key must not end anything");
        end(&[key], "x").unwrap();
        assert_eq!(c.wait().unwrap().code(), Some(1));
    }

    #[test]
    fn priority_affinity_and_efficiency_round_trip() {
        let (mut c, key) = child();
        let read = |k: ProcKey| Processes::default().sample(1.0, 1).into_iter().find(|p| p.key == k).unwrap();
        set_priority(key, 4).unwrap();
        assert_eq!(read(key).priority(), "Below normal");
        set_affinity(key, 1).unwrap();
        assert_eq!(affinity(key).unwrap().0, 1);
        set_efficiency(&[key], true).unwrap();
        assert!(read(key).efficiency);
        set_efficiency(&[key], false).unwrap();
        assert!(!read(key).efficiency);
        c.kill().unwrap();
        c.wait().unwrap();
    }

    #[test]
    fn knows_what_windows_cannot_live_without() {
        assert!(is_critical(ProcKey { pid: 4, start: 0 }));
        assert!(!is_critical(ProcKey { pid: std::process::id(), start: 0 }));
    }
}
