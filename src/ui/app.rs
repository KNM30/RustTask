//! The window: title bar, sidebar, content panel, toasts and shortcuts.

use super::dialogs::Dialog;
use super::pages::{self, details, history, performance, processes, services, startup, users};
use super::theme::{self, *};
use super::widgets::*;
use crate::settings::{Page, Settings, Tone};
use crate::sys::actions::{self, Outcome};
use crate::sys::icons::Icons;
use crate::sys::sampler::{Sampler, Snapshot};
use crate::sys::win::is_elevated;
use egui::*;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub struct Toast {
    text: String,
    error: bool,
    until: Instant,
}

/// What every page can use.
pub struct Shared {
    pub p: Palette,
    pub snap: Arc<Snapshot>,
    pub icons: Icons,
    pub search: String,
    query: String,
    last_search: String,
    pub settings: Settings,
    pub sampler: Sampler,
    pub dialog: Option<Dialog>,
    pub go: Option<Page>,
    ctx: Context,
    toast: Option<Toast>,
    done_tx: Sender<Outcome>,
    done_rx: Receiver<Outcome>,
}

impl Shared {
    /// Runs something slow away from the UI and reports how it went.
    pub fn work(&self, f: impl FnOnce() -> Outcome + Send + 'static) {
        let (tx, ctx) = (self.done_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    pub fn report(&mut self, r: Outcome) {
        let (text, error) = match r {
            Ok(t) if t.is_empty() => return,
            Ok(t) => (t, false),
            Err(t) => (t, true),
        };
        self.toast = Some(Toast { text, error, until: Instant::now() + Duration::from_secs(if error { 8 } else { 4 }) });
    }

    /// Case-insensitive match of the search box against any of `fields`.
    pub fn matches(&self, fields: &[&str]) -> bool {
        let q = self.query.as_str();
        q.is_empty() || fields.iter().any(|f| f.to_lowercase().contains(q))
    }
}

pub struct App {
    pub s: Shared,
    page: Page,
    hwnd: isize,
    look: Option<(bool, bool)>,
    processes: processes::View,
    performance: performance::View,
    history: history::View,
    startup: startup::View,
    users: users::View,
    details: details::View,
    services: services::View,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, start: Option<Page>) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let hwnd = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        Self::build(cc.egui_ctx.clone(), hwnd, Settings::load(), start)
    }

    fn build(ctx: Context, hwnd: isize, settings: Settings, start: Option<Page>) -> Self {
        theme::install_fonts(&ctx);
        if settings.on_top {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
        }
        let (done_tx, done_rx) = channel();
        App {
            page: start.unwrap_or(settings.start_page),
            hwnd,
            look: None,
            processes: Default::default(),
            performance: Default::default(),
            history: Default::default(),
            startup: Default::default(),
            users: Default::default(),
            details: Default::default(),
            services: Default::default(),
            s: Shared {
                p: Palette::new(true, false),
                snap: Default::default(),
                icons: Icons::new(ctx.clone()),
                search: String::new(),
                query: String::new(),
                last_search: String::new(),
                sampler: Sampler::start(ctx.clone(), settings.interval, start.unwrap_or(settings.start_page)),
                settings,
                dialog: None,
                go: None,
                ctx,
                toast: None,
                done_tx,
                done_rx,
            },
        }
    }

