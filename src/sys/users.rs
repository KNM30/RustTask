use super::actions::Outcome;
use super::win::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::core::PWSTR;

#[derive(Clone)]
pub struct Session {
    pub id: u32,
    pub user: String,
    pub state: &'static str,
}

fn query(id: u32, class: WTS_INFO_CLASS) -> String {
    unsafe {
        let (mut p, mut n) = (PWSTR::null(), 0);
        if WTSQuerySessionInformationW(None, id, class, &mut p, &mut n).is_err() {
            return String::new();
        }
        let s = from_pwstr(p);
        WTSFreeMemory(p.0 as _);
        s
    }
}

/// Sessions somebody is signed in to.
pub fn sessions() -> Vec<Session> {
    unsafe {
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        if WTSEnumerateSessionsW(None, 0, 1, &mut p, &mut n).is_err() {
            return vec![];
        }
        let out = std::slice::from_raw_parts(p, n as usize)
            .iter()
            .map(|s| Session {
                id: s.SessionId,
                user: query(s.SessionId, WTSUserName),
                state: if s.State == WTSActive { "Active" } else if s.State == WTSDisconnected { "Disconnected" } else { "" },
            })
            .filter(|s| !s.user.is_empty())
            .collect();
        WTSFreeMemory(p as _);
        out
    }
}

pub fn disconnect(id: u32) -> Outcome {
    unsafe { WTSDisconnectSession(None, id, false) }.map_err(|e| explain(&e))?;
    Ok("Disconnected".into())
}

pub fn sign_off(id: u32) -> Outcome {
    unsafe { WTSLogoffSession(None, id, false) }.map_err(|e| explain(&e))?;
    Ok("Signing out".into())
}
