//! 通用 UI 组件与纯矢量图标库（不依赖 Emoji 字形，彻底解决豆腐块/缺字问题）。
//!
//! 所有颜色实时读取 `crate::theme::current_palette()`，切换主题立即全局生效。

use crate::theme::{self, Palette};
use egui::{
    Align2, Color32, CornerRadius as Rounding, FontId, Frame, Margin, Painter, Pos2, Rect,
    Response, RichText, Sense, Shape, Stroke, Ui, Vec2,
};

pub fn pal() -> Palette {
    theme::current_palette()
}

pub fn rgba_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_unmultiplied(
        f(a.r(), b.r()),
        f(a.g(), b.g()),
        f(a.b(), b.b()),
        f(a.a(), b.a()),
    )
}

pub fn fade_in_color(c: Color32, alpha: f32) -> Color32 {
    rgba_alpha(c, (c.a() as f32 * alpha.clamp(0.0, 1.0)) as u8)
}

/// 图标枚举：覆盖导航与操作中所有场景。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Home,
    Compass,
    Cloud,
    Bell,
    BellRing,
    Star,
    StarFill,
    Sparkles,
    Layers,
    Box,
    Tv,
    Film,
    Info,
    List,
    Trophy,
    Flame,
    Tag,
    Magnet,
    Grid,
    Heart,
    HeartFill,
    Clock,
    Download,
    Upload,
    Folder,
    Sliders,
    Database,
    Wand,
    Bolt,
    Settings,
    Power,
    ChevronDown,
    ChevronRight,
    ChevronLeft,
    ArrowLeft,
    ArrowRight,
    Search,
    Refresh,
    External,
    Copy,
    Check,
    Plus,
    X,
    Play,
    User,
    Users,
    Image,
    Keyboard,
    Palette,
    Link,
    Shield,
    Trash,
    Pin,
    Bookmark,
    Minimize,
    Subtitle,
    Globe,
}

