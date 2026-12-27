//! Small safe wrappers shared by the rest of `sys`.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, PWSTR};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// UTF-16 up to the first NUL.
pub fn from_wide(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

/// # Safety
/// `p` must be null or point at a NUL-terminated string.
pub unsafe fn from_pwstr(p: PWSTR) -> String {
    if p.is_null() { String::new() } else { unsafe { String::from_utf16_lossy(p.as_wide()) } }
}

pub struct Handle(pub HANDLE);
// A kernel handle may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe { _ = CloseHandle(self.0) }
        }
    }
}

pub fn open_process(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> windows::core::Result<Handle> {
    unsafe { OpenProcess(access, false, pid).map(Handle) }
}

pub fn token_elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let token = Handle(token);
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0;
        GetTokenInformation(token.0, TokenElevation, Some(&mut e as *mut _ as _), size_of_val(&e) as u32, &mut n).ok()?;
        Some(e.TokenIsElevated != 0)
    }
}

pub fn is_elevated() -> bool {
    static E: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *E.get_or_init(|| token_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false))
}

/// Lets an elevated RustTask look at processes of other accounts, as Task Manager does.
pub fn enable_debug_privilege() {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token).is_err() {
            return;
        }
        let token = Handle(token);
        let mut tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(None, SE_DEBUG_NAME, &mut tp.Privileges[0].Luid).is_ok() {
            _ = AdjustTokenPrivileges(token.0, false, Some(&tp), 0, None, None);
        }
    }
}

/// A Windows error as one readable sentence.
pub fn explain(e: &windows::core::Error) -> String {
    if e.code() == E_ACCESSDENIED || e.code() == ERROR_ACCESS_DENIED.to_hresult() {
        return if is_elevated() {
            "Windows denied access. This item is protected.".into()
        } else {
            "Access denied. Restart RustTask as administrator to do this.".into()
        };
    }
    let m = e.message();
    if m.is_empty() { format!("Windows error {:#010x}", e.code().0) } else { m }
}

/// A file mapped read-only for as long as RustTask runs. Windows shares its pages with every other
/// program that maps it, and loads only those that are used.
pub fn map_file(path: &Path) -> Option<&'static [u8]> {
    unsafe {
        // Without FILE_SHARE_WRITE nobody can change the bytes while the handle is open, so it stays open.
        let file = CreateFileW(PCWSTR(wide(path.to_str()?).as_ptr()), GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_DELETE, None, OPEN_EXISTING, Default::default(), None).map(Handle).ok()?;
        let mut len = 0;
        GetFileSizeEx(file.0, &mut len).ok()?;
        let section = CreateFileMappingW(file.0, None, PAGE_READONLY, 0, 0, PCWSTR::null()).map(Handle).ok()?;
        let view = MapViewOfFile(section.0, FILE_MAP_READ, 0, 0, 0);
        if view.Value.is_null() {
            return None;
        }
        std::mem::forget(file);
        Some(std::slice::from_raw_parts(view.Value as *const u8, len as usize))
    }
}

pub fn data_dir() -> PathBuf {
    let dir = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("RustTask");
    _ = std::fs::create_dir_all(&dir);
    dir
}

pub struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { _ = RegCloseKey(self.0) }
    }
}