    fn restyle(&mut self, ctx: &Context) {
        let dark = match self.s.settings.tone {
            Tone::Dark => true,
            Tone::Light => false,
            Tone::System => ctx.system_theme() != Some(Theme::Light),
        };
        let look = (dark, self.s.settings.glass);
        if self.look != Some(look) {
            self.look = Some(look);
            self.s.p = Palette::new(look.0, look.1);
            theme::apply(ctx, &self.s.p);
            theme::material(self.hwnd, look.0, look.1);
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if self.s.dialog.is_some() {
            return;
        }
        let ctrl = |k| KeyboardShortcut::new(Modifiers::COMMAND, k);
        ctx.input_mut(|i| {
            if i.consume_shortcut(&ctrl(Key::N)) {
                self.s.dialog = Some(Dialog::run());
            }
            if i.key_pressed(Key::F5) {
                self.s.sampler.refresh();
                self.startup.reload();
            }
            for (n, k) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7].into_iter().enumerate() {
                if i.consume_shortcut(&ctrl(k)) {
                    self.page = Page::ALL[n];
                }
            }
            let at = Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0);
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Tab)) {
                self.page = Page::ALL[(at + 7) % 8];
            } else if i.consume_shortcut(&ctrl(Key::Tab)) {
                self.page = Page::ALL[(at + 1) % 8];
            }
        });
    }

    fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.restyle(&ctx);
        self.s.icons.poll(&ctx);
        while let Ok(r) = self.s.done_rx.try_recv() {
            self.s.report(r);
            self.s.sampler.refresh();
        }
        // Holding Ctrl keeps the list still, as in Task Manager.
        if !ctx.input(|i| i.modifiers.ctrl) || self.s.snap.procs.is_empty() {
            self.s.snap = self.s.sampler.latest();
        }
        self.shortcuts(&ctx);

        let p = self.s.p;
        let r = ctx.viewport_rect();
        ui.painter().rect_filled(r, 0, p.wash);
        let bar = Rect::from_min_size(r.min, vec2(r.width(), 46.0));
        let wide = self.s.settings.sidebar && r.width() > 820.0;
        let side = Rect::from_min_max(pos2(r.left(), bar.bottom()), pos2(r.left() + if wide { 196.0 } else { 54.0 }, r.bottom()));
        let panel = Rect::from_min_max(pos2(side.right() + 10.0, bar.bottom()), r.max - vec2(10.0, 10.0));
        self.title_bar(ui, bar);
        self.sidebar(ui, side, wide);
        self.s.sampler.set_page(self.page);
        if self.s.last_search != self.s.search {
            self.s.last_search.clone_from(&self.s.search);
            self.s.query = self.s.search.trim().to_lowercase();
        }

        ui.painter().rect(panel, 11, p.panel, Stroke::new(1.0, p.border), StrokeKind::Inside);
        let foot = Rect::from_min_max(pos2(panel.left(), panel.bottom() - 32.0), panel.max);
        self.footer(ui, foot);
        let content = Rect::from_min_max(panel.min, pos2(panel.right(), foot.top())).shrink(1.0);
        let mut c = ui.new_child(UiBuilder::new().id_salt(self.page.title()).max_rect(content).layout(Layout::top_down(Align::Min)));
        c.set_clip_rect(content);
        match self.page {
            Page::Processes => self.processes.show(&mut c, &mut self.s, &mut self.details, &mut self.services),
            Page::Performance => self.performance.show(&mut c, &mut self.s),
            Page::History => self.history.show(&mut c, &mut self.s),
            Page::Startup => self.startup.show(&mut c, &mut self.s),
            Page::Users => self.users.show(&mut c, &mut self.s),
            Page::Details => self.details.show(&mut c, &mut self.s, &mut self.services),
            Page::Services => self.services.show(&mut c, &mut self.s, &mut self.details),
            Page::Settings => pages::settings::show(&mut c, &mut self.s),
        }
        if let Some(page) = self.s.go.take() {
            self.page = page;
            self.s.search.clear();
            ctx.request_repaint();
        }
        super::dialogs::show(&ctx, &mut self.s);
        self.toast(&ctx);
        resize_edges(ui, r);
    }

    fn title_bar(&mut self, ui: &mut Ui, r: Rect) {
        let p = self.s.p;
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let drag = ui.interact(r, ui.scope_id().with("drag"), Sense::click_and_drag());
        if drag.double_clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if drag.drag_started_by(PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let menu = Rect::from_center_size(pos2(r.left() + 28.0, r.center().y), vec2(34.0, 30.0));
        if hot_icon(ui, &p, menu, glyph::MENU, 14.0, "Show or hide the sidebar").clicked() {
            self.s.settings.sidebar = !self.s.settings.sidebar;
            self.s.settings.save();
        }
        let name = Rect::from_min_max(pos2(r.left() + 54.0, r.top()), pos2(r.left() + 150.0, r.bottom()));
        text_at(ui.painter(), name, Align::Min, "RustTask", strong(13.0), p.text);

        let search_w = (r.width() * 0.42).clamp(180.0, 440.0);
        let mut pill = Rect::from_center_size(r.center(), vec2(search_w, 30.0));
        let overlap = name.right() + 8.0 - pill.left();
        if overlap > 0.0 {
            pill = pill.translate(vec2(overlap, 0.0));
        }
        pill.max.x = pill.max.x.min(r.right() - 146.0);
        let id = Id::unique("search");
        let focused = ui.memory(|m| m.has_focus(id));
        ui.painter().rect(pill, 15, p.hover, Stroke::new(1.0, if focused { p.accent.gamma_multiply(0.7) } else { p.border }), StrokeKind::Inside);
        ui.painter().text(pos2(pill.left() + 17.0, pill.center().y), Align2::CENTER_CENTER, glyph::SEARCH, icon(12.0), p.text2);
        let field = Rect::from_min_max(pill.min + vec2(32.0, 0.0), pill.max - vec2(30.0, 0.0));
        let edit = TextEdit::singleline(&mut self.s.search)
            .id(id)
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .desired_width(field.width())
            .align(Align2::LEFT_CENTER)
            .hint_text(RichText::new("Search by name, PID or publisher").color(p.text3));
        ui.put(field, edit);
        if ui.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F))) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        if !self.s.search.is_empty() {
            let x = Rect::from_center_size(pos2(pill.right() - 17.0, pill.center().y), vec2(22.0, 22.0));
            if hot_icon(ui, &p, x, glyph::END, 9.0, "Clear search").clicked() || (focused && ui.input(|i| i.key_pressed(Key::Escape))) {
                self.s.search.clear();
            }
        }

        let button = |n: f32| Rect::from_min_size(pos2(r.right() - 46.0 * n, r.top()), vec2(46.0, 36.0));
        if caption(ui, &p, button(3.0), glyph::MINIMIZE, "Minimize", false) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        if caption(ui, &p, button(2.0), if maximized { glyph::RESTORE } else { glyph::MAXIMIZE }, if maximized { "Restore" } else { "Maximize" }, false) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
        if caption(ui, &p, button(1.0), glyph::CLOSE, "Close", true) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, r: Rect, wide: bool) {
        let p = self.s.p;
        let item = |ui: &mut Ui, y: f32, g: &str, label: &str, on: bool| {
            let rect = Rect::from_min_size(pos2(r.left() + 8.0, y), vec2(r.width() - 8.0, 34.0));
            let resp = ui.interact(rect, ui.scope_id().with(("nav", label)), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, label));
            if on {
                ui.painter().rect(rect, 9, p.select, Stroke::new(1.0, p.select_edge), StrokeKind::Inside);
            } else if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(rect, 9, p.hover);
            }
            ui.painter().text(pos2(rect.left() + 19.0, rect.center().y), Align2::CENTER_CENTER, g, icon(15.0), if on { p.accent } else { p.accent.lerp_to_gamma(p.text2, 0.45) });
            if wide {
                text_at(ui.painter(), rect.with_min_x(rect.left() + 38.0).shrink2(vec2(4.0, 0.0)), Align::Min, label, body(), p.text);
                resp.clicked()
            } else {
                resp.on_hover_text(label).clicked()
            }
        };
        let mut y = r.top() + 2.0;
        for (page, g) in [
            (Page::Processes, glyph::PROCESSES),
            (Page::Performance, glyph::PERFORMANCE),
            (Page::History, glyph::HISTORY),
            (Page::Startup, glyph::STARTUP),
            (Page::Users, glyph::USERS),
            (Page::Details, glyph::DETAILS),
            (Page::Services, glyph::SERVICES),
        ] {
            if item(ui, y, g, page.title(), self.page == page) {
                self.page = page;
            }
            y += 37.0;
        }
        let mut y = r.bottom() - 44.0;
        if item(ui, y, glyph::SETTINGS, "Settings", self.page == Page::Settings) {
            self.page = Page::Settings;
        }
        if !is_elevated() {
            y -= 37.0;
            if item(ui, y, glyph::SHIELD, "Run as administrator", false) {
                match actions::restart_as_admin() {
                    Ok(_) => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
                    e => self.s.report(e),
                }
            }
        }
        ui.painter().hline(r.left() + 12.0..=r.right() - 4.0, y - 8.0, Stroke::new(1.0, p.border));
    }

    fn footer(&self, ui: &Ui, r: Rect) {
        let p = &self.s.p;
        ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, p.border));
        let snap = &self.s.snap;
        let inner = r.shrink2(vec2(16.0, 0.0));
        text_at(ui.painter(), inner, Align::Min, &format!("{} processes", snap.procs.len()), small(), p.text2);
        let speed = if self.s.settings.interval == 0 { "Updates paused   ·   " } else { "" };
        if snap.measured() {
            text_at(ui.painter(), inner, Align::Max, &format!("{speed}CPU {:.0}%   ·   Memory {:.0}%", snap.perf.cpu.total.last(), snap.perf.memory.used.last()), small(), p.text2);
        }
    }

    fn toast(&mut self, ctx: &Context) {
        let Some(t) = &self.s.toast else { return };
        let now = Instant::now();
        if now >= t.until {
            self.s.toast = None;
            return;
        }
        ctx.request_repaint_after(t.until - now);
        let p = self.s.p;
        let mut close = false;
        Area::new(Id::unique("toast")).order(Order::Foreground).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -52.0)).show(ctx, |ui| {
            Frame::popup(ui.style()).corner_radius(10).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_max_width(520.0);
                ui.horizontal(|ui| {
                    let (g, c) = if t.error { ("\u{E783}", p.danger) } else { (glyph::CHECK, p.good) };
                    ui.label(RichText::new(g).font(icon(14.0)).color(c));
                    let resp = ui.add(Label::new(&t.text).wrap().sense(Sense::click()));
                    close = resp.clicked();
                });
            });
        });
        if close {
            self.s.toast = None;
        }
    }
}