fn arc(cx: f32, cy: f32, r: f32, a0: f32, a1: f32, steps: usize) -> Vec<Pos2> {
    (0..=steps)
        .map(|i| {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            Pos2::new(cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

fn circle_pts(cx: f32, cy: f32, r: f32) -> Vec<Pos2> {
    arc(cx, cy, r, 0.0, std::f32::consts::TAU, 36)
}

pub fn draw_icon(p: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let s = size / 20.0;
    let pt = |x: f32, y: f32| Pos2::new(center.x + x * s, center.y + y * s);
    let pts = |arr: &[(f32, f32)]| -> Vec<Pos2> { arr.iter().map(|(x, y)| pt(*x, *y)).collect() };
    let stroke = || Stroke::new(1.6 * s, color);
    let line = |arr: &[(f32, f32)]| {
        p.add(Shape::line(pts(arr), stroke()));
    };
    let closed = |arr: &[(f32, f32)]| {
        let mut v = pts(arr);
        if let Some(first) = v.first().copied() {
            v.push(first);
        }
        p.add(Shape::line(v, stroke()));
    };
    let seg = |x1: f32, y1: f32, x2: f32, y2: f32| {
        p.line_segment([pt(x1, y1), pt(x2, y2)], stroke());
    };
    let circ_stroke = |cx: f32, cy: f32, r: f32| {
        p.circle_stroke(pt(cx, cy), r * s, stroke());
    };
    let circ_fill = |cx: f32, cy: f32, r: f32| {
        p.circle_filled(pt(cx, cy), r * s, color);
    };
    let box_stroke = |x: f32, y: f32, w: f32, h: f32, r: f32| {
        p.rect_stroke(
            Rect::from_min_size(pt(x, y), Vec2::new(w * s, h * s)),
            Rounding::same((r * s) as u8),
            stroke(),
            egui::StrokeKind::Inside,
        );
    };
    let poly_arc = |cx: f32, cy: f32, r: f32, a0: f32, a1: f32, n: usize| {
        let v: Vec<Pos2> = arc(cx, cy, r, a0, a1, n)
            .into_iter()
            .map(|q| pt(q.x, q.y))
            .collect();
        p.add(Shape::line(v, stroke()));
    };

    match icon {
        Icon::Home => {
            line(&[(-8.0, -0.5), (0.0, -8.0), (8.0, -0.5)]);
            line(&[(-6.0, -2.5), (-6.0, 8.0), (6.0, 8.0), (6.0, -2.5)]);
            closed(&[(-2.0, 8.0), (-2.0, 2.0), (2.0, 2.0), (2.0, 8.0)]);
        }
        Icon::Compass => {
            p.add(Shape::closed_line(
                circle_pts(center.x, center.y, 8.0 * s),
                stroke(),
            ));
            p.add(Shape::convex_polygon(
                pts(&[(4.0, -4.0), (-1.2, -1.2), (-4.0, 4.0), (1.2, 1.2)]),
                rgba_alpha(color, 40),
                Stroke::new(1.4 * s, color),
            ));
        }
        Icon::Cloud => {
            closed(&[
                (-5.5, 5.5),
                (-7.8, 3.8),
                (-8.0, 0.8),
                (-6.2, -1.5),
                (-4.2, -1.8),
                (-3.5, -5.0),
                (0.0, -6.8),
                (3.8, -5.6),
                (5.0, -2.6),
                (7.6, -1.6),
                (8.2, 1.8),
                (6.5, 5.0),
                (3.5, 5.5),
            ]);
            seg(-5.5, 5.5, 3.5, 5.5);
        }
        Icon::Bell | Icon::BellRing => {
            closed(&[
                (-6.0, 4.0),
                (-4.5, 1.5),
                (-4.5, -2.5),
                (-3.0, -5.5),
                (0.0, -6.8),
                (3.0, -5.5),
                (4.5, -2.5),
                (4.5, 1.5),
                (6.0, 4.0),
            ]);
            seg(-7.0, 4.0, 7.0, 4.0);
            poly_arc(0.0, 4.5, 2.2, 0.25, std::f32::consts::PI - 0.25, 8);
            if icon == Icon::BellRing {
                seg(-7.5, -4.5, -6.0, -5.8);
                seg(7.5, -4.5, 6.0, -5.8);
            }
        }
        Icon::Sparkles => {
            closed(&[
                (0.0, -8.0),
                (2.0, -2.0),
                (8.0, 0.0),
                (2.0, 2.0),
                (0.0, 8.0),
                (-2.0, 2.0),
                (-8.0, 0.0),
                (-2.0, -2.0),
            ]);
            line(&[(6.0, -7.5), (6.8, -5.5), (8.5, -4.5)]);
        }
        Icon::Star | Icon::StarFill => {
            let star = [
                (0.0, -8.0),
                (2.3, -2.6),
                (8.0, -2.0),
                (3.6, 1.8),
                (5.0, 7.5),
                (0.0, 4.4),
                (-5.0, 7.5),
                (-3.6, 1.8),
                (-8.0, -2.0),
                (-2.3, -2.6),
            ];
            if icon == Icon::StarFill {
                p.add(Shape::convex_polygon(pts(&star), color, Stroke::NONE));
            } else {
                closed(&star);
            }
        }
        Icon::Layers => {
            closed(&[(0.0, -7.5), (8.0, -3.0), (0.0, 1.5), (-8.0, -3.0)]);
            line(&[(-8.0, 1.0), (0.0, 5.5), (8.0, 1.0)]);
            line(&[(-8.0, 5.0), (0.0, 9.0), (8.0, 5.0)]);
        }
        Icon::Box => {
            box_stroke(-7.0, -6.0, 14.0, 13.0, 2.0);
            seg(0.0, -6.0, 0.0, 7.0);
            line(&[(-7.0, -1.5), (0.0, 2.5), (7.0, -1.5)]);
        }
        Icon::Tv => {
            box_stroke(-8.0, -5.5, 16.0, 12.0, 2.0);
            line(&[(-3.0, -8.5), (0.0, -5.5), (3.0, -8.5)]);
            seg(-3.0, 9.5, 3.0, 9.5);
        }
        Icon::Film => {
            box_stroke(-8.0, -7.0, 16.0, 14.0, 2.0);
            for y in [-3.5, 0.0, 3.5] {
                seg(-7.0, y, -5.0, y);
                seg(5.0, y, 7.0, y);
            }
            line(&[(-1.5, -3.0), (3.5, 0.0), (-1.5, 3.0), (-1.5, -3.0)]);
        }
        Icon::Info => {
            p.add(Shape::closed_line(
                circle_pts(center.x, center.y, 8.0 * s),
                stroke(),
            ));
            seg(0.0, -2.0, 0.0, 5.0);
            circ_fill(0.0, -4.5, 1.0);
        }
        Icon::List => {
            for y in [-5.0, 0.0, 5.0] {
                seg(-3.0, y, 8.0, y);
                circ_fill(-7.0, y, 1.1);
            }
        }
        Icon::Trophy => {
            closed(&[
                (-5.0, -7.5),
                (5.0, -7.5),
                (5.0, -1.0),
                (2.0, 3.0),
                (-2.0, 3.0),
                (-5.0, -1.0),
            ]);
            poly_arc(
                -6.0,
                -4.0,
                2.8,
                std::f32::consts::FRAC_PI_2,
                std::f32::consts::PI * 1.5,
                8,
            );
            poly_arc(
                6.0,
                -4.0,
                2.8,
                -std::f32::consts::FRAC_PI_2,
                std::f32::consts::FRAC_PI_2,
                8,
            );
            seg(0.0, 3.0, 0.0, 7.0);
            seg(-4.0, 7.0, 4.0, 7.0);
        }
        Icon::Flame => {
            closed(&[
                (0.0, -8.0),
                (3.5, -3.5),
                (6.0, 0.0),
                (5.5, 4.5),
                (3.0, 7.5),
                (0.0, 8.0),
                (-3.0, 7.0),
                (-5.5, 4.0),
                (-5.0, -0.5),
                (-2.0, -3.0),
                (-1.5, 0.5),
                (1.0, -2.0),
            ]);
        }
        Icon::Tag => {
            closed(&[
                (-7.5, -7.5),
                (0.5, -7.5),
                (8.0, 0.0),
                (0.0, 8.0),
                (-7.5, 0.5),
            ]);
            circ_fill(-3.5, -3.5, 1.4);
        }
        Icon::Magnet => {
            line(&[(-6.5, 5.5), (-6.5, -0.5)]);
            line(&[(6.5, 5.5), (6.5, -0.5)]);
            poly_arc(
                0.0,
                -0.5,
                6.5,
                std::f32::consts::PI,
                std::f32::consts::TAU,
                16,
            );
            line(&[(-6.5, -0.5), (-2.5, -0.5), (-2.5, 5.5), (-6.5, 5.5)]);
            line(&[(2.5, 5.5), (2.5, -0.5), (6.5, -0.5)]);
            seg(-6.5, 2.5, -2.5, 2.5);
            seg(2.5, 2.5, 6.5, 2.5);
        }
        Icon::Grid => {
            for (x, y) in [(-7.0, -7.0), (1.5, -7.0), (-7.0, 1.5), (1.5, 1.5)] {
                box_stroke(x, y, 5.5, 5.5, 1.2);
            }
        }
        Icon::Heart | Icon::HeartFill => {
            let raw = pts(&[
                (0.0, 7.5),
                (-6.5, 1.5),
                (-8.0, -2.0),
                (-6.5, -5.5),
                (-3.0, -6.8),
                (0.0, -4.0),
                (3.0, -6.8),
                (6.5, -5.5),
                (8.0, -2.0),
                (6.5, 1.5),
            ]);
            if icon == Icon::HeartFill {
                p.add(Shape::convex_polygon(raw.clone(), color, Stroke::NONE));
            } else {
                let mut v = raw.clone();
                v.push(raw[0]);
                p.add(Shape::line(v, stroke()));
            }
        }
        Icon::Clock => {
            p.add(Shape::closed_line(
                circle_pts(center.x, center.y, 8.0 * s),
                stroke(),
            ));
            line(&[(0.0, -4.5), (0.0, 0.0), (3.5, 2.0)]);
        }
        Icon::Download => {
            line(&[(0.0, -7.5), (0.0, 3.0), (-4.5, -1.5)]);
            line(&[(0.0, 3.0), (4.5, -1.5)]);
            line(&[(-7.0, 4.5), (-7.0, 7.5), (7.0, 7.5), (7.0, 4.5)]);
        }
        Icon::Upload => {
            line(&[(0.0, 3.0), (0.0, -7.5), (-4.5, -3.0)]);
            line(&[(0.0, -7.5), (4.5, -3.0)]);
            line(&[(-7.0, 4.5), (-7.0, 7.5), (7.0, 7.5), (7.0, 4.5)]);
        }
        Icon::Folder => {
            closed(&[
                (-8.0, -5.5),
                (-2.5, -5.5),
                (-0.5, -3.0),
                (8.0, -3.0),
                (8.0, 6.5),
                (-8.0, 6.5),
            ]);
        }
        Icon::Sliders => {
            for (x, yk) in [(-5.0, -2.5), (0.0, 3.0), (5.0, -3.0)] {
                seg(x, -7.5, x, yk - 2.0);
                seg(x, yk + 2.0, x, 7.5);
                box_stroke(x - 2.2, yk - 2.0, 4.4, 4.0, 1.0);
            }
        }
        Icon::Database => {
            let top: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0 * std::f32::consts::TAU;
                    pt(7.0 * t.cos(), -4.5 + 2.4 * t.sin())
                })
                .collect();
            p.add(Shape::closed_line(top, Stroke::new(1.5 * s, color)));
            line(&[(-7.0, -4.5), (-7.0, 4.5)]);
            line(&[(7.0, -4.5), (7.0, 4.5)]);
            for cy in [-0.5, 3.8] {
                let ap: Vec<Pos2> = (0..=16)
                    .map(|i| {
                        let t = i as f32 / 16.0 * std::f32::consts::PI;
                        pt(7.0 * t.cos(), cy + 2.4 * t.sin())
                    })
                    .collect();
                p.add(Shape::line(ap, Stroke::new(1.4 * s, color)));
            }
            let bot: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0 * std::f32::consts::PI;
                    pt(7.0 * t.cos(), 4.5 + 2.4 * t.sin())
                })
                .collect();
            p.add(Shape::line(bot, Stroke::new(1.5 * s, color)));
        }
        Icon::Wand => {
            line(&[(-6.5, 6.5), (5.5, -5.5)]);
            for (x, y) in [(-2.0, -7.5), (4.0, -2.0), (7.5, -6.5), (6.5, 3.0)] {
                seg(x - 1.5, y, x + 1.5, y);
                seg(x, y - 1.5, x, y + 1.5);
            }
        }
        Icon::Bolt => {
            closed(&[
                (1.5, -8.5),
                (-6.0, 1.0),
                (-0.5, 1.0),
                (-2.0, 8.5),
                (6.0, -1.5),
                (0.5, -1.5),
            ]);
        }
        Icon::Settings => {
            let mut gear = Vec::new();
            for i in 0..32 {
                let ang = i as f32 * std::f32::consts::TAU / 32.0;
                let r: f32 = if i % 4 == 0 || i % 4 == 3 { 6.6 } else { 8.2 };
                gear.push(pt(r * ang.cos(), r * ang.sin()));
            }
            gear.push(gear[0]);
            p.add(Shape::line(gear, Stroke::new(1.5 * s, color)));
            p.add(Shape::closed_line(
                circle_pts(center.x, center.y, 2.8 * s),
                Stroke::new(1.5 * s, color),
            ));
        }
        Icon::Power => {
            poly_arc(
                0.0,
                0.5,
                7.0,
                -std::f32::consts::FRAC_PI_4,
                -std::f32::consts::PI * 1.75,
                24,
            );
            seg(0.0, -8.0, 0.0, -0.5);
        }
        Icon::ChevronDown => line(&[(-4.5, -2.0), (0.0, 2.5), (4.5, -2.0)]),
        Icon::ChevronRight => line(&[(-2.0, -4.5), (2.5, 0.0), (-2.0, 4.5)]),
        Icon::ChevronLeft => line(&[(2.0, -4.5), (-2.5, 0.0), (2.0, 4.5)]),
        Icon::ArrowLeft => {
            line(&[(7.0, 0.0), (-7.0, 0.0)]);
            line(&[(-2.5, -4.5), (-7.0, 0.0), (-2.5, 4.5)]);
        }
        Icon::ArrowRight => {
            line(&[(-7.0, 0.0), (7.0, 0.0)]);
            line(&[(2.5, -4.5), (7.0, 0.0), (2.5, 4.5)]);
        }
        Icon::Search => {
            circ_stroke(-1.5, -1.5, 5.5);
            seg(2.5, 2.5, 7.5, 7.5);
        }
        Icon::Refresh => {
            poly_arc(0.0, 0.0, 7.0, 0.5, -4.2, 20);
            line(&[(2.0, -8.5), (5.5, -4.5), (1.0, -3.0)]);
            line(&[(-2.0, 8.5), (-5.5, 4.5), (-1.0, 3.0)]);
            poly_arc(0.0, 0.0, 7.0, 3.6, -0.2, 16);
        }
        Icon::External => {
            closed(&[(-6.5, -5.5), (-6.5, 7.0), (6.5, 7.0), (6.5, 0.5)]);
            line(&[(0.0, -7.0), (7.0, -7.0), (7.0, 0.0)]);
            seg(-2.0, 2.0, 6.5, -6.5);
        }
        Icon::Copy => {
            box_stroke(-7.0, -4.5, 10.0, 11.5, 1.5);
            closed(&[
                (-3.0, -4.5),
                (-3.0, -7.5),
                (7.0, -7.5),
                (7.0, 4.0),
                (3.0, 4.0),
            ]);
        }
        Icon::Check => line(&[(-6.0, 0.0), (-2.0, 4.5), (6.0, -4.5)]),
        Icon::Plus => {
            seg(-6.5, 0.0, 6.5, 0.0);
            seg(0.0, -6.5, 0.0, 6.5);
        }
        Icon::X => {
            line(&[(-5.5, -5.5), (5.5, 5.5)]);
            line(&[(5.5, -5.5), (-5.5, 5.5)]);
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(
                pts(&[(-4.5, -7.0), (7.0, 0.0), (-4.5, 7.0)]),
                color,
                Stroke::NONE,
            ));
        }
        Icon::User | Icon::Users => {
            circ_stroke(0.0, -3.8, 3.8);
            poly_arc(
                0.0,
                7.8,
                6.2,
                -std::f32::consts::PI * 0.88,
                -std::f32::consts::PI * 0.12,
                16,
            );
            if icon == Icon::Users {
                poly_arc(4.2, -3.4, 2.8, -1.3, 1.3, 8);
                poly_arc(4.8, 8.0, 5.2, -1.15, -0.25, 8);
            }
        }
        Icon::Image => {
            box_stroke(-8.0, -6.5, 16.0, 13.0, 2.0);
            circ_fill(-3.5, -2.0, 1.8);
            line(&[(-7.0, 5.5), (-2.0, 0.5), (2.5, 4.5), (5.0, 2.0), (7.5, 4.5)]);
        }
        Icon::Keyboard => {
            box_stroke(-8.5, -5.5, 17.0, 11.0, 2.0);
            for y in [-2.5, 0.5] {
                for x in [-5.5, -2.0, 1.5, 5.0] {
                    seg(x, y, x + 1.0, y);
                }
            }
            seg(-4.0, 3.2, 4.0, 3.2);
        }
        Icon::Palette => {
            poly_arc(0.0, 0.0, 8.0, -0.3, 3.5, 24);
            closed(&[(-6.8, 4.0), (-3.5, 5.5), (-2.5, 2.5), (-5.5, 1.5)]);
            for (x, y) in [(-3.5, -3.5), (1.0, -4.5), (4.5, -1.5)] {
                circ_fill(x, y, 1.2);
            }
        }
        Icon::Link => {
            poly_arc(-2.5, -2.5, 4.2, -2.4, 0.6, 10);
            poly_arc(2.5, 2.5, 4.2, 0.7, 3.7, 10);
            seg(-2.0, 2.0, 2.0, -2.0);
        }
        Icon::Shield => {
            closed(&[
                (0.0, -8.0),
                (7.0, -5.5),
                (6.5, 1.5),
                (3.5, 5.5),
                (0.0, 8.0),
                (-3.5, 5.5),
                (-6.5, 1.5),
                (-7.0, -5.5),
            ]);
            line(&[(-3.0, -0.5), (-0.5, 2.0), (3.5, -2.5)]);
        }
        Icon::Trash => {
            line(&[(-7.0, -4.5), (7.0, -4.5)]);
            closed(&[(-5.0, -4.5), (-4.2, 7.5), (4.2, 7.5), (5.0, -4.5)]);
            line(&[(-2.5, -4.5), (-2.5, -7.0), (2.5, -7.0), (2.5, -4.5)]);
            seg(-1.5, -1.5, -1.5, 4.5);
            seg(1.5, -1.5, 1.5, 4.5);
        }
        Icon::Pin => {
            closed(&[
                (-4.0, -7.5),
                (4.0, -7.5),
                (3.0, -2.0),
                (6.0, 1.0),
                (-6.0, 1.0),
                (-3.0, -2.0),
            ]);
            seg(0.0, 1.0, 0.0, 8.0);
        }
        Icon::Bookmark => closed(&[
            (-5.0, -8.0),
            (5.0, -8.0),
            (5.0, 8.0),
            (0.0, 4.5),
            (-5.0, 8.0),
        ]),
        Icon::Minimize => {
            seg(-5.5, 2.5, 5.5, 2.5);
            line(&[(-4.0, -2.0), (0.0, -6.0), (4.0, -2.0)]);
        }
        Icon::Subtitle => {
            box_stroke(-8.5, -6.0, 17.0, 12.0, 2.0);
            seg(-5.5, 1.5, -1.0, 1.5);
            seg(1.0, 1.5, 5.5, 1.5);
        }
        Icon::Globe => {
            p.add(Shape::closed_line(
                circle_pts(center.x, center.y, 8.0 * s),
                stroke(),
            ));
            seg(-8.0, 0.0, 8.0, 0.0);
            let mut ell_l = Vec::new();
            let mut ell_r = Vec::new();
            for i in 0..=20 {
                let y = -8.0 + 16.0 * (i as f32 / 20.0);
                let w = (1.0 - (y / 8.0).powi(2)).max(0.0).sqrt() * 4.0;
                ell_l.push(pt(-w, y));
                ell_r.push(pt(w, y));
            }
            p.add(Shape::line(ell_l, Stroke::new(1.3 * s, color)));
            p.add(Shape::line(ell_r, Stroke::new(1.3 * s, color)));
        }
    }
}

