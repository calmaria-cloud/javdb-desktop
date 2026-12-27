//! 短评海报卡片生成与观影年度报告渲染（纯 Rust `image` + `ab_glyph`，无需浏览器/字体光栅化外部工具）。
//!
//! 支持中文字体（Windows 微软雅黑 `msyh.ttc`），内置 6 种卡片主题风格：
//! `midnight`（暗金）、`paper`（纸白）、`ticket`（票根）、`neon`（霓虹）、`glass`（极光玻璃）、`minimal`（极简黑白）。

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::{Rgba, RgbaImage};

#[derive(Clone, Copy, Debug)]
pub struct CardTheme {
    pub id: &'static str,
    pub label: &'static str,
    pub bg_top: (u8, u8, u8),
    pub bg_bot: (u8, u8, u8),
    pub card_bg: (u8, u8, u8),
    pub accent: (u8, u8, u8),
    pub fg: (u8, u8, u8),
    pub dim: (u8, u8, u8),
}

pub const THEMES: &[CardTheme] = &[
    CardTheme {
        id: "midnight",
        label: "暗金夜色",
        bg_top: (18, 20, 28),
        bg_bot: (36, 30, 24),
        card_bg: (28, 31, 42),
        accent: (245, 166, 35),
        fg: (240, 242, 248),
        dim: (165, 170, 186),
    },
    CardTheme {
        id: "paper",
        label: "纸白书页",
        bg_top: (238, 232, 220),
        bg_bot: (220, 211, 194),
        card_bg: (252, 249, 243),
        accent: (186, 92, 28),
        fg: (44, 40, 36),
        dim: (112, 104, 94),
    },
    CardTheme {
        id: "ticket",
        label: "电影票根",
        bg_top: (32, 48, 66),
        bg_bot: (20, 32, 46),
        card_bg: (246, 242, 232),
        accent: (220, 58, 52),
        fg: (30, 34, 44),
        dim: (105, 110, 120),
    },
    CardTheme {
        id: "neon",
        label: "赛博霓虹",
        bg_top: (18, 10, 36),
        bg_bot: (40, 12, 54),
        card_bg: (26, 16, 48),
        accent: (0, 224, 214),
        fg: (245, 236, 255),
        dim: (188, 160, 224),
    },
    CardTheme {
        id: "glass",
        label: "极光渐变",
        bg_top: (24, 74, 92),
        bg_bot: (58, 34, 92),
        card_bg: (38, 54, 76),
        accent: (255, 196, 96),
        fg: (248, 250, 255),
        dim: (192, 206, 224),
    },
    CardTheme {
        id: "minimal",
        label: "极简黑白",
        bg_top: (248, 248, 248),
        bg_bot: (228, 228, 228),
        card_bg: (255, 255, 255),
        accent: (24, 24, 24),
        fg: (20, 20, 20),
        dim: (112, 112, 112),
    },
];

pub fn theme_by_id(id: &str) -> CardTheme {
    *THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

fn load_font() -> Result<FontArc, String> {
    for p in [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
        "C:\\Windows\\Fonts\\Deng.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(p) {
            if let Ok(f) = FontArc::try_from_vec(bytes) {
                return Ok(f);
            }
        }
    }
    Err("未找到中文字体（C:\\Windows\\Fonts\\msyh.ttc）".into())
}

fn draw_rect(img: &mut RgbaImage, x0: i32, y0: i32, w: i32, h: i32, color: Rgba<u8>) {
    let (max_w, max_h) = (img.width() as i32, img.height() as i32);
    for y in y0.max(0)..(y0 + h).min(max_h) {
        for x in x0.max(0)..(x0 + w).min(max_w) {
            let px = img.get_pixel_mut(x as u32, y as u32);
            if color[3] == 255 {
                *px = color;
            } else {
                let a = color[3] as u32;
                for c in 0..3 {
                    px[c] = ((color[c] as u32 * a + px[c] as u32 * (255 - a)) / 255) as u8;
                }
            }
        }
    }
}

