//! 确定性回归测试（纯 egui RawInput，不依赖桌面鼠标/前台焦点）：
//! 使用真实生产按钮 `ui_kit::draw_action_button` 与磁链卡片三栏两行按钮布局，
//! 验证去掉行尾 `r.response.interact(Sense::click())` 后，行内所有按钮均可被单击触发。

use egui::{Context, Event, Frame, Margin, Modifiers, Pos2, RawInput, Rect, Vec2};
use javdb_desktop::ui_kit::{self, BtnKind};

#[derive(Default, Debug)]
struct Clicks {
    download_c: u32,
    copy_c: u32,
    save_c: u32,
    inspect_c: u32,
    col_x: f32,
    row_y: f32,
}

fn step(ctx: &Context, ev: Vec<Event>, c: &mut Clicks) {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1360.0, 860.0));
    let raw = RawInput {
        screen_rect: Some(screen),
        events: ev,
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            Frame::new()
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_min_width(1080.0);
                    let row_avail = ui.available_width();
                    let left_w = 136.0_f32;
                    let right_w = 262.0_f32.min((row_avail * 0.42).max(210.0));
                    let mid_w = (row_avail - left_w - right_w - 16.0).max(100.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.allocate_ui_with_layout(
                            Vec2::new(left_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(left_w);
                                ui.label("4.18 GB");
                            },
                        );
                        ui.add_space(8.0);
                        let mid_ui = ui.allocate_ui_with_layout(
                            Vec2::new(mid_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(mid_w);
                                let _ = ui.add(
                                    egui::Label::new("START-689.torrent")
                                        .sense(egui::Sense::click()),
                                );
                            },
                        );
                        let _ = mid_ui;
                        ui.add_space(8.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(right_w, 420.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(right_w);
                                c.col_x = ui.cursor().left();
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        c.row_y = ui.cursor().top();
                                        if ui_kit::draw_action_button(
                                            ui,
                                            None,
                                            "磁力下载",
                                            BtnKind::Primary,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            c.download_c += 1;
                                        }
                                        if ui_kit::draw_action_button(
                                            ui,
                                            None,
                                            "复制",
                                            BtnKind::Secondary,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            c.copy_c += 1;
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        if ui_kit::draw_action_button(
                                            ui,
                                            None,
                                            "收藏",
                                            BtnKind::Secondary,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            c.save_c += 1;
                                        }
                                        if ui_kit::draw_action_button(
                                            ui,
                                            None,
                                            "在线验车",
                                            BtnKind::Ghost,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            c.inspect_c += 1;
                                        }
                                    });
                                });
                            },
                        );
                    });
                });
        });
    });
}

fn click(ctx: &Context, p: Pos2, c: &mut Clicks) {
    step(ctx, vec![Event::PointerMoved(p)], c);
    step(
        ctx,
        vec![Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::default(),
        }],
        c,
    );
    step(
        ctx,
        vec![Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::default(),
        }],
        c,
    );
}

#[test]
fn all_four_row_buttons_respond_to_single_click() {
    let ctx = Context::default();
    let mut c = Clicks::default();
    step(&ctx, vec![], &mut c);
    let (bx, by) = (c.col_x, c.row_y);
    assert!(bx > 0.0 && by >= 0.0);

    // 按右列 2x2 按钮网格逐格扫描单击，确保四个按钮每个都能被点击命中且互不干扰。
    for row in 0..2 {
        for col in 0..2 {
            let mut best_gain = 0u32;
            for y_off in (row * 36 + 2..row * 36 + 30).step_by(6) {
                for x_off in (col * 120 + 4..col * 120 + 115).step_by(10) {
                    let before = (c.download_c, c.copy_c, c.save_c, c.inspect_c);
                    click(
                        &ctx,
                        Pos2::new(bx + x_off as f32, by + y_off as f32),
                        &mut c,
                    );
                    let after = (c.download_c, c.copy_c, c.save_c, c.inspect_c);
                    let gain = (after.0 - before.0)
                        + (after.1 - before.1)
                        + (after.2 - before.2)
                        + (after.3 - before.3);
                    if gain > best_gain {
                        best_gain = gain;
                    }
                }
            }
            println!("grid cell ({row}, {col}) max single-click gain = {best_gain}");
            assert_eq!(
                best_gain, 1,
                "网格格 ({row},{col}) 的单击未精确触发单个按钮（被行双击逻辑吞掉或连发）"
            );
        }
    }
}