pub fn icon_widget(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    draw_icon(ui.painter(), rect.center(), size, icon, color);
    resp
}

/// 顶栏按钮的整个方框都可点击，装饰性图标仍由 icon_widget 绘制。
pub fn toolbar_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    let active = resp.hovered() || resp.has_focus();
    if active {
        let bg = if resp.is_pointer_button_down_on() {
            p.card_active
        } else {
            p.bg_hover_soft
        };
        ui.painter().rect_filled(rect, Rounding::same(7), bg);
    }
    let fg = if icon == Icon::Power {
        p.red
    } else if active {
        p.accent_text
    } else {
        p.text_dim
    };
    draw_icon(ui.painter(), rect.center(), 20.0, icon, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

/// 仅在用户按住查看按钮时显示内容。长 JSON 不应把导入和保存按钮挤到很远的地方。
pub fn cookie_editor(ui: &mut Ui, cookie: &mut String, rows: usize) {
    let reveal = ui
        .horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("可粘贴完整 Cookie 或导出的 JSON 数组")
                    .size(12.0)
                    .color(pal().text_dim),
            );
            draw_action_button(ui, None, "按住查看", BtnKind::Secondary, !cookie.is_empty())
                .is_pointer_button_down_on()
        })
        .inner;
    let height = ui.text_style_height(&egui::TextStyle::Monospace) * rows as f32 + 10.0;
    egui::ScrollArea::vertical()
        .id_salt("cookie_editor")
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(cookie)
                    .password(!reveal)
                    .desired_width((ui.available_width() - 16.0).max(100.0))
                    .desired_rows(rows)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("_jdb_session=…"),
            );
        });
}