impl Key {
    pub fn open(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Option<Key> {
        let mut k = HKEY::default();
        unsafe { RegOpenKeyExW(root, PCWSTR(wide(path).as_ptr()), None, access, &mut k).is_ok().then_some(Key(k)) }
    }

    pub fn create(root: HKEY, path: &str) -> windows::core::Result<Key> {
        let mut k = HKEY::default();
        unsafe {
            RegCreateKeyExW(root, PCWSTR(wide(path).as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_READ | KEY_WRITE, None, &mut k, None).ok()?;
        }
        Ok(Key(k))
    }

    pub fn get(&self, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
        let name = wide(name);
        unsafe {
            let (mut ty, mut len) = (REG_VALUE_TYPE::default(), 0u32);
            RegQueryValueExW(self.0, PCWSTR(name.as_ptr()), None, Some(&mut ty), None, Some(&mut len)).ok().ok()?;
            let mut data = vec![0u8; len as usize];
            RegQueryValueExW(self.0, PCWSTR(name.as_ptr()), None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut len)).ok().ok()?;
            data.truncate(len as usize);
            Some((ty, data))
        }
    }

    pub fn string(&self, name: &str) -> Option<String> {
        let (ty, d) = self.get(name)?;
        (ty == REG_SZ || ty == REG_EXPAND_SZ).then(|| from_wide(&d.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()))
    }

    pub fn dword(&self, name: &str) -> Option<u32> {
        let (ty, d) = self.get(name)?;
        (ty == REG_DWORD && d.len() >= 4).then(|| u32::from_le_bytes([d[0], d[1], d[2], d[3]]))
    }

    pub fn set(&self, name: &str, ty: REG_VALUE_TYPE, data: &[u8]) -> windows::core::Result<()> {
        unsafe { RegSetValueExW(self.0, PCWSTR(wide(name).as_ptr()), None, ty, Some(data)).ok() }
    }

    pub fn value_names(&self) -> Vec<String> {
        let mut out = vec![];
        let mut buf = vec![0u16; 16384];
        for i in 0.. {
            let mut len = buf.len() as u32;
            if unsafe { RegEnumValueW(self.0, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) }.is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }

    pub fn subkeys(&self) -> Vec<String> {
        let mut out = vec![];
        let mut buf = [0u16; 256];
        for i in 0.. {
            let mut len = buf.len() as u32;
            if unsafe { RegEnumKeyExW(self.0, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) }.is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }
}

/// Expands `%SystemRoot%` and friends.
pub fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        let Some(len) = rest[a + 1..].find('%') else { break };
        let name = &rest[a + 1..a + 1 + len];
        match std::env::var(name) {
            Ok(v) if !name.is_empty() => {
                out += &rest[..a];
                out += &v;
                rest = &rest[a + len + 2..];
            }
            _ => {
                out += &rest[..a + 1];
                rest = &rest[a + 1..];
            }
        }
    }
    out + rest
}

/// Splits a command line into its program and arguments. Unquoted paths may contain spaces,
/// so the longest prefix that `exists` wins.
pub fn split_command(cmd: &str, exists: impl Fn(&str) -> bool) -> (String, String) {
    let cmd = cmd.trim();
    if let Some(r) = cmd.strip_prefix('"') {
        let end = r.find('"').unwrap_or(r.len());
        return (r[..end].into(), r[(end + 1).min(r.len())..].trim().into());
    }
    let mut ends: Vec<usize> = cmd.match_indices(' ').map(|(i, _)| i).collect();
    let first = ends.first().copied().unwrap_or(cmd.len());
    ends.push(cmd.len());
    for &e in ends.iter().rev() {
        if exists(&cmd[..e]) {
            return (cmd[..e].into(), cmd[e..].trim().into());
        }
    }
    (cmd[..first].into(), cmd[first..].trim().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_split_at_quotes_existing_paths_or_the_first_space() {
        let none = |_: &str| false;
        assert_eq!(split_command(r#""C:\a b\c.exe" -x 1"#, none), (r"C:\a b\c.exe".into(), "-x 1".into()));
        assert_eq!(split_command(r"C:\a b\c.exe -x", |p| p == r"C:\a b\c.exe"), (r"C:\a b\c.exe".into(), "-x".into()));
        assert_eq!(split_command("notepad file.txt", none), ("notepad".into(), "file.txt".into()));
        assert_eq!(split_command("cmd", none), ("cmd".into(), "".into()));
        assert_eq!(split_command("\"open", none), ("open".into(), "".into()));
    }

    #[test]
    fn a_mapped_file_has_the_bytes_of_the_file() {
        let font = PathBuf::from(expand_env(r"%SystemRoot%\Fonts\segoeui.ttf"));
        assert!(map_file(&font).unwrap() == std::fs::read(&font).unwrap());
        assert!(map_file(Path::new(r"C:\no such file")).is_none());
    }

    #[test]
    fn unknown_variables_are_left_alone() {
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(expand_env(r"%SystemRoot%\x"), format!(r"{root}\x"));
        assert_eq!(expand_env("100% %nope_zz% done"), "100% %nope_zz% done");
    }
}
