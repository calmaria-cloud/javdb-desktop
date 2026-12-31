#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use javdb_desktop::ui;
use std::sync::Arc;

fn load_cjk_font(ctx: &egui::Context) {
    use egui::{FontFamily, FontId};
    // 1) 西文字体优先：Sego UI（系统自带，字形现代、字重清晰），雅黑负责中文/日文回退
    let mut fonts = egui::FontDefinitions::default();
    let latin = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
    ]
    .into_iter()
    .find_map(|p| std::fs::read(p).ok());
    if let Some(b) = &latin {
        fonts.font_data.insert(
            "latin_ui".into(),
            egui::FontData::from_owned(b.clone()).into(),
        );
    }
    if let Ok(b) = std::fs::read("C:\\Windows\\Fonts\\segoeuib.ttf") {
        fonts
            .font_data
            .insert("latin_bold".into(), egui::FontData::from_owned(b).into());
    }
    if let Ok(b) = std::fs::read("C:\\Windows\\Fonts\\seguisb.ttf") {
        fonts.font_data.insert(
            "latin_semibold".into(),
            egui::FontData::from_owned(b).into(),
        );
    }

    let cjk_candidates = [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
        "C:\\Windows\\Fonts\\Deng.ttf",
    ];
    let mut cjk_bytes: Option<Vec<u8>> = None;
    for path in cjk_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "cjk".into(),
                egui::FontData::from_owned(bytes.clone()).into(),
            );
            cjk_bytes = Some(bytes);
            break;
        }
    }
    let has_cjk = cjk_bytes.is_some();

    // 粗体中文字体（msyhbd.ttc），不存在则退回常规雅黑
    let bold_cjk = std::fs::read("C:\\Windows\\Fonts\\msyhbd.ttc")
        .ok()
        .or_else(|| std::fs::read("C:\\Windows\\Fonts\\Dengb.ttf").ok())
        .or_else(|| cjk_bytes.clone());
    if let Some(b) = bold_cjk {
        fonts
            .font_data
            .insert("cjk_bold".into(), egui::FontData::from_owned(b).into());
    }

    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if latin.is_some() {
        prop.insert(0, "latin_ui".into());
    }
    if has_cjk {
        prop.push("cjk".into());
    }

    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    if has_cjk {
        mono.push("cjk".into());
    }

    // 自定义粗体字族：西文粗体 + 中文粗体回退（标题、番号、品牌字使用）
    let mut bold_fam = Vec::new();
    if fonts.font_data.contains_key("latin_bold") {
        bold_fam.push("latin_bold".into());
    } else if latin.is_some() {
        bold_fam.push("latin_ui".into());
    }
    if fonts.font_data.contains_key("cjk_bold") {
        bold_fam.push("cjk_bold".into());
    } else if has_cjk {
        bold_fam.push("cjk".into());
    }
    if !bold_fam.is_empty() {
        fonts
            .families
            .insert(FontFamily::Name("JavBold".into()), bold_fam);
    }
    let _ = FontId::proportional(14.0);
    ctx.set_fonts(fonts);
}

fn setup_style(ctx: &egui::Context, cfg: &javdb_desktop::config::AppConfig) {
    load_cjk_font(ctx);
    javdb_desktop::theme::apply_appearance(ctx, &cfg.appearance.theme, cfg.appearance.font_scale);
}

fn icon_data() -> egui::IconData {
    let raw = include_bytes!("../assets/icon.png");
    if let Ok(img) = image::load_from_memory(raw) {
        let rgba = img.to_rgba8();
        return egui::IconData {
            rgba: rgba.clone().into_raw(),
            width: rgba.width(),
            height: rgba.height(),
        };
    }
    egui::IconData {
        rgba: vec![245, 166, 35, 255],
        width: 1,
        height: 1,
    }
}