/// 在纵向容器内只占一行，避免把按钮居中到整个剩余页面中。
pub fn right_action_row(ui: &mut Ui, actions: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), ui.spacing().interact_size.y),
        egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
        actions,
    );
}

/// 无图标纯文字紧凑按钮（外观统一由 Visuals 控制）
pub fn plain_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).size(12.5)))
}

/// 纯矢量「图标 + 文字」按钮（手动绘制布局，支持悬浮高亮与强调样式）
pub fn draw_action_button(
    ui: &mut Ui,
    icon: Option<Icon>,
    text: &str,
    kind: BtnKind,
    enabled: bool,
) -> Response {
    let p = pal();
    let font = FontId::proportional(13.0);

    let icon_space = if icon.is_some() { 16.0 + 6.0 } else { 0.0 };
    let text_w = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE)
        .size()
        .x;
    let width = (text_w + icon_space + 24.0).max(58.0);
    let height = 30.0;
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(width, height),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled && ui.is_enabled(), text)
    });
    let hov = (resp.hovered() || resp.has_focus()) && enabled;
    let mut visuals_bg = match kind {
        BtnKind::Primary => p.accent,
        BtnKind::Secondary => p.card_active,
        BtnKind::Ghost => Color32::TRANSPARENT,
        BtnKind::Danger => rgba_alpha(p.red, 34),
        BtnKind::Success => rgba_alpha(p.green, 36),
    };
    let mut fg = match kind {
        BtnKind::Primary => p.on_accent,
        BtnKind::Secondary => p.text,
        BtnKind::Ghost => p.text_dim,
        BtnKind::Danger => p.red,
        BtnKind::Success => p.green,
    };
    let mut stroke = match kind {
        BtnKind::Primary => Stroke::NONE,
        BtnKind::Secondary => Stroke::new(1.0_f32, p.border),
        BtnKind::Ghost => Stroke::NONE,
        BtnKind::Danger => Stroke::new(1.0_f32, rgba_alpha(p.red, 80)),
        BtnKind::Success => Stroke::new(1.0_f32, rgba_alpha(p.green, 80)),
    };
    if hov {
        visuals_bg = match kind {
            BtnKind::Primary => p.accent_hover,
            BtnKind::Secondary => p.card_hover,
            BtnKind::Ghost => p.bg_hover_soft,
            BtnKind::Danger => rgba_alpha(p.red, 34),
            BtnKind::Success => rgba_alpha(p.green, 36),
        };
        if matches!(kind, BtnKind::Danger | BtnKind::Success) {
            stroke = Stroke::new(1.0_f32, fg);
        }
        if matches!(kind, BtnKind::Ghost) {
            stroke = Stroke::new(1.0_f32, p.border_light);
            fg = p.text;
        }
    }
    if !enabled {
        visuals_bg = p.card;
        fg = p.text_faint;
        stroke = Stroke::new(1.0_f32, rgba_alpha(p.border, 100));
    }
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), fg);
    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(7), visuals_bg);
    if stroke != Stroke::NONE {
        painter.rect_stroke(rect, Rounding::same(7), stroke, egui::StrokeKind::Inside);
    }
    let total_w = galley.size().x + icon_space;
    if enabled && resp.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            Rounding::same(8),
            Stroke::new(1.5_f32, p.accent_text),
            egui::StrokeKind::Outside,
        );
    }
    let start_x = if text.is_empty() {
        rect.center().x - 7.5
    } else {
        rect.left() + (rect.width() - total_w) * 0.5
    };
    if let Some(ic) = icon {
        draw_icon(
            painter,
            Pos2::new(start_x + 7.5, rect.center().y),
            15.0,
            ic,
            fg,
        );
    }
    let text_pos = Pos2::new(
        start_x + icon_space,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, fg);
    let r = resp;
    if hov {
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        r
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
    Success,
}

