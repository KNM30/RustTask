//! Network traffic per process. Windows only reports it through an event trace, and only to
//! administrators, so without those rights there is simply no reading.

use super::win::*;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use windows::Win32::System::Diagnostics::Etw::*;
use windows::core::{GUID, PCWSTR, PWSTR};

const SESSION: &str = "RustTask network";
/// Microsoft-Windows-Kernel-Network
const PROVIDER: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);

static BYTES: LazyLock<Mutex<HashMap<u32, u64>>> = LazyLock::new(Default::default);

#[repr(C)]
struct Props {
    p: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn props() -> Props {
    let mut x = Props { p: Default::default(), name: [0; 64] };
    x.p.Wnode.BufferSize = size_of::<Props>() as u32;
    x.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    x.p.Wnode.ClientContext = 1;
    x.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    x.p.FlushTimer = 1;
    x.p.LoggerNameOffset = std::mem::offset_of!(Props, name) as u32;
    x
}

unsafe extern "system" fn on_event(e: *mut EVENT_RECORD) {
    unsafe {
        let e = &*e;
        // send and receive, TCP and UDP, over IPv4 and IPv6; each begins with process id and size
        if matches!(e.EventHeader.EventDescriptor.Id, 10 | 11 | 26 | 27 | 42 | 43 | 58 | 59) && e.UserDataLength >= 8 {
            let d = e.UserData as *const u32;
            *BYTES.lock().unwrap().entry(d.read_unaligned()).or_default() += d.add(1).read_unaligned() as u64;
        }
    }
}

/// True when the trace is running.
pub fn start() -> bool {
    stop(); // one left behind by a crash
    unsafe {
        let name = wide(SESSION);
        let mut h = CONTROLTRACE_HANDLE::default();
        let mut p = props();
        if StartTraceW(&mut h, PCWSTR(name.as_ptr()), &mut p.p).is_err() {
            return false;
        }
        if EnableTraceEx2(h, &PROVIDER, EVENT_CONTROL_CODE_ENABLE_PROVIDER.0, 4, 0x30, 0, 0, None).is_err() {
            stop();
            return false;
        }
    }
    std::thread::spawn(|| unsafe {
        let mut name = wide(SESSION);
        let mut log = EVENT_TRACE_LOGFILEW { LoggerName: PWSTR(name.as_mut_ptr()), ..Default::default() };
        log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(on_event);
        let t = OpenTraceW(&mut log);
        if t.Value != u64::MAX {
            // returns when the session is stopped
            _ = ProcessTrace(&[t], None, None);
            _ = CloseTrace(t);
        }
    });
    true
}

pub fn stop() {
    unsafe { _ = ControlTraceW(Default::default(), PCWSTR(wide(SESSION).as_ptr()), &mut props().p, EVENT_TRACE_CONTROL_STOP) }
}

/// Bytes per process since the last call.
pub fn take() -> HashMap<u32, u64> {
    std::mem::take(&mut *BYTES.lock().unwrap())
}
