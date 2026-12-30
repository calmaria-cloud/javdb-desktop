//! 外观主题系统：4 套精致配色（曜石琥珀 / 深海蓝调 / 云母浅色 / 跟随系统）、字号缩放与全局色板存储。

use egui::{Color32, Context, FontFamily, FontId, TextStyle, Visuals};
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub bg_window: Color32,
    pub bg_chrome: Color32,
    pub bg_input: Color32,
    pub bg_hover_soft: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub card_active: Color32,
    pub border: Color32,
    pub border_light: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub accent_text: Color32,
    pub on_accent: Color32,
    pub green: Color32,
    pub blue: Color32,
    pub red: Color32,
    pub purple: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(
        ((r as u16 * a as u16) / 255) as u8,
        ((g as u16 * a as u16) / 255) as u8,
        ((b as u16 * a as u16) / 255) as u8,
        a,
    )
}

pub const OBSIDIAN: Palette = Palette {
    dark: true,
    bg_window: rgb(14, 17, 23),
    bg_chrome: rgb(18, 21, 29),
    bg_input: rgb(10, 12, 18),
    bg_hover_soft: rgb(28, 33, 46),
    card: rgb(23, 27, 37),
    card_hover: rgb(31, 37, 51),
    card_active: rgb(40, 48, 68),
    border: rgb(37, 43, 58),
    border_light: rgb(52, 61, 82),
    text: rgb(238, 241, 247),
    text_dim: rgb(155, 163, 183),
    text_faint: rgb(136, 145, 165),
    accent: rgb(247, 176, 49),
    accent_hover: rgb(255, 194, 76),
    accent_soft: rgba(247, 176, 49, 34),
    accent_text: rgb(250, 190, 76),
    on_accent: rgb(26, 19, 6),
    green: rgb(62, 207, 142),
    blue: rgb(76, 194, 255),
    red: rgb(255, 107, 107),
    purple: rgb(167, 139, 250),
};

pub const OCEAN: Palette = Palette {
    dark: true,
    bg_window: rgb(10, 16, 29),
    bg_chrome: rgb(13, 21, 37),
    bg_input: rgb(7, 12, 22),
    bg_hover_soft: rgb(22, 35, 58),
    card: rgb(18, 29, 50),
    card_hover: rgb(24, 39, 67),
    card_active: rgb(31, 51, 87),
    border: rgb(29, 46, 77),
    border_light: rgb(42, 64, 104),
    text: rgb(236, 244, 255),
    text_dim: rgb(150, 170, 202),
    text_faint: rgb(128, 148, 183),
    accent: rgb(56, 189, 248),
    accent_hover: rgb(103, 209, 251),
    accent_soft: rgba(56, 189, 248, 34),
    accent_text: rgb(103, 209, 251),
    on_accent: rgb(5, 20, 34),
    green: rgb(52, 211, 153),
    blue: rgb(145, 156, 249),
    red: rgb(251, 113, 133),
    purple: rgb(167, 139, 250),
};

pub const LIGHT: Palette = Palette {
    dark: false,
    bg_window: rgb(243, 245, 250),
    bg_chrome: rgb(251, 252, 254),
    bg_input: rgb(255, 255, 255),
    bg_hover_soft: rgb(234, 238, 246),
    card: rgb(255, 255, 255),
    card_hover: rgb(245, 247, 252),
    card_active: rgb(232, 237, 248),
    border: rgb(224, 229, 239),
    border_light: rgb(203, 212, 228),
    text: rgb(24, 30, 44),
    text_dim: rgb(86, 96, 118),
    text_faint: rgb(97, 107, 129),
    accent: rgb(175, 99, 14),
    accent_hover: rgb(155, 75, 15),
    accent_soft: rgba(217, 119, 6, 24),
    accent_text: rgb(155, 75, 15),
    on_accent: rgb(255, 255, 255),
    green: rgb(23, 107, 61),
    blue: rgb(9, 99, 149),
    red: rgb(175, 36, 39),
    purple: rgb(112, 55, 214),
};

pub fn default_palette() -> Palette {
    OBSIDIAN
}

static PALETTE: OnceLock<RwLock<Palette>> = OnceLock::new();

pub fn current_palette() -> Palette {
    *PALETTE
        .get_or_init(|| RwLock::new(OBSIDIAN))
        .read()
        .unwrap_or_else(|e| e.into_inner())
}