/// 状态/属性小胶囊徽标
pub fn badge(painter: &Painter, pos: Pos2, text: &str, fg: Color32, bg: Color32) -> f32 {
    badge_with(painter, pos, text, fg, bg, None)
}

pub fn badge_icon(
    painter: &Painter,
    pos: Pos2,
    icon: Icon,
    text: &str,
    fg: Color32,
    bg: Color32,
) -> f32 {
    badge_with(painter, pos, text, fg, bg, Some(icon))
}

fn badge_with(
    painter: &Painter,
    pos: Pos2,
    text: &str,
    fg: Color32,
    bg: Color32,
    icon: Option<Icon>,
) -> f32 {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(11.0), fg);
    let icon_w = if icon.is_some() { 13.0 + 4.0 } else { 0.0 };
    let w = galley.size().x + icon_w + 14.0;
    let h = 20.0;
    let rect = Rect::from_min_size(pos, Vec2::new(w, h));
    painter.rect_filled(rect, Rounding::same(6), bg);
    if let Some(ic) = icon {
        draw_icon(
            painter,
            Pos2::new(rect.left() + 11.0, rect.center().y),
            12.5,
            ic,
            fg,
        );
    }
    painter.galley(
        Pos2::new(
            rect.left() + 7.0 + icon_w,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
    w
}

/// 交互式胶囊筛选按钮
pub fn chip(ui: &mut Ui, text: &str, selected: bool) -> Response {
    chip_with(ui, None, text, selected)
}

pub fn chip_with(ui: &mut Ui, icon: Option<Icon>, text: &str, selected: bool) -> Response {
    let p = pal();
    let icon_w = if icon.is_some() { 13.0 + 5.0 } else { 0.0 };
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_string(),
        FontId::proportional(12.0),
        Color32::PLACEHOLDER,
    );
    let width = (ui.max_rect().width() - icon_w - 22.0).clamp(48.0, 260.0);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    let w = galley.size().x + icon_w + 22.0;
    let h = 27.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let hov = resp.hovered();
    let (bg, stroke_c, fg_c) = if selected {
        (p.accent_soft, rgba_alpha(p.accent, 120), p.accent_text)
    } else if hov {
        (p.card_hover, p.border_light, p.text)
    } else {
        (p.card, p.border, p.text_dim)
    };
    ui.painter().rect_filled(rect, Rounding::same(14), bg);
    ui.painter().rect_stroke(
        rect,
        Rounding::same(14),
        Stroke::new(1.0_f32, stroke_c),
        egui::StrokeKind::Inside,
    );
    if let Some(ic) = icon {
        draw_icon(
            ui.painter(),
            Pos2::new(rect.left() + 17.0, rect.center().y),
            13.0,
            ic,
            fg_c,
        );
    }
    let resp = if elided {
        resp.on_hover_text(text)
    } else {
        resp
    };
    ui.painter().galley(
        Pos2::new(
            rect.left() + 11.0 + icon_w,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg_c,
    );
    if hov {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// 统一卡片容器 Frame
pub fn card_frame() -> Frame {
    let p = pal();
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(Rounding::same(12))
        .inner_margin(Margin::symmetric(16, 14))
}

pub fn soft_card_frame() -> Frame {
    let p = pal();
    Frame::new()
        .fill(p.bg_chrome)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(Rounding::same(10))
        .inner_margin(Margin::symmetric(14, 10))
}

/// 分区卡片（带矢量图标标题、可选副标题与右侧操作区）
pub fn section_card<R>(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    subtitle: &str,
    right: impl FnOnce(&mut Ui),
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let p = pal();
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(Rounding::same(12))
        .inner_margin(Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                icon_widget(ui, icon, 18.0, p.accent_text);
                ui.add_space(2.0);
                ui.label(
                    RichText::new(title)
                        .font(theme::bold_font(15.5))
                        .color(p.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    right(ui);
                });
            });
            if !subtitle.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(subtitle).size(12.0).color(p.text_dim));
            }
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            content(ui)
        })
        .inner
}

