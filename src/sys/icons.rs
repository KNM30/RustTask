//! Program icons, loaded on their own thread because Explorer's extractor may touch the disk.

use super::win::wide;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

pub struct Pixels {
    pub size: usize,
    pub rgba: Vec<u8>,
}

pub struct Icons {
    ask: Sender<String>,
    got: Receiver<(String, Option<Pixels>)>,
    cache: RefCell<HashMap<String, Option<egui::TextureHandle>>>,
}

impl Icons {
    pub fn new(ctx: egui::Context) -> Self {
        let (ask, asked) = channel::<String>();
        let (give, got) = channel();
        std::thread::spawn(move || {
            unsafe { _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            for path in asked {
                let icon = load(&path);
                if give.send((path, icon)).is_err() {
                    break;
                }
                // Icons arrive in bursts; a short delay draws several at once.
                ctx.request_repaint_after(Duration::from_millis(30));
            }
        });
        Icons { ask, got, cache: RefCell::default() }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((path, icon)) = self.got.try_recv() {
            let t = icon.map(|i| ctx.load_texture(&path, egui::ColorImage::from_rgba_unmultiplied([i.size; 2], &i.rgba), egui::TextureOptions::LINEAR));
            self.cache.get_mut().insert(path, t);
        }
    }

    /// Loads the icon on first use, so ask only for rows that are drawn.
    pub fn get(&self, path: &str) -> Option<egui::TextureId> {
        if path.is_empty() {
            return None;
        }
        let mut cache = self.cache.borrow_mut();
        if let Some(t) = cache.get(path) {
            return t.as_ref().map(|t| t.id());
        }
        cache.insert(path.into(), None);
        _ = self.ask.send(path.into());
        None
    }
}

fn load(path: &str) -> Option<Pixels> {
    unsafe {
        let mut i = SHFILEINFOW::default();
        if SHGetFileInfoW(PCWSTR(wide(path).as_ptr()), FILE_ATTRIBUTE_NORMAL, Some(&mut i), size_of_val(&i) as u32, SHGFI_ICON | SHGFI_LARGEICON) == 0 || i.hIcon.is_invalid() {
            return None;
        }
        let p = pixels(i.hIcon);
        _ = DestroyIcon(i.hIcon);
        p
    }
}

unsafe fn pixels(icon: HICON) -> Option<Pixels> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(info.hbmColor.into(), size_of_val(&bm) as i32, Some(&mut bm as *mut _ as _));
        let size = bm.bmWidth;
        let read = |b: HBITMAP| -> Option<Vec<u8>> {
            let mut out = vec![0u8; (size * size * 4) as usize];
            let mut head = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size, biHeight: -size, biPlanes: 1, biBitCount: 32, ..Default::default() },
                ..Default::default()
            };
            let dc = GetDC(None);
            let n = GetDIBits(dc, b, 0, size as u32, Some(out.as_mut_ptr() as _), &mut head, DIB_RGB_COLORS);
            ReleaseDC(None, dc);
            (n > 0).then_some(out)
        };
        let color = (size > 0 && bm.bmHeight == size).then(|| read(info.hbmColor)).flatten();
        let mask = if size > 0 { read(info.hbmMask) } else { None };
        _ = DeleteObject(info.hbmColor.into());
        _ = DeleteObject(info.hbmMask.into());
        let mut rgba = color?;
        // Old icons have no alpha channel; their mask says what is see-through.
        let opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
        for (n, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            p.swap(0, 2);
            if opaque {
                p[3] = if mask.as_ref().is_some_and(|m| m[n * 4] != 0) { 0 } else { 255 };
            }
        }
        Some(Pixels { size: size as usize, rgba })
    }
}

#[cfg(test)]
impl Icons {
    pub fn asked(&self) -> usize {
        self.cache.borrow().len()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn explorer_has_an_icon() {
        let p = super::load(r"C:\Windows\explorer.exe").unwrap();
        assert_eq!(p.rgba.len(), p.size * p.size * 4);
        assert!(p.rgba.chunks(4).any(|c| c[3] > 200) && p.rgba.chunks(4).any(|c| c[3] < 50));
    }
}