fn store_palette(p: Palette) {
    *PALETTE
        .get_or_init(|| RwLock::new(OBSIDIAN))
        .write()
        .unwrap_or_else(|e| e.into_inner()) = p;
}

pub fn is_dark_theme(theme: &str) -> bool {
    match theme {
        "light" => false,
        "auto" => system_prefers_dark(),
        _ => true,
    }
}

/// 可用配色列表：(id, 显示名称, 预览主色)
pub fn theme_presets() -> [(&'static str, &'static str, Color32); 4] {
    [
        ("dark", "曜石琥珀", OBSIDIAN.accent),
        ("ocean", "深海蓝调", OCEAN.accent),
        ("light", "云母浅色", rgb(245, 166, 35)),
        ("auto", "跟随系统", rgb(148, 163, 184)),
    ]
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("JavBold".into()))
}

pub fn mono_bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("JavMonoBold".into()))
}

pub fn apply_appearance(ctx: &Context, theme: &str, scale: f32) {
    let p = match theme {
        "ocean" => OCEAN,
        "light" => LIGHT,
        "auto" => {
            if system_prefers_dark() {
                OBSIDIAN
            } else {
                LIGHT
            }
        }
        _ => OBSIDIAN,
    };
    let dark = p.dark;
    store_palette(p);

    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = p.bg_window;
    v.window_fill = p.card;
    v.extreme_bg_color = p.bg_input;
    v.faint_bg_color = p.bg_hover_soft;
    v.code_bg_color = p.bg_input;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.hyperlink_color = p.accent_text;
    v.window_stroke = egui::Stroke::new(1.0_f32, p.border_light);
    v.window_corner_radius = egui::CornerRadius::same(12);
    v.menu_corner_radius = egui::CornerRadius::same(10);
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, if dark { 120 } else { 40 }),
    };
    v.window_shadow = v.popup_shadow;

    v.widgets.noninteractive.bg_fill = p.card;
    v.widgets.noninteractive.weak_bg_fill = p.card;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(10);

    v.widgets.inactive.bg_fill = p.card_hover;
    v.widgets.inactive.weak_bg_fill = p.card;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.inactive.corner_radius = egui::CornerRadius::same(5);

    v.widgets.hovered.bg_fill = p.card_active;
    v.widgets.hovered.weak_bg_fill = p.card_hover;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, p.border_light);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.2_f32, p.text);
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(8);

    v.widgets.active.bg_fill = p.accent;
    v.widgets.active.weak_bg_fill = p.accent;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.5_f32, p.on_accent);
    v.widgets.active.corner_radius = egui::CornerRadius::same(8);

    v.widgets.open.bg_fill = p.card_active;
    v.widgets.open.weak_bg_fill = p.card_hover;
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, p.accent_text);
    v.widgets.open.corner_radius = egui::CornerRadius::same(8);

    ctx.set_visuals(v);
    ctx.all_styles_mut(|st| {
        st.spacing.item_spacing = egui::Vec2::new(8.0, 7.0);
        st.spacing.button_padding = egui::Vec2::new(11.0, 5.5);
        st.spacing.interact_size = egui::Vec2::new(40.0, 30.0);
        st.spacing.window_margin = egui::Margin::same(16);
        st.spacing.menu_margin = egui::Margin::symmetric(8, 8);
        st.visuals.window_fill = p.card;
        st.visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(12);
        st.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5 * scale, FontFamily::Proportional),
        );
        st.text_styles.insert(
            TextStyle::Body,
            FontId::new(14.0 * scale, FontFamily::Proportional),
        );
        st.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.5 * scale, FontFamily::Proportional),
        );
        st.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12.5 * scale, FontFamily::Monospace),
        );
        st.text_styles
            .insert(TextStyle::Heading, bold_font(21.0 * scale));
    });
    set_light_flag(!dark);
}

#[cfg(target_os = "windows")]
pub fn system_prefers_dark() -> bool {
    use std::process::Stdio;
    let mut cmd = std::process::Command::new("reg.exe");
    cmd.args([
        "query",
        "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "/v",
        "AppsUseLightTheme",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    if let Ok(out) = cmd.output() {
        let s = String::from_utf8_lossy(&out.stdout);
        if s.contains("REG_DWORD") {
            return s.trim_end().ends_with("0x0");
        }
    }
    true
}

#[cfg(not(target_os = "windows"))]
pub fn system_prefers_dark() -> bool {
    true
}

pub fn set_light_flag(light: bool) {
    crate::ui::LIGHT_MODE.store(light, std::sync::atomic::Ordering::Relaxed);
}