/// 页面大标题栏（图标方块 + 标题 + 副标题 + 右侧操作区）
pub fn page_header(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    subtitle: &str,
    right: impl FnOnce(&mut Ui),
) {
    let p = pal();
    ui.horizontal(|ui| {
        let (sq, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
        ui.painter()
            .rect_filled(sq, Rounding::same(11), p.accent_soft);
        ui.painter().rect_stroke(
            sq,
            Rounding::same(11),
            Stroke::new(1.0_f32, rgba_alpha(p.accent, 60)),
            egui::StrokeKind::Inside,
        );
        draw_icon(ui.painter(), sq.center(), 21.0, icon, p.accent_text);
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.add_space(1.0);
            ui.label(
                RichText::new(title)
                    .font(theme::bold_font(21.0))
                    .color(p.text),
            );
            if !subtitle.is_empty() {
                ui.label(RichText::new(subtitle).size(12.0).color(p.text_dim));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            right(ui);
        });
    });
    ui.add_space(12.0);
}

/// 空状态面板
pub fn empty_state(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    desc: &str,
    action: Option<&str>,
) -> Option<Response> {
    let p = pal();
    let mut clicked = None;
    ui.add_space(36.0);
    ui.vertical_centered(|ui| {
        Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(Rounding::same(16))
            .inner_margin(Margin::symmetric(40, 30))
            .show(ui, |ui| {
                ui.set_min_width(380.0);
                ui.vertical_centered(|ui| {
                    let (sq, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
                    ui.painter()
                        .rect_filled(sq, Rounding::same(16), p.accent_soft);
                    draw_icon(ui.painter(), sq.center(), 28.0, icon, p.accent_text);
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(title)
                            .font(theme::bold_font(17.0))
                            .color(p.text),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(desc).size(12.5).color(p.text_dim));
                    if let Some(act) = action {
                        ui.add_space(14.0);
                        clicked = Some(draw_action_button(
                            ui,
                            Some(Icon::Sparkles),
                            act,
                            BtnKind::Primary,
                            true,
                        ));
                    }
                });
            });
    });
    clicked
}