pub fn hot_icon(ui: &Ui, p: &Palette, r: Rect, g: &str, size: f32, label: &str) -> Response {
    let resp = ui.interact(r, ui.scope_id().with(("icon", label)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, 7, p.hover);
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, g, icon(size), if resp.hovered() { p.text } else { p.text2 });
    resp.on_hover_text(label)
}

fn caption(ui: &Ui, p: &Palette, r: Rect, g: &str, label: &str, close: bool) -> bool {
    let resp = ui.interact(r, ui.scope_id().with(("caption", close, r.left() as i32)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let mut c = p.text;
    if resp.hovered() {
        ui.painter().rect_filled(r, 0, if close { Color32::from_rgb(0xC4, 0x2B, 0x1C) } else { p.hover });
        if close {
            c = Color32::WHITE;
        }
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, g, icon(10.0), c);
    resp.clicked()
}

/// A window without a system frame has to offer its own edges.
fn resize_edges(ui: &Ui, r: Rect) {
    if ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    use viewport::ResizeDirection as D;
    let (w, c) = (5.0, 10.0);
    let bar = |a: Pos2, b: Pos2| Rect::from_min_max(a, b);
    let zones = [
        (bar(r.min + vec2(c, 0.0), pos2(r.right() - c, r.top() + w)), D::North, CursorIcon::ResizeNorth),
        (bar(pos2(r.left() + c, r.bottom() - w), r.max - vec2(c, 0.0)), D::South, CursorIcon::ResizeSouth),
        (bar(r.min + vec2(0.0, c), pos2(r.left() + w, r.bottom() - c)), D::West, CursorIcon::ResizeWest),
        (bar(pos2(r.right() - w, r.top() + c), r.max - vec2(0.0, c)), D::East, CursorIcon::ResizeEast),
        (bar(r.min, r.min + Vec2::splat(c)), D::NorthWest, CursorIcon::ResizeNorthWest),
        (bar(pos2(r.right() - c, r.top()), pos2(r.right(), r.top() + c)), D::NorthEast, CursorIcon::ResizeNorthEast),
        (bar(pos2(r.left(), r.bottom() - c), pos2(r.left() + c, r.bottom())), D::SouthWest, CursorIcon::ResizeSouthWest),
        (bar(r.max - Vec2::splat(c), r.max), D::SouthEast, CursorIcon::ResizeSouthEast),
    ];
    for (n, (z, d, cursor)) in zones.into_iter().enumerate() {
        let resp = ui.interact(z, ui.scope_id().with(("edge", n)), Sense::drag()).on_hover_and_drag_cursor(cursor);
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(d));
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    /// Unlike `ui`, this also runs while the window is minimized.
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.s.sampler.set_minimized(ctx.input(|i| i.viewport().minimized.unwrap_or(false)));
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.s.sampler.quit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::process::Processes;
    use std::os::windows::process::CommandExt;

    /// The real app without a window: input goes in, state comes out.
    struct Rig {
        app: App,
        ctx: Context,
        size: Vec2,
        time: f64,
    }

    impl Rig {
        fn new(page: Page, size: Vec2) -> Self {
            let ctx = Context::default();
            let app = App::build(ctx.clone(), 0, Settings { interval: 500, ..Default::default() }, Some(page));
            let mut r = Rig { app, ctx, size, time: 0.0 };
            r.step(vec![]);
            let t = Instant::now();
            while r.app.s.snap.procs.is_empty() || r.app.s.snap.perf.cpu.total.0.is_empty() {
                assert!(t.elapsed() < Duration::from_secs(20), "no data arrived");
                std::thread::sleep(Duration::from_millis(50));
                r.step(vec![]);
            }
            r.step(vec![]);
            r
        }

        fn step(&mut self, events: Vec<Event>) {
            self.time += 0.05;
            let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), focused: true, events, ..Default::default() };
            let app = &mut self.app;
            self.ctx.run_ui(raw, |ui| app.frame(ui)).textures_delta.clear();
        }

        fn click(&mut self, x: f32, y: f32, button: PointerButton) {
            let pos = pos2(x, y);
            let b = |pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
            self.step(vec![Event::PointerMoved(pos)]);
            self.step(vec![b(true)]);
            self.step(vec![b(false)]);
            self.step(vec![]);
            self.step(vec![]);
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            self.step(vec![Event::ModifiersChanged(modifiers)]);
            for pressed in [true, false] {
                self.step(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
            }
            self.step(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        }

        fn text(&mut self, t: &str) {
            for c in t.chars() {
                self.step(vec![Event::Text(c.to_string())]);
            }
        }
    }

    const FIRST_ROW: f32 = 200.0; // below the "Apps" heading

    #[test]
    fn every_page_draws_at_every_size_and_tone() {
        for (size, tone) in [(vec2(1080.0, 700.0), Tone::Dark), (vec2(680.0, 440.0), Tone::Light), (vec2(2400.0, 1300.0), Tone::Dark)] {
            let mut r = Rig::new(Page::Processes, size);
            r.app.s.settings.tone = tone;
            for p in Page::ALL {
                r.app.page = p;
                r.step(vec![Event::PointerMoved(pos2(size.x * 0.6, size.y * 0.5))]);
                r.step(vec![]);
            }
        }
    }

    #[test]
    fn the_kept_list_follows_search_and_groups() {
        for page in [Page::Processes, Page::Details] {
            let mut r = Rig::new(page, vec2(1080.0, 700.0));
            // Ctrl holds the snapshot, so only the search differs between the frames
            r.step(vec![Event::ModifiersChanged(Modifiers::CTRL)]);
            let shown = |r: &mut Rig| {
                r.step(vec![]);
                if page == Page::Processes { r.app.processes.shown() } else { r.app.details.shown() }
            };
            let all = shown(&mut r);
            r.app.s.search = "svchost".into();
            let some = shown(&mut r);
            r.app.s.search = "no such process".into();
            assert_eq!(shown(&mut r), 0, "{page:?}");
            assert!(some > 0 && some < all, "{page:?} {some} {all}");
            r.app.s.search.clear();
            assert_eq!(shown(&mut r), all, "{page:?}");
            if page == Page::Processes {
                r.app.s.settings.group = false;
                assert!(shown(&mut r) < all, "without headings");
            }
        }
    }

    #[test]
    fn only_visible_rows_ask_for_icons() {
        let r = Rig::new(Page::Details, vec2(1080.0, 700.0));
        let asked = r.app.s.icons.asked();
        let rows = (700.0 / crate::ui::table::ROW) as usize;
        assert!(asked > 0 && asked <= rows * 2, "{asked}"); // the list may shift between two samples
    }

    #[test]
    fn processes_show_before_anything_is_measured() {
        let mut r = Rig::new(Page::Processes, vec2(1080.0, 700.0));
        let procs = r.app.s.snap.procs.clone();
        let bare = Arc::new(Snapshot { procs, ..Default::default() });
        assert!(!bare.measured() && bare.memory_share(1 << 30) == 0.0);
        let ctrl = Modifiers::CTRL;
        for p in Page::ALL {
            r.app.page = p;
            r.app.s.snap = bare.clone();
            // Ctrl keeps the sampler from replacing it
            r.step(vec![Event::ModifiersChanged(ctrl)]);
            r.step(vec![]);
            assert!(Arc::ptr_eq(&r.app.s.snap, &bare), "{p:?}");
        }
    }

    #[test]
    fn a_right_click_opens_a_menu_that_stays_open() {
        for page in [Page::Processes, Page::Details, Page::Services] {
            let mut r = Rig::new(page, vec2(1080.0, 700.0));
            r.click(420.0, FIRST_ROW, PointerButton::Secondary);
            (0..5).for_each(|_| r.step(vec![]));
            assert!(Popup::is_any_open(&r.ctx), "{page:?}");
            r.key(Key::Escape, Modifiers::NONE);
            assert!(!Popup::is_any_open(&r.ctx), "{page:?}");
        }
    }

    #[test]
    fn search_and_the_run_dialog_take_every_letter() {
        let mut r = Rig::new(Page::Processes, vec2(1080.0, 700.0));
        r.key(Key::F, Modifiers::COMMAND);
        r.step(vec![]);
        r.text("chrome");
        assert_eq!(r.app.s.search, "chrome");
        r.key(Key::Escape, Modifiers::NONE);
        r.key(Key::N, Modifiers::COMMAND);
        r.step(vec![]);
        r.step(vec![]);
        r.text("notepad");
        assert!(matches!(&r.app.s.dialog, Some(Dialog::Run { command, .. }) if command == "notepad"));
        r.key(Key::Escape, Modifiers::NONE);
        r.step(vec![]);
        assert!(r.app.s.dialog.is_none());
    }

    #[test]
    fn delete_ends_the_selected_process_and_nothing_while_typing() {
        let mut c = std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).spawn().unwrap();
        let mut r = Rig::new(Page::Details, vec2(1080.0, 700.0));
        let key = Processes::default().sample(1.0, 1).iter().find(|p| p.pid() == c.id()).unwrap().key;
        r.app.details.reveal(key);
        r.key(Key::F, Modifiers::COMMAND);
        r.step(vec![]);
        r.key(Key::Delete, Modifiers::NONE);
        std::thread::sleep(Duration::from_millis(300));
        assert!(c.try_wait().unwrap().is_none(), "Delete in the search box must not end anything");
        r.key(Key::Tab, Modifiers::NONE);
        r.ctx.memory_mut(|m| if let Some(f) = m.focused() { m.surrender_focus(f) });
        r.step(vec![]);
        r.key(Key::Delete, Modifiers::NONE);
        let t = Instant::now();
        while c.try_wait().unwrap().is_none() {
            if t.elapsed() > Duration::from_secs(5) {
                c.kill().unwrap();
                panic!("still running");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        r.step(vec![]);
        assert!(r.app.s.toast.as_ref().is_some_and(|t| !t.error && t.text.contains("PING.EXE")), "{:?}", r.app.s.toast.as_ref().map(|t| &t.text));
    }

    /// Run in release mode with an isolated LOCALAPPDATA and one test thread.
    #[test]
    #[ignore]
    fn benchmark_pages() {
        let mut r = Rig::new(Page::Processes, vec2(1200.0, 800.0));
        for page in [Page::Processes, Page::Services, Page::Users, Page::History, Page::Startup, Page::Settings] {
            r.app.page = page;
            r.step(vec![]);
            std::thread::sleep(Duration::from_millis(650));
            for _ in 0..15 { r.step(vec![]); }
            let mut times = vec![];
            for i in 0..300 {
                let t = Instant::now();
                r.step(vec![Event::PointerMoved(pos2(500.0, 150.0 + (i % 100) as f32))]);
                times.push(t.elapsed().as_nanos());
            }
            times.sort_unstable();
            println!("{page:?} frame ns median {} p95 {}", times[150], times[285]);
        }
        for page in [Page::Processes, Page::Settings] {
            println!("sampling {page:?}");
            r.app.page = page;
            r.step(vec![]);
            std::thread::sleep(Duration::from_secs(8));
        }
        println!("sampling minimized");
        r.app.s.sampler.set_minimized(true);
        std::thread::sleep(Duration::from_secs(18));
        r.app.s.sampler.quit();
    }
}
