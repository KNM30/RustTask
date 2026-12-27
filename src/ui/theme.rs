//! Colours, type and window material. The look: neutral glass, one inset panel, thin strokes and
//! a single pink accent that also carries the heat of busy cells.

use egui::*;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Laid over the blurred desktop, or opaque without glass.
    pub wash: Color32,
    pub panel: Color32,
    pub popup: Color32,
    pub border: Color32,
    pub hover: Color32,
    pub select: Color32,
    pub select_edge: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub danger: Color32,
    pub good: Color32,
    pub cpu: Color32,
    pub memory: Color32,
    pub disk: Color32,
    pub net: Color32,
    pub gpu: Color32,
}

fn ink(dark: bool, a: f32) -> Color32 {
    let v = if dark { 255 } else { 0 };
    Color32::from_rgba_unmultiplied(v, v, v, (a * 255.0).round() as u8)
}

const fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

impl Palette {
    pub fn new(dark: bool, glass: bool) -> Self {
        let i = |a| ink(dark, a);
        let wash = if dark { rgb(0x111113) } else { rgb(0xF3F3F5) };
        let [r, g, b, _] = wash.to_array();
        let wash = if glass { Color32::from_rgba_unmultiplied(r, g, b, if dark { 212 } else { 200 }) } else { wash };
        if dark {
            Palette {
                dark, wash, panel: i(0.035), popup: rgb(0x242427), border: i(0.085), hover: i(0.055), select: i(0.095), select_edge: i(0.16),
                text: rgb(0xF2F2F4), text2: rgb(0xB0B0B8), text3: rgb(0x85858F), accent: rgb(0xF472B6), danger: rgb(0xFF7B72), good: rgb(0x7BD88F),
                cpu: rgb(0xF472B6), memory: rgb(0xB79CFA), disk: rgb(0x74D99F), net: rgb(0xF5B461), gpu: rgb(0x6FB7FF),
            }
        } else {
            Palette {
                dark, wash, panel: Color32::from_rgba_unmultiplied(255, 255, 255, 190), popup: rgb(0xFCFCFD), border: i(0.10), hover: i(0.04), select: i(0.07), select_edge: i(0.13),
                text: rgb(0x1A1A1D), text2: rgb(0x55555E), text3: rgb(0x70707A), accent: rgb(0xC2185B), danger: rgb(0xC42B1C), good: rgb(0x1F7A3D),
                cpu: rgb(0xC2185B), memory: rgb(0x6D45C9), disk: rgb(0x1B7F4B), net: rgb(0xA85C00), gpu: rgb(0x1768B8),
            }
        }
    }

    /// Cell background for a load between 0 and 1. The square root keeps small loads visible.
    pub fn heat(&self, load: f32) -> Color32 {
        let l = load.clamp(0.0, 1.0);
        if l < 0.001 { Color32::TRANSPARENT } else { self.accent.gamma_multiply(l.sqrt() * if self.dark { 0.42 } else { 0.32 }) }
    }
}

pub const SMALL: f32 = 12.0;
pub const BODY: f32 = 13.0;

pub fn body() -> FontId {
    FontId::proportional(BODY)
}
pub fn small() -> FontId {
    FontId::proportional(SMALL)
}
pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}
pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// The faces Windows itself uses, read from the system so none are shipped.
pub fn install_fonts(ctx: &Context) {
    let dir = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut f = FontDefinitions::empty();
    let mut add = |name: &str, files: &[&str]| {
        let found = files.iter().find_map(|n| crate::sys::win::map_file(&dir.join(n)));
        if let Some(d) = found {
            f.font_data.insert(name.into(), Arc::new(FontData::from_static(d)));
            return true;
        }
        false
    };
    add("text", &["segoeui.ttf", "arial.ttf"]);
    add("strong", &["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"]);
    add("mono", &["consola.ttf", "cour.ttf"]);
    add("icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    add("symbols", &["seguisym.ttf"]);
    for (family, order) in [
        (FontFamily::Proportional, vec!["text", "symbols"]),
        (FontFamily::Monospace, vec!["mono", "text", "symbols"]),
        (FontFamily::Name("strong".into()), vec!["strong", "text", "symbols"]),
        (FontFamily::Name("icons".into()), vec!["icons", "text"]),
    ] {
        let have = order.into_iter().filter(|n| f.font_data.contains_key(*n)).map(String::from).collect();
        f.families.insert(family, have);
    }
    ctx.set_fonts(f);
}

pub fn apply(ctx: &Context, p: &Palette) {
    let theme = if p.dark { Theme::Dark } else { Theme::Light };
    ctx.set_theme(theme);
    let p = *p;
    ctx.style_mut_of(theme, move |s| {
        let v = &mut s.visuals;
        *v = if p.dark { Visuals::dark() } else { Visuals::light() };
        v.override_text_color = Some(p.text);
        v.weak_text_color = Some(p.text2);
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = p.popup;
        v.window_stroke = Stroke::new(1.0, p.border);
        v.window_corner_radius = 12.into();
        v.menu_corner_radius = 9.into();
        v.popup_shadow = Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(if p.dark { 110 } else { 45 }) };
        v.window_shadow = Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(if p.dark { 140 } else { 60 }) };
        v.selection.bg_fill = p.accent.gamma_multiply(0.38);
        v.selection.stroke = Stroke::new(1.0, p.text);
        v.extreme_bg_color = p.hover;
        v.hyperlink_color = p.accent;
        for (w, fill, edge) in [
            (&mut v.widgets.noninteractive, Color32::TRANSPARENT, p.border),
            (&mut v.widgets.inactive, p.hover, p.border),
            (&mut v.widgets.hovered, p.select, p.select_edge),
            (&mut v.widgets.active, p.select, p.select_edge),
            (&mut v.widgets.open, p.select, p.select_edge),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, edge);
            w.fg_stroke = Stroke::new(1.0, p.text);
            w.corner_radius = 7.into();
            w.expansion = 0.0;
        }
        s.text_styles = [
            (TextStyle::Small, small()),
            (TextStyle::Body, body()),
            (TextStyle::Button, body()),
            (TextStyle::Heading, strong(18.0)),
            (TextStyle::Monospace, FontId::monospace(BODY)),
        ]
        .into();
        s.interaction.selectable_labels = false;
        s.interaction.tooltip_delay = 0.4;
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 6.0);
        s.spacing.menu_margin = 6.into();
        s.spacing.scroll = style::ScrollStyle::floating();
        s.spacing.scroll.bar_width = 8.0;
        s.animation_time = 0.1;
    });
}

/// Rounded corners, dark frame and the blurred backdrop, all done by Windows.
pub fn material(hwnd: isize, dark: bool, glass: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::*;
    use windows::Win32::UI::Controls::MARGINS;
    let h = HWND(hwnd as _);
    let set = |a, v: i32| unsafe { _ = DwmSetWindowAttribute(h, a, &v as *const _ as _, 4) };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as i32);
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);
    set(DWMWA_SYSTEMBACKDROP_TYPE, if glass { DWMSBT_TRANSIENTWINDOW.0 } else { DWMSBT_NONE.0 });
    // The backdrop shows wherever the frame reaches. Growing it from the bottom keeps Windows from
    // drawing its own caption buttons under ours.
    let m = MARGINS { cyBottomHeight: if glass { 16384 } else { 0 }, ..Default::default() };
    unsafe { _ = DwmExtendFrameIntoClientArea(h, &m) };
}