/// 加载占位和实际影片列表使用相同的列数、间距与卡片尺寸。
pub(crate) struct MovieGrid {
    pub cols: usize,
    pub gap: f32,
    pub card_w: f32,
    pub cover_h: f32,
    pub card_h: f32,
}

impl MovieGrid {
    pub fn capacity(width: f32) -> usize {
        ((width / 175.0).floor() as usize).clamp(2, 8)
    }

    pub fn new(width: f32, preferred: usize, compact: bool) -> Self {
        let cols = preferred.clamp(2, 8).min(Self::capacity(width));
        let gap = if compact { 12.0 } else { 15.0 };
        let card_w = ((width - gap * (cols as f32 - 1.0)) / cols as f32).max(140.0);
        let cover_h = (card_w - 16.0) * if compact { 0.62 } else { 0.64 };
        let info_h = if compact { 92.0 } else { 104.0 };
        Self {
            cols,
            gap,
            card_w,
            cover_h,
            card_h: 8.0 + cover_h + info_h,
        }
    }

    pub fn skeleton(&self, ui: &mut Ui) {
        let p = pal();
        let t = (ui.input(|i| i.time) as f32 * 2.4).sin() * 0.5 + 0.5;
        let base = lerp_color(p.card, p.card_hover, t);
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let rows = ((area.height() / (self.card_h + self.gap)).ceil() as usize).min(16);
        for r in 0..rows {
            for c in 0..self.cols {
                let pos = area.min
                    + Vec2::new(
                        c as f32 * (self.card_w + self.gap),
                        r as f32 * (self.card_h + self.gap),
                    );
                let rect = Rect::from_min_size(pos, Vec2::new(self.card_w, self.card_h));
                painter.rect_filled(rect, Rounding::same(12), p.card);
                painter.rect_stroke(
                    rect,
                    Rounding::same(12),
                    Stroke::new(1.0_f32, p.border),
                    egui::StrokeKind::Inside,
                );
                let cover = Rect::from_min_size(
                    pos + Vec2::splat(8.0),
                    Vec2::new(self.card_w - 16.0, self.cover_h),
                );
                painter.rect_filled(cover, Rounding::same(8), base);
                for (dy, scale) in [(12.0, 0.48), (37.0, 0.91), (57.0, 0.65)] {
                    let bar = Rect::from_min_size(
                        cover.left_bottom() + Vec2::new(2.0, dy),
                        Vec2::new(cover.width() * scale, 12.0),
                    );
                    painter.rect_filled(bar, Rounding::same(4), p.bg_hover_soft);
                }
            }
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(90));
    }
}

pub fn skeleton_grid(ui: &mut Ui, cols: usize) {
    MovieGrid::new(ui.available_width(), cols, false).skeleton(ui);
}

