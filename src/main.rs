#![cfg_attr(not(test), windows_subsystem = "windows")]

mod settings;
mod sys;
mod ui;

use eframe::egui;
use settings::Page;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const TITLE: &str = "RustTask";

/// False when another RustTask is open; that one is brought forward instead.
fn only_instance(replace: bool) -> bool {
    unsafe {
        // Owned until this process ends.
        let Ok(m) = CreateMutexW(None, true, w!("Local\\RustTask")) else { return true };
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return true;
        }
        if replace {
            // The copy that started this one is closing.
            WaitForSingleObject(m, 5000);
            return true;
        }
        if let Ok(h) = FindWindowW(PCWSTR::null(), PCWSTR(sys::win::wide(TITLE).as_ptr())) {
            if IsIconic(h).as_bool() {
                _ = ShowWindow(h, SW_RESTORE);
            }
            _ = SetForegroundWindow(h);
        }
        false
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).and_then(|p| Page::parse(p));
    // Debug builds may run side by side for UI tests.
    let many = cfg!(debug_assertions) && std::env::var_os("RUSTTASK_MANY").is_some();
    if !many && !only_instance(args.iter().any(|a| a == "--replace")) {
        return Ok(());
    }
    if sys::win::is_elevated() {
        sys::win::enable_debug_privilege();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([1080.0, 700.0])
            .with_min_inner_size([680.0, 440.0])
            .with_decorations(false)
            .with_transparent(true),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(TITLE, options, Box::new(move |cc| Ok(Box::new(ui::app::App::new(cc, page)))))
}