/// 逐字符绘制文本并自动换行（中文按字宽、英文按单词宽度，支持长词折行），返回结束 Y 坐标。
fn draw_wrapped(
    img: &mut RgbaImage,
    font: &FontArc,
    text: &str,
    x: i32,
    y_start: i32,
    max_w: i32,
    px: f32,
    color: Rgba<u8>,
    line_height: f32,
    max_lines: usize,
) -> i32 {
    let sf = font.as_scaled(PxScale::from(px));
    let line_advance = sf.height() * (line_height / px).max(1.0);
    let mut cx = x as f32;
    let mut cy = y_start as f32;
    let mut line_count = 1usize;

    for ch in text.chars() {
        if ch == '\n' || line_count >= max_lines {
            if line_count >= max_lines && ch != '\n' {
                // 末行补省略号
                draw_str_at(img, font, "…", cx, cy, px, color);
                return (cy + line_advance) as i32;
            }
            cx = x as f32;
            cy += line_advance;
            line_count += 1;
            if line_count > max_lines {
                return cy as i32;
            }
            continue;
        }
        let gid = font.glyph_id(ch);
        let adv = sf.h_advance(gid);
        if cx + adv > (x + max_w) as f32 && cx > x as f32 {
            cx = x as f32;
            cy += line_advance;
            line_count += 1;
            if line_count > max_lines {
                draw_str_at(
                    img,
                    font,
                    "…",
                    cx,
                    y_start as f32 + (max_lines as f32 - 0.2) * line_advance,
                    px,
                    color,
                );
                return cy as i32;
            }
        }
        draw_glyph_sf(&sf, img, gid, cx, cy, color);
        cx += adv;
    }
    (cy + line_advance) as i32
}

fn draw_glyph_sf(
    sf: &ab_glyph::PxScaleFont<&FontArc>,
    img: &mut RgbaImage,
    gid: ab_glyph::GlyphId,
    x: f32,
    y_baseline: f32,
    color: Rgba<u8>,
) {
    let g = gid.with_scale_and_position(sf.scale(), ab_glyph::point(x, y_baseline));
    if let Some(outline) = sf.font().outline_glyph(g) {
        let bb = outline.px_bounds();
        outline.draw(|gx, gy, cov| {
            let px_x = bb.min.x as i32 + gx as i32;
            let px_y = bb.min.y as i32 + gy as i32;
            if px_x < 0 || px_y < 0 || px_x >= img.width() as i32 || px_y >= img.height() as i32 {
                return;
            }
            let dst = img.get_pixel_mut(px_x as u32, px_y as u32);
            let a = cov * (color[3] as f32 / 255.0);
            for c in 0..3 {
                dst[c] = ((color[c] as f32 * a) + (dst[c] as f32 * (1.0 - a))).round() as u8;
            }
            dst[3] = 255;
        });
    }
}

fn draw_str_at(
    img: &mut RgbaImage,
    font: &FontArc,
    s: &str,
    mut x: f32,
    y_baseline: f32,
    px: f32,
    color: Rgba<u8>,
) {
    let sf = font.as_scaled(PxScale::from(px));
    for ch in s.chars() {
        let gid = font.glyph_id(ch);
        draw_glyph_sf(&sf, img, gid, x, y_baseline, color);
        x += sf.h_advance(gid);
    }
}

fn draw_stars(
    img: &mut RgbaImage,
    x: i32,
    y: i32,
    score: u32,
    px: f32,
    active: Rgba<u8>,
    inactive: Rgba<u8>,
) -> i32 {
    // 五角星路径（近似）：用字体 ★ / ☆ 符号更稳
    let mut dummy = RgbaImage::new(4, 4);
    let _ = &mut dummy;
    let font = match load_font() {
        Ok(f) => f,
        Err(_) => return x,
    };
    let sf = font.as_scaled(PxScale::from(px));
    let mut cx = x as f32;
    for i in 0..5u32 {
        let gid = font.glyph_id(if i < score { '★' } else { '☆' });
        draw_glyph_sf(
            &sf,
            img,
            gid,
            cx,
            y as f32,
            if i < score { active } else { inactive },
        );
        cx += sf.h_advance(gid) + px * 0.12;
    }
    cx as i32
}