/// 在矩形内垂直绘制渐变色带（用于 Hero 遮罩）
pub fn vertical_gradient(
    painter: &Painter,
    rect: Rect,
    top: Color32,
    bottom: Color32,
    top_alpha: u8,
    bottom_alpha: u8,
) {
    let steps = 32;
    let h = rect.height() / steps as f32;
    for i in 0..steps {
        let t0 = i as f32 / steps as f32;
        let a = top_alpha as f32 + (bottom_alpha as f32 - top_alpha as f32) * t0;
        let col = Color32::from_rgba_unmultiplied(top.r(), top.g(), top.b(), a as u8);
        let r = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + h * i as f32),
            Pos2::new(rect.right(), rect.top() + h * (i + 1) as f32 + 1.0),
        );
        let _ = lerp_color(top, bottom, t0);
        painter.rect_filled(r, Rounding::ZERO, col);
    }
}

/// 绘制封面图片（保持比例填满并居中裁切，原生圆角网格）
pub fn paint_cover_crop(
    ui: &mut Ui,
    rect: Rect,
    tex: &egui::TextureHandle,
    tw: u32,
    th: u32,
    rounding: u8,
) {
    let ratio = tw as f32 / th.max(1) as f32;
    let box_ratio = rect.width() / rect.height().max(1.0);
    let (uw, uh) = if ratio > box_ratio {
        (box_ratio / ratio, 1.0)
    } else {
        (1.0, ratio / box_ratio)
    };
    let uv = Rect::from_min_size(Pos2::new(0.5 - uw * 0.5, 0.5 - uh * 0.5), Vec2::new(uw, uh));
    // UV 已经按目标比例裁切，直接画到预留区域，避免再次按原图比例缩放并推进布局。
    egui::Image::new(tex)
        .uv(uv)
        .corner_radius(rounding)
        .paint_at(ui, rect);
}

/// 完整显示截图和竖版封面，不将低分辨率的备用图放大到超过其实际像素。
pub fn paint_image_fit(ui: &Ui, rect: Rect, tex: &egui::TextureHandle, rounding: u8) {
    let size = tex.size_vec2();
    let scale = (rect.width() / size.x)
        .min(rect.height() / size.y)
        .min(1.0 / ui.ctx().pixels_per_point());
    egui::Image::new(tex)
        .corner_radius(rounding)
        .paint_at(ui, Rect::from_center_size(rect.center(), size * scale));
}

/// 表单行：左侧固定宽度标签 + 右侧内容
pub fn form_row(ui: &mut Ui, label: &str, add_contents: impl FnOnce(&mut Ui)) {
    let p = pal();
    ui.horizontal(|ui| {
        let h = 30.0;
        let (r, _) = ui.allocate_exact_size(Vec2::new(128.0, h), Sense::hover());
        ui.painter().text(
            Pos2::new(r.left(), r.center().y - 7.0),
            Align2::LEFT_TOP,
            label,
            FontId::proportional(13.0),
            p.text_dim,
        );
        add_contents(ui);
    });
}

/// 键值信息行（标签固定宽度，值用正文色）
pub fn kv_row(ui: &mut Ui, label: &str, value: &str) {
    if value.trim().is_empty() {
        return;
    }
    let p = pal();
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(13.0).color(p.text_dim))
            .on_hover_text(label);
        // 用占位宽度对齐：先在 76px 方框里画标签更整齐
    });
}

/// 对齐良好的键值行（标签固定宽度）
pub fn kv_aligned(ui: &mut Ui, label: &str, value: &str) {
    if value.trim().is_empty() {
        return;
    }
    let p = pal();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let galley =
            ui.painter()
                .layout_no_wrap(value.to_string(), FontId::proportional(13.0), p.text);
        ui.allocate_ui(Vec2::new(74.0, 22.0), |ui| {
            ui.label(RichText::new(label).size(13.0).color(p.text_dim));
        });
        let _ = galley;
        ui.label(RichText::new(value).size(13.0).color(p.text));
    });
}

/// 分段选择器（胶囊滑块风格）：options = [(值, 文案)]，返回是否变化
pub fn segmented<T: PartialEq + Clone>(
    ui: &mut Ui,
    options: &[(T, &str)],
    current: &mut T,
) -> bool {
    let p = pal();
    let mut changed = false;
    Frame::new()
        .fill(p.bg_input)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(Rounding::same(10))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (val, label) in options {
                let sel = current == val;
                let txt_color = if sel { p.accent_text } else { p.text_dim };
                let btn =
                    egui::Button::new(RichText::new(*label).size(12.5).strong().color(txt_color))
                        .fill(if sel {
                            p.card_active
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if sel {
                                rgba_alpha(p.accent, 90)
                            } else {
                                Color32::TRANSPARENT
                            },
                        ))
                        .corner_radius(Rounding::same(7))
                        .min_size(Vec2::new(0.0, 26.0));
                if ui.add(btn).clicked() && !sel {
                    *current = val.clone();
                    changed = true;
                }
            }
        });
    changed
}

/// 状态指示灯（圆点 + 文本）
pub fn status_pill(ui: &mut Ui, text: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(text.chars().count() as f32 * 12.5 + 30.0, 26.0),
        Sense::hover(),
    );
    let p = pal();
    ui.painter()
        .rect_filled(rect, Rounding::same(13), p.bg_hover_soft);
    ui.painter()
        .circle_filled(Pos2::new(rect.left() + 13.0, rect.center().y), 3.8, color);
    ui.painter().text(
        Pos2::new(rect.left() + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(12.0),
        color,
    );
}