fn parse_initial_open_args(args: &[String]) -> (bool, Option<String>) {
    let mut start_minimized = false;
    let mut initial_open: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--open" {
            if i + 1 < args.len() {
                initial_open = Some(args[i + 1].clone());
                i += 2;
            } else {
                i += 1;
            }
        } else if args[i].contains("/v/")
            || args[i].starts_with("http")
            || args[i].starts_with("magnet:")
        {
            if initial_open.is_none() {
                initial_open = Some(args[i].clone());
            }
            i += 1;
        } else {
            if args[i] == "--start-minimized" {
                start_minimized = true;
            }
            i += 1;
        }
    }
    (start_minimized, initial_open)
}

fn main() -> eframe::Result<()> {
    javdb_desktop::updater::install_crash_hook();
    javdb_desktop::updater::cleanup_after_startup();
    let args: Vec<String> = std::env::args().collect();
    let (start_minimized_arg, mut initial_open) = parse_initial_open_args(&args);
    // 单实例锁：无论是否 --start-minimized 都先拿锁（旧代码用 && 短路，开机自启实例从未拿锁 → 双开 B14-01）
    if !javdb_desktop::single_instance::try_acquire() {
        if !start_minimized_arg {
            // 第二个实例启动：跨进程找到隐藏/最小化的已有实例并发送 WM_SHOWWINDOW + PostMessage 唤醒它
            javdb_desktop::tray_win::wake_existing_window();
            std::thread::sleep(std::time::Duration::from_millis(300));
            javdb_desktop::tray_win::wake_existing_window();
        }
        return Ok(());
    }

    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([1024.0, 680.0])
        .with_icon(Arc::new(icon_data()))
        .with_visible(!start_minimized_arg)
        .with_title("JavDB Desktop");
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    if start_minimized_arg {
        javdb_desktop::tray_win::START_MINIMIZED_HOLD
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let initial_cfg = javdb_desktop::config::load_config();
    eframe::run_native(
        "JavDB Desktop",
        options,
        Box::new(move |cc| {
            setup_style(&cc.egui_ctx, &initial_cfg);
            Ok(Box::new(ui::JavDbApp::new(
                &cc.egui_ctx,
                initial_open.take(),
                start_minimized_arg,
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::parse_initial_open_args;

    fn args(items: &[&str]) -> Vec<String> {
        std::iter::once("javdb-desktop")
            .chain(items.iter().copied())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn single_bare_url_is_used() {
        let url = "https://javdb.com/v/AbCdE";
        assert_eq!(
            parse_initial_open_args(&args(&[url])),
            (false, Some(url.to_string()))
        );
    }

    #[test]
    fn bare_url_does_not_skip_start_minimized() {
        let url = "magnet:?xt=urn:btih:0123456789abcdef";
        assert_eq!(
            parse_initial_open_args(&args(&[url, "--start-minimized"])),
            (true, Some(url.to_string()))
        );
    }

    #[test]
    fn open_flag_with_start_minimized() {
        let url = "https://javdb.com/v/XyZ";
        assert_eq!(
            parse_initial_open_args(&args(&["--open", url, "--start-minimized"])),
            (true, Some(url.to_string()))
        );
    }

    #[test]
    fn first_bare_url_wins() {
        let first = "https://javdb.com/v/first";
        assert_eq!(
            parse_initial_open_args(&args(&[
                first,
                "https://javdb.com/v/second",
                "magnet:?xt=third"
            ])),
            (false, Some(first.to_string()))
        );
    }

    #[test]
    fn no_arguments_returns_none() {
        assert_eq!(parse_initial_open_args(&args(&[])), (false, None));
    }

    #[test]
    fn trailing_open_without_value_does_not_panic() {
        assert_eq!(parse_initial_open_args(&args(&["--open"])), (false, None));
        assert_eq!(
            parse_initial_open_args(&args(&["--open", "https://javdb.com/v/a", "--open"])),
            (false, Some("https://javdb.com/v/a".to_string()))
        );
    }
}