fn draw_gradient_bg(img: &mut RgbaImage, top: (u8, u8, u8), bot: (u8, u8, u8)) {
    let h = img.height().max(1) as f32;
    for y in 0..img.height() {
        let t = y as f32 / h;
        let r = (top.0 as f32 * (1.0 - t) + bot.0 as f32 * t) as u8;
        let g = (top.1 as f32 * (1.0 - t) + bot.1 as f32 * t) as u8;
        let b = (top.2 as f32 * (1.0 - t) + bot.2 as f32 * t) as u8;
        for x in 0..img.width() {
            img.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }
}

fn paste_cover(img: &mut RgbaImage, cover: Option<&RgbaImage>, x: u32, y: u32, w: u32, h: u32) {
    let Some(c) = cover else {
        draw_rect(
            img,
            x as i32,
            y as i32,
            w as i32,
            h as i32,
            Rgba([58, 62, 78, 255]),
        );
        return;
    };
    let ratio = c.width() as f32 / c.height().max(1) as f32;
    let target_ratio = w as f32 / h.max(1) as f32;
    let (cw, ch, ox, oy) = if ratio > target_ratio {
        let cw = ((c.height() as f32) * target_ratio) as u32;
        (cw, c.height(), (c.width().saturating_sub(cw)) / 2, 0)
    } else {
        let ch = ((c.width() as f32) / target_ratio) as u32;
        (c.width(), ch, 0, (c.height().saturating_sub(ch)) / 2)
    };
    let cropped = image::imageops::crop_imm(c, ox, oy, cw.max(1), ch.max(1)).to_image();
    let resized = image::imageops::resize(&cropped, w, h, image::imageops::FilterType::Triangle);
    image::imageops::overlay(img, &resized, x as i64, y as i64);
}

pub struct ReviewCardInput<'a> {
    pub code: &'a str,
    pub title: &'a str,
    pub score: u32,
    pub author: &'a str,
    pub content: &'a str,
    pub date: &'a str,
    pub theme_id: &'a str,
    pub cover: Option<&'a RgbaImage>,
}

/// 渲染短评卡片（1080×1350）。
pub fn render_review_card(input: &ReviewCardInput<'_>) -> Result<RgbaImage, String> {
    let theme = theme_by_id(input.theme_id);
    let font = load_font()?;
    let mut img = RgbaImage::new(1080, 1350);
    draw_gradient_bg(&mut img, theme.bg_top, theme.bg_bot);

    let acc = Rgba([theme.accent.0, theme.accent.1, theme.accent.2, 255]);
    let fg = Rgba([theme.fg.0, theme.fg.1, theme.fg.2, 255]);
    let dim = Rgba([theme.dim.0, theme.dim.1, theme.dim.2, 255]);
    let card = Rgba([theme.card_bg.0, theme.card_bg.1, theme.card_bg.2, 255]);

    // 卡片底板
    draw_rect(&mut img, 50, 50, 980, 1250, card);
    // 顶部色条
    draw_rect(&mut img, 50, 50, 980, 12, acc);

    if theme.id == "ticket" {
        // 票根打孔分割线
        for x in (80..1000).step_by(28) {
            draw_rect(&mut img, x, 520, 14, 4, dim);
        }
    }

    // 封面
    paste_cover(&mut img, input.cover, 90, 105, 310, 385);

    // 番号 + 星级 + 标题
    draw_str_at(&mut img, &font, input.code, 430.0, 160.0, 48.0, acc);
    let star_end = draw_stars(&mut img, 430, 225, input.score.min(5), 38.0, acc, dim);
    draw_str_at(
        &mut img,
        &font,
        "JavDB 精选短评",
        star_end as f32 + 24.0,
        225.0,
        26.0,
        dim,
    );
    let next_y = draw_wrapped(
        &mut img,
        &font,
        input.title,
        430,
        285,
        560,
        33.0,
        fg,
        42.0,
        4,
    );

    // 正文
    let body_start = if theme.id == "ticket" {
        565
    } else {
        next_y.max(520)
    };
    let content_end = draw_wrapped(
        &mut img,
        &font,
        input.content,
        100,
        body_start,
        880,
        40.0,
        fg,
        56.0,
        9,
    );

    // 底部作者与日期
    let foot_y = 1210f32.max(content_end as f32).min(1220f32) as i32;
    let foot_yf = foot_y as f32;
    draw_rect(&mut img, 100, foot_y - 70, 880, 2, dim);
    draw_str_at(
        &mut img,
        &font,
        &format!("@{}", input.author),
        100.0,
        foot_yf,
        32.0,
        acc,
    );
    draw_str_at(&mut img, &font, &input.date, 820.0, foot_yf, 28.0, dim);

    // 右下角品牌
    draw_str_at(
        &mut img,
        &font,
        "Generated by JavDB Desktop",
        690.0,
        1280.0,
        20.0,
        dim,
    );
    Ok(img)
}

#[derive(Clone, Debug, Default)]
pub struct AnnualReportData {
    pub year: i32,
    pub total_movies_indexed: usize,
    pub total_magnets_indexed: usize,
    pub total_reviews: usize,
    pub total_downloaded: usize,
    pub avg_score: f32,
    pub top_tags: Vec<(String, usize)>,
    pub top_codes: Vec<(String, String, f32)>,
}

