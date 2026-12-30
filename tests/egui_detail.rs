//! 纯 egui 输入和绘制回归测试，无需打开窗口或连接服务。
use egui::{pos2, vec2, Color32, Context, Event, Pos2, RawInput, Rect, Shape};
use javdb_desktop::ui_kit::{self, BtnKind, Icon};

#[test]
fn toolbar_icons_have_independent_click_targets() {
    let ctx = Context::default();
    let mut hits = Vec::new();
    let mut frame = |events| {
        let mut centers = Vec::new();
        let _ = ctx.run(
            RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        for icon in [Icon::Image, Icon::User, Icon::Settings, Icon::Power] {
                            let r = ui_kit::toolbar_button(ui, icon, "tool");
                            centers.push(r.rect.center());
                            if r.clicked() {
                                hits.push(icon);
                            }
                        }
                    });
                });
            },
        );
        centers
    };
    for pos in frame(vec![]) {
        frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }]);
        }
    }
    assert_eq!(hits, [Icon::Image, Icon::User, Icon::Settings, Icon::Power]);
}

#[test]
fn first_review_actions_do_not_fill_a_tall_scroll_area() {
    let ctx = Context::default();
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(2000., 1600.))),
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let mut heights = Vec::new();
                for _ in 0..2 {
                    let card = ui_kit::card_frame().show(ui, |ui| {
                        ui.label("One line");
                        let top = ui.cursor().top();
                        ui_kit::right_action_row(ui, |ui| {
                            ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Heart),
                                "Like",
                                BtnKind::Ghost,
                                true,
                            );
                            ui_kit::draw_action_button(ui, None, "Share", BtnKind::Ghost, true);
                        });
                        assert!(ui.cursor().top() - top <= 40.);
                    });
                    heights.push(card.response.rect.height());
                }
                assert_eq!(heights[0], heights[1]);
            });
        });
    });
}

#[test]
fn image_painting_preserves_proportions_and_layout() {
    let ctx = Context::default();
    let tex = ctx.load_texture(
        "portrait",
        egui::ColorImage::new([120, 160], Color32::WHITE),
        Default::default(),
    );
    let slot = Rect::from_min_size(pos2(16., 16.), vec2(320., 180.));
    let output = ctx.run(RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let before = ui.cursor();
            ui_kit::paint_image_fit(ui, slot, &tex, 8);
            ui_kit::paint_cover_crop(ui, slot, &tex, 120, 160, 8);
            assert_eq!(ui.cursor(), before);
        });
    });
    let images: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|s| {
            let Shape::Rect(r) = &s.shape else {
                return None;
            };
            let brush = r.brush.as_ref()?;
            (brush.fill_texture_id == tex.id()).then_some((r.rect, brush.uv))
        })
        .collect();
    assert_eq!(images.len(), 2);
    assert_eq!(
        images[0].0,
        Rect::from_center_size(slot.center(), vec2(120., 160.))
    );
    assert_eq!(images[0].1, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)));
    assert_eq!(images[1].0, slot);
    let cropped_ratio = images[1].1.aspect_ratio() * 120. / 160.;
    assert!((cropped_ratio - slot.aspect_ratio()).abs() < 0.001);
}

#[test]
fn high_dpi_preview_does_not_enlarge_the_fallback_pixels() {
    let ctx = Context::default();
    let tex = ctx.load_texture(
        "small",
        egui::ColorImage::new([160, 90], Color32::WHITE),
        Default::default(),
    );
    for dpi in [1.0, 1.25, 1.5, 2.0] {
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(dpi);
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui_kit::paint_image_fit(
                    ui,
                    Rect::from_min_size(pos2(16., 16.), vec2(350., 240.)),
                    &tex,
                    8,
                );
            });
        });
        let image = output
            .shapes
            .iter()
            .find_map(|s| {
                let Shape::Rect(r) = &s.shape else {
                    return None;
                };
                (r.brush.as_ref()?.fill_texture_id == tex.id()).then_some(r.rect)
            })
            .expect("painted preview");
        assert!((image.size() * dpi - vec2(160., 90.)).length() < 0.01);
    }
}

#[test]
fn small_text_and_primary_buttons_remain_readable_in_all_themes() {
    use javdb_desktop::theme::{LIGHT, OBSIDIAN, OCEAN};
    fn luminance(c: Color32) -> f32 {
        let linear = |byte: u8| {
            let x = byte as f32 / 255.0;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }
    let check = |fg, bg| {
        let (a, b) = (luminance(fg), luminance(bg));
        let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(contrast >= 4.5, "{fg:?} on {bg:?}: {contrast}");
    };
    for p in [OBSIDIAN, OCEAN, LIGHT] {
        for bg in [
            p.bg_window,
            p.bg_chrome,
            p.bg_input,
            p.card,
            p.card_hover,
            p.bg_hover_soft,
        ] {
            for fg in [
                p.text,
                p.text_dim,
                p.text_faint,
                p.accent_text,
                p.green,
                p.blue,
                p.red,
                p.purple,
            ] {
                check(fg, bg);
            }
        }
        check(p.on_accent, p.accent);
        check(p.on_accent, p.accent_hover);
    }
}

#[test]
fn loading_cards_fit_the_visible_width_at_all_column_preferences() {
    let ctx = Context::default();
    for width in [746., 1000., 1630.] {
        for cols in 3..=8 {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 640.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let available = ui.available_rect_before_wrap();
                        ui_kit::skeleton_grid(ui, cols);
                        assert!(ui.min_rect().right() <= available.right() + 1.);
                        assert!(ui.min_rect().bottom() <= available.bottom() + 1.);
                    });
                },
            );
        }
    }
}

#[test]
fn cookie_editor_only_reveals_content_during_press_and_keeps_a_bounded_height() {
    let ctx = Context::default();
    let original = "mock_cookie=local-test".repeat(100);
    let mut cookie = original.clone();
    let mut frame = |events| {
        let out = ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(720., 900.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let top = ui.cursor().top();
                    ui_kit::cookie_editor(ui, &mut cookie, 5);
                    assert!(ui.cursor().top() - top < 180.);
                });
            },
        );
        let mut button = None;
        let mut exposed = false;
        for s in out.shapes {
            if let Shape::Text(t) = s.shape {
                if t.galley.text() == "按住查看" {
                    button = Some(t.visual_bounding_rect().center());
                }
                exposed |= t.galley.text().contains("mock_cookie");
            }
        }
        (button.unwrap(), exposed)
    };
    let (pos, exposed) = frame(vec![]);
    assert!(!exposed);
    assert!(!frame(vec![Event::PointerMoved(pos)]).1);
    for pressed in [true, false] {
        let (_, exposed) = frame(vec![Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }]);
        assert_eq!(exposed, pressed);
    }
    assert_eq!(cookie, original);
}
