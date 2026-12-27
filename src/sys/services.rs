use super::actions::Outcome;
use super::win::*;
use std::time::{Duration, Instant};
use windows::Win32::System::Services::*;
use windows::core::PCWSTR;

#[derive(Clone, PartialEq)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub pid: u32,
    pub state: &'static str,
    pub group: String,
}

struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe { _ = CloseServiceHandle(self.0) }
    }
}

fn manager(access: u32) -> windows::core::Result<Sc> {
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access).map(Sc) }
}

fn state(s: SERVICE_STATUS_CURRENT_STATE) -> &'static str {
    match s {
        SERVICE_RUNNING => "Running",
        SERVICE_STOPPED => "Stopped",
        SERVICE_START_PENDING => "Starting",
        SERVICE_STOP_PENDING => "Stopping",
        SERVICE_PAUSED | SERVICE_PAUSE_PENDING => "Paused",
        SERVICE_CONTINUE_PENDING => "Resuming",
        _ => "",
    }
}

#[derive(Default)]
pub struct Cache {
    groups: std::collections::HashMap<String, String>,
    buf: Vec<u64>,
}

pub fn list(Cache { groups, buf }: &mut Cache) -> Vec<Service> {
    let Ok(scm) = manager(SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT) else { return vec![] };
    if buf.is_empty() { buf.resize(32 * 1024, 0); }
    let (mut need, mut count) = (0, 0);
    loop {
        let bytes = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 8) };
        let r = unsafe { EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(bytes), &mut need, &mut count, None, PCWSTR::null()) };
        match r {
            Ok(()) => break,
            Err(e) if e.code() == windows::Win32::Foundation::ERROR_MORE_DATA.to_hresult() => buf.resize(buf.len() + need as usize / 8 + 1024, 0),
            Err(_) => return vec![],
        }
    }
    let rows = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize) };
    rows.iter()
        .map(|r| unsafe {
            let name = from_pwstr(r.lpServiceName);
            let group = groups.entry(name.clone()).or_insert_with(|| host_group(&scm, &name)).clone();
            Service { display: from_pwstr(r.lpDisplayName), pid: r.ServiceStatusProcess.dwProcessId, state: state(r.ServiceStatusProcess.dwCurrentState), group, name }
        })
        .collect()
}

/// The `-k` group of a service that runs inside svchost.
fn host_group(scm: &Sc, name: &str) -> String {
    unsafe {
        let Ok(s) = OpenServiceW(scm.0, PCWSTR(wide(name).as_ptr()), SERVICE_QUERY_CONFIG).map(Sc) else { return String::new() };
        let mut buf = [0u64; 1024];
        if QueryServiceConfigW(s.0, Some(buf.as_mut_ptr() as _), size_of_val(&buf) as u32, &mut 0).is_err() {
            return String::new();
        }
        let cmd = from_pwstr((*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW)).lpBinaryPathName);
        let mut words = cmd.split_whitespace();
        words.find(|w| *w == "-k").and_then(|_| words.next()).unwrap_or("").to_string()
    }
}

fn wait_for(s: &Sc, want: SERVICE_STATUS_CURRENT_STATE) -> Result<(), String> {
    let t = Instant::now();
    loop {
        let mut st = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(s.0, &mut st) }.map_err(|e| explain(&e))?;
        if st.dwCurrentState == want {
            return Ok(());
        }
        if want == SERVICE_RUNNING && st.dwCurrentState == SERVICE_STOPPED {
            return Err("The service stopped again right after it started.".into());
        }
        if t.elapsed() > Duration::from_secs(20) {
            return Err("The service didn't answer in time.".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Op {
    Start,
    Stop,
    Restart,
}

impl Op {
    fn access(self) -> u32 {
        SERVICE_QUERY_STATUS | match self {
            Op::Start => SERVICE_START,
            Op::Stop => SERVICE_STOP,
            Op::Restart => SERVICE_START | SERVICE_STOP,
        }
    }
}

pub fn control(name: &str, op: Op) -> Outcome {
    let start = op != Op::Stop;
    let stop = op != Op::Start;
    let scm = manager(SC_MANAGER_CONNECT).map_err(|e| explain(&e))?;
    let s = unsafe { OpenServiceW(scm.0, PCWSTR(wide(name).as_ptr()), op.access()) }.map(Sc).map_err(|e| explain(&e))?;
    if stop {
        let mut st = SERVICE_STATUS::default();
        unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut st) }.map_err(|e| explain(&e))?;
        wait_for(&s, SERVICE_STOPPED)?;
    }
    if start {
        unsafe { StartServiceW(s.0, None) }.map_err(|e| explain(&e))?;
        wait_for(&s, SERVICE_RUNNING)?;
    }
    Ok(format!("{} {name}", match op { Op::Start => "Started", Op::Stop => "Stopped", Op::Restart => "Restarted" }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn service_access_is_limited_to_the_requested_operation() {
        use super::*;
        assert_eq!(Op::Start.access(), SERVICE_QUERY_STATUS | SERVICE_START);
        assert_eq!(Op::Stop.access(), SERVICE_QUERY_STATUS | SERVICE_STOP);
        assert_eq!(Op::Restart.access(), SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP);
    }

    #[test]
    fn lists_services_with_state_and_group() {
        let l = super::list(&mut Default::default());
        let rpc = l.iter().find(|s| s.name.eq_ignore_ascii_case("RpcSs")).unwrap();
        assert!(rpc.state == "Running" && rpc.pid > 0 && !rpc.display.is_empty() && !rpc.group.is_empty());
        assert!(l.iter().any(|s| s.state == "Stopped" && s.pid == 0));
    }
}