pub fn render_annual_report(data: &AnnualReportData, theme_id: &str) -> Result<RgbaImage, String> {
    let theme = theme_by_id(theme_id);
    let font = load_font()?;
    let mut img = RgbaImage::new(1080, 1500);
    draw_gradient_bg(&mut img, theme.bg_top, theme.bg_bot);
    let acc = Rgba([theme.accent.0, theme.accent.1, theme.accent.2, 255]);
    let fg = Rgba([theme.fg.0, theme.fg.1, theme.fg.2, 255]);
    let dim = Rgba([theme.dim.0, theme.dim.1, theme.dim.2, 255]);

    draw_str_at(
        &mut img,
        &font,
        &format!("{} 观影年度报告", data.year),
        80.0,
        130.0,
        56.0,
        acc,
    );
    draw_str_at(
        &mut img,
        &font,
        "JavDB Desktop · 本地数据画像",
        80.0,
        190.0,
        28.0,
        dim,
    );

    // 四宫格指标
    let stats = [
        ("入库影片", data.total_movies_indexed.to_string()),
        ("收录磁链", data.total_magnets_indexed.to_string()),
        ("阅读/收录短评", data.total_reviews.to_string()),
        ("下载记录", data.total_downloaded.to_string()),
    ];
    for (i, (label, val)) in stats.iter().enumerate() {
        let col = (i % 2) as i32;
        let row = (i / 2) as i32;
        let x = 80 + col * 470;
        let y = 250 + row * 190;
        draw_rect(
            &mut img,
            x,
            y,
            450,
            165,
            Rgba([theme.card_bg.0, theme.card_bg.1, theme.card_bg.2, 255]),
        );
        draw_str_at(
            &mut img,
            &font,
            val,
            (x + 32) as f32,
            (y + 92) as f32,
            60.0,
            acc,
        );
        draw_str_at(
            &mut img,
            &font,
            label,
            (x + 32) as f32,
            (y + 138) as f32,
            26.0,
            dim,
        );
    }

    // 标签 Top 8 横条
    let mut y = 700i32;
    draw_str_at(&mut img, &font, "偏好标签 TOP 8", 80.0, y as f32, 34.0, fg);
    y += 40;
    let max_c = data.top_tags.iter().map(|x| x.1).max().unwrap_or(1).max(1) as f32;
    for (tag, cnt) in data.top_tags.iter().take(8) {
        let bw = ((*cnt as f32 / max_c) * 560.0) as i32;
        draw_str_at(&mut img, &font, tag, 80.0, (y + 30) as f32, 26.0, fg);
        draw_rect(&mut img, 300, y, bw, 34, acc);
        draw_str_at(
            &mut img,
            &font,
            &cnt.to_string(),
            880.0,
            (y + 28) as f32,
            26.0,
            dim,
        );
        y += 56;
    }

    y = y.max(1240) - 40;
    draw_str_at(
        &mut img,
        &font,
        &format!(
            "有评分影片平均分：{:.2}  ·  生成时间 {}",
            data.avg_score,
            chrono_now_string()
        ),
        80.0,
        1430.0,
        24.0,
        dim,
    );
    let _ = y;
    Ok(img)
}

fn chrono_now_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = crate::autodl::local_ymd(secs);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_card_renders_non_empty_png() {
        let cover_img = RgbaImage::from_pixel(200, 300, Rgba([120, 60, 90, 255]));
        for theme in THEMES {
            let input = ReviewCardInput {
                code: "START-689",
                title: "結婚前に身につけたい中文字幕测试标题 超長標題換行測試",
                score: 5,
                author: "iamerdiofc",
                content: "这是一个测试短评：剧情与演技都非常出色，中文字幕清晰。\n推荐收藏！",
                date: "2026-12-26",
                theme_id: theme.id,
                cover: Some(&cover_img),
            };
            let img = render_review_card(&input).unwrap();
            assert_eq!(img.dimensions(), (1080, 1350));
            // 检查不是纯色空图（存在不同像素颜色）
            let unique: std::collections::HashSet<[u8; 3]> =
                img.pixels().map(|p| [p[0], p[1], p[2]]).collect();
            assert!(
                unique.len() > 100,
                "主题 {} 颜色数过少 {}",
                theme.id,
                unique.len()
            );
        }
    }

    #[test]
    fn annual_report_renders() {
        let d = AnnualReportData {
            year: 2026,
            total_movies_indexed: 120,
            total_magnets_indexed: 540,
            total_reviews: 86,
            total_downloaded: 12,
            avg_score: 4.21,
            top_tags: vec![("剧情".into(), 50), ("中字".into(), 40)],
            top_codes: Vec::new(),
        };
        let img = render_annual_report(&d, "midnight").unwrap();
        assert_eq!(img.dimensions(), (1080, 1500));
    }
}
