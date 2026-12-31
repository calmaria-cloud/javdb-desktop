//! 从 ui.rs 拆出的 `settings` 视图实现（同一 impl 块拆分，可访问 JavDbApp 私有字段）。
//! 布局：顶部页头 + 左侧二级分类导航 + 右侧分类内容独立滚动 + 底部常驻操作栏。
#![allow(clippy::all, dead_code, unused_variables, unused_mut)]

use super::super::*;
use crate::theme;
use crate::ui_kit::{self, BtnKind, Icon};
use egui::{Pos2, Rect};

const SETTINGS_SECTIONS: [(Icon, &str, &str); 6] = [
    (Icon::User, "账号与凭证", "Cookie 登录态与 App JWT"),
    (Icon::Globe, "网络与线路", "VPS 隧道、镜像与代理"),
    (Icon::Download, "下载与自动化", "下载器、自动下载与播放器"),
    (Icon::Bell, "订阅与推送", "追更检查与系统通知"),
    (Icon::Palette, "外观与系统", "主题、字号、系统与更新"),
    (Icon::Shield, "备份与帮助", "云备份恢复与常见问题"),
];

impl crate::ui::JavDbApp {
    pub(in crate::ui) fn draw_settings(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        self.settings_section = self.settings_section.min(SETTINGS_SECTIONS.len() - 1);

        // 1. 顶部页头（右侧放分类快速跳转）
        let mut jump_to: Option<usize> = None;
        ui_kit::page_header(
            ui,
            Icon::Settings,
            "设置中心",
            "管理账号凭证、网络线路、下载集成与界面外观",
            |ui| {
                let cur_label = SETTINGS_SECTIONS[self.settings_section].1;
                ComboBox::from_id_salt("settings_quick_jump")
                    .width(168.0)
                    .selected_text(format!("分类：{cur_label}"))
                    .show_ui(ui, |ui| {
                        for (i, (_, title, _)) in SETTINGS_SECTIONS.iter().enumerate() {
                            if ui
                                .selectable_label(self.settings_section == i, *title)
                                .clicked()
                            {
                                jump_to = Some(i);
                            }
                        }
                    });
            },
        );
        if let Some(i) = jump_to {
            self.settings_section = i;
        }

        // 预留底部常驻操作栏高度与间距
        let full_w = ui.available_width();
        let mid_h = (ui.available_height() - 76.0).max(160.0);
        // 窄窗和大字号用页头的分类下拉框，优先给表单和常驻保存栏留空间。
        let body = egui::TextStyle::Body.resolve(ui.style()).size;
        let show_nav = full_w >= 960.0 + (body - 14.0).max(0.0) * 20.0 && mid_h >= 440.0;
        let jump = self.settings_target.take();
        let scroll_end = self.settings_scroll_end;
        self.settings_scroll_end = false;

        // 2. 中间左右分栏区域（整体不滚动）
        let (content_rect, _) = ui.allocate_exact_size(Vec2::new(full_w, mid_h), Sense::hover());
        // 表单是独立子区域。单个长字段不得扩大父布局并将底部的保存按钮推到屏幕之外。
        let mut content = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(content_rect)
                .layout(Layout::left_to_right(Align::Min)),
        );
        content.set_clip_rect(content.clip_rect().intersect(content_rect));
        content.scope(|ui| {
            if show_nav {
                // 左列：固定宽 196px 二级分类导航
                ui.allocate_ui_with_layout(
                    Vec2::new(196.0, mid_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_height(mid_h);
                        Frame::new()
                            .fill(p.bg_chrome)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(Rounding::same(12))
                            .inner_margin(Margin::symmetric(10, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(mid_h - 22.0);
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("设置分类")
                                        .size(11.5)
                                        .strong()
                                        .color(p.text_faint),
                                );
                                ui.add_space(6.0);
                                for (idx, (icon, title, desc)) in
                                    SETTINGS_SECTIONS.iter().enumerate()
                                {
                                    self.settings_nav_item(ui, idx, *icon, title, desc);
                                    ui.add_space(4.0);
                                }

                                // 底部小提示：当前草稿与已保存配置的同步说明
                                ui.add_space(12.0);
                                ui.separator();
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(
                                        "主题切换即时生效；其余草稿修改需点击底部保存后应用。",
                                    )
                                    .size(11.0)
                                    .color(p.text_dim),
                                );
                            });
                    },
                );

                ui.add_space(12.0);
            }

            // 右列：剩余宽度内独立垂直滚动，只渲染当前分类的卡片
            let rem_w = ui.available_width();
            ui.allocate_ui_with_layout(
                Vec2::new(rem_w, mid_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(rem_w);
                    ui.set_min_height(mid_h);
                    let mut sa = ScrollArea::vertical()
                        .id_salt(("settings_content", self.settings_section))
                        .auto_shrink([false, false]);
                    if scroll_end {
                        sa = sa.vertical_scroll_offset(99999.0);
                    } else if matches!(
                        jump,
                        Some(SettingsTarget::Cookie | SettingsTarget::Downloader)
                    ) {
                        sa = sa.vertical_scroll_offset(0.0);
                    }
                    sa.show(ui, |ui| {
                        ui.set_width((ui.available_width() - 10.0).max(1.0));
                        ui.add_space(2.0);
                        match self.settings_section {
                            0 => {
                                self.settings_group_cookie(ui);
                                ui.add_space(12.0);
                                if jump == Some(SettingsTarget::AppLogin) {
                                    ui.scroll_to_cursor(Some(Align::Min));
                                }
                                self.settings_group_app_jwt(ui);
                                ui.add_space(12.0);
                                self.settings_group_cred_security(ui);
                            }
                            1 => {
                                self.settings_group_tunnel(ui);
                                ui.add_space(12.0);
                                if jump == Some(SettingsTarget::Network) {
                                    ui.scroll_to_cursor(Some(Align::Min));
                                }
                                self.settings_group_network(ui);
                                ui.add_space(12.0);
                                self.settings_group_line_health(ui);
                                ui.add_space(12.0);
                                self.settings_group_diagnostics(ui);
                            }
                            2 => {
                                self.settings_group_downloader(ui);
                                ui.add_space(12.0);
                                self.settings_group_auto_dl(ui);
                                ui.add_space(12.0);
                                self.settings_group_player_115(ui);
                            }
                            3 => {
                                self.settings_group_subs(ui);
                            }
                            4 => {
                                self.settings_group_appearance(ui);
                                ui.add_space(12.0);
                                self.settings_group_device_identity(ui);
                            }
                            5 => {
                                self.settings_group_backup(ui);
                                ui.add_space(12.0);
                                self.settings_group_webdav(ui);
                                ui.add_space(12.0);
                                self.settings_group_faq(ui);
                            }
                            _ => {}
                        }
                        ui.add_space(6.0);
                    });
                },
            );
        });

        // 3. 底部常驻操作栏（不在 ScrollArea 内）
        ui.add_space(10.0);
        let sec_name = SETTINGS_SECTIONS[self.settings_section].1;
        let mut do_reset = false;
        let bar = Frame::new()
            .fill(p.bg_chrome)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(Rounding::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(30.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("当前分类：{sec_name}"))
                            .size(12.5)
                            .strong()
                            .color(p.accent_text),
                    );
                    if ui.available_width() >= 530.0 {
                        ui.label(
                            RichText::new("主题即时生效，其他修改请保存")
                                .size(11.5)
                                .color(p.text_dim),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Check),
                            "保存并应用全部设置",
                            BtnKind::Primary,
                            true,
                        )
                        .on_hover_text("保存并立即应用全部设置（停留在当前页面，可继续配置）")
                        .clicked()
                        {
                            actions.push(UiAction::SaveSettings);
                        }
                        ui.add_space(8.0);
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Refresh),
                            "还原草稿",
                            BtnKind::Ghost,
                            true,
                        )
                        .on_hover_text("放弃未保存修改，恢复为当前已保存的配置")
                        .clicked()
                        {
                            do_reset = true;
                        }
                    });
                });
            });
        if do_reset {
            self.reset_settings_drafts();
            self.toast("已还原为当前已保存的设置草稿");
        }
        // 顶部分隔线强调
        ui.painter().line_segment(
            [
                egui::Pos2::new(bar.response.rect.left(), bar.response.rect.top()),
                egui::Pos2::new(bar.response.rect.right(), bar.response.rect.top()),
            ],
            Stroke::new(1.0_f32, p.border),
        );
    }

    /// 左侧导航单项（42px 高，选中态背景 + 3px 高亮条 + 矢量图标）
    fn settings_nav_item(&mut self, ui: &mut Ui, idx: usize, icon: Icon, label: &str, desc: &str) {
        let p = ui_kit::pal();
        let selected = self.settings_section == idx;
        let w = ui.available_width().max(140.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 42.0), Sense::click());
        let bg = if selected {
            p.accent_soft
        } else if resp.hovered() {
            p.bg_hover_soft
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, Rounding::same(8), bg);
        }
        if selected {
            let bar = egui::Rect::from_min_max(
                egui::Pos2::new(rect.left(), rect.top() + 8.0),
                egui::Pos2::new(rect.left() + 3.0, rect.bottom() - 8.0),
            );
            ui.painter().rect_filled(bar, Rounding::same(2), p.accent);
        }
        let icon_color = if selected { p.accent_text } else { p.text_dim };
        ui_kit::draw_icon(
            ui.painter(),
            egui::Pos2::new(rect.left() + 23.0, rect.center().y),
            18.0,
            icon,
            icon_color,
        );
        let text_color = if selected { p.accent_text } else { p.text };
        ui.painter().text(
            egui::Pos2::new(rect.left() + 40.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            if selected {
                theme::bold_font(13.5)
            } else {
                egui::FontId::proportional(13.5)
            },
            text_color,
        );
        if selected {
            ui_kit::draw_icon(
                ui.painter(),
                egui::Pos2::new(rect.right() - 14.0, rect.center().y),
                13.0,
                Icon::ChevronRight,
                p.accent_text,
            );
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let resp = resp.on_hover_text(format!("{label} — {desc}"));
        if resp.clicked() {
            self.settings_section = idx;
        }
    }

    // ─────────────────────────────────────────────────────────────
    // 1. 网络与线路
    // ─────────────────────────────────────────────────────────────

    fn settings_group_tunnel(&mut self, ui: &mut Ui) {
        let running = self.cfg.tunnel.enabled && self.tunnel_online;
        ui_kit::section_card(
            ui,
            Icon::Globe,
            "自建 VPS 备用隧道（高级 SSH SOCKS5）",
            "默认无需开启：直连或填写代理地址即可访问",
            |ui| {
                if running {
                    ui_kit::status_pill(ui, "隧道运行中", ui_kit::pal().green);
                } else {
                    ui_kit::status_pill(ui, "未运行", ui_kit::pal().text_faint);
                }
            },
            |ui| {
                ui.set_width(ui.available_width());
                ui.label("使用直连或下方的备用代理时，请保持关闭。使用自己的 SSH 服务器时，请填写主机、端口、用户名和私钥路径。");
                ui.add_space(6.0);
                ui.checkbox(
                    &mut self.settings_draft.tunnel.enabled,
                    "启用自建 VPS SSH 隧道（保存后生效）",
                );

                ui.horizontal_wrapped(|ui| {
                    ui.label("SSH 主机:");
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.tunnel.ssh_host)
                            .desired_width(160.0),
                    );
                    ui.label("端口:");
                    ui.add(
                        egui::DragValue::new(&mut self.settings_draft.tunnel.ssh_port)
                            .range(1..=65535),
                    );
                    ui.label("用户:");
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.tunnel.ssh_user)
                            .desired_width(120.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("本地 SOCKS5 端口:");
                    ui.add(
                        egui::DragValue::new(&mut self.settings_draft.tunnel.local_port)
                            .range(1024..=65535),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("私钥路径:");
                    let w = (ui.available_width() - 20.0).clamp(240.0, 560.0);
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.tunnel.key_path)
                            .desired_width(w),
                    );
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Play),
                        "启动 / 重启隧道",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        if self.settings_draft.tunnel.ssh_host.trim().is_empty() {
                            self.toast("请先填写 SSH 服务器主机地址再启动隧道");
                            return;
                        }
                        self.settings_draft.tunnel.enabled = true;
                        self.cfg.tunnel = self.settings_draft.tunnel.clone();
                        self.images.tunnel_cfg = self.cfg.tunnel.clone();
                        let _ = save_config(&self.cfg);
                        let _ = self.cmd_tx.send(WorkerCmd::StopTunnel {
                            tunnel: self.cfg.tunnel.clone(),
                        });
                        let _ = self.cmd_tx.send(WorkerCmd::EnsureTunnel {
                            tunnel: self.cfg.tunnel.clone(),
                        });
                        self.toast("正在启动 SSH 隧道…");
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Power),
                        "关闭隧道",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        self.settings_draft.tunnel.enabled = false;
                        self.cfg.tunnel.enabled = false;
                        self.images.tunnel_cfg = self.cfg.tunnel.clone();
                        let _ = save_config(&self.cfg);
                        let _ = self.cmd_tx.send(WorkerCmd::StopTunnel {
                            tunnel: self.cfg.tunnel.clone(),
                        });
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        "测试出口 IP 与 JavDB",
                        BtnKind::Secondary,
                        !self.network_testing,
                    )
                    .clicked()
                    {
                        self.network_testing = true;
                        self.network_test_result = None;
                        let _ = self.cmd_tx.send(WorkerCmd::TestNetwork {
                            base_url: self.settings_draft.base_url.clone(),
                            proxy: self.settings_draft.proxy.clone(),
                            tunnel: self.settings_draft.tunnel.clone(),
                            cookie: self.cookie_draft.clone(),
                        });
                    }
                    if self.network_testing {
                        ui.spinner();
                    }
                });
                if let Some(res) = &self.network_test_result {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(res)
                            .size(12.0)
                            .color(Color32::from_rgb(160, 220, 170)),
                    );
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("隧道状态：{}", self.tunnel_status_msg))
                        .size(11.0)
                        .color(c_text_dim()),
                );
            },
        );
    }

    fn settings_group_network(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::Link,
            "网络与镜像站点",
            "站点域名、备用代理、超时与图片缓存目录",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.label("站点地址（默认 https://javdb.com；国内可换用下方官方可用镜像）：");
                let url_w = (ui.available_width() - 20.0).clamp(280.0, 680.0);
                ui.add(
                    TextEdit::singleline(&mut self.settings_draft.base_url).desired_width(url_w),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("快捷填入（含 /about 实时官方域名）:");
                    let mut list = vec![
                        "https://javdb.com".to_string(),
                        "https://javdb586.com".to_string(),
                        "https://javdb581.com".to_string(),
                    ];
                    for d in &self.official_domains {
                        if !list.contains(d) {
                            list.push(d.clone());
                        }
                    }
                    for u in list {
                        if ui_kit::chip(ui, &u, self.settings_draft.base_url == u).clicked() {
                            self.settings_draft.base_url = u;
                        }
                    }
                });
                ui.add_space(8.0);
                ui.label("备用代理（关闭 SSH 隧道后生效）：");
                let proxy_w = (ui.available_width() - 20.0).clamp(260.0, 560.0);
                ui.add(
                    TextEdit::singleline(&mut self.settings_draft.proxy)
                        .desired_width(proxy_w)
                        .hint_text(
                            "留空为直连，或 http://127.0.0.1:7897 / socks5://127.0.0.1:10808",
                        ),
                );
                ui.add_space(8.0);
                ui_kit::form_row(ui, "请求超时（秒）", |ui| {
                    ui.add(Slider::new(&mut self.settings_draft.timeout_secs, 10..=90));
                });
                ui.add_space(8.0);
                ui.label("图片缓存目录（留空使用默认 %APPDATA%\\JavDBDesktop\\images）：");
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 110.0).clamp(220.0, 560.0);
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.image_dir).desired_width(w),
                    );
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Folder),
                        "浏览…",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.settings_draft.image_dir = dir.to_string_lossy().to_string();
                        }
                    }
                });
            },
        );
    }

    // ─────────────────────────────────────────────────────────────
    // 0. 账号与凭证
    // ─────────────────────────────────────────────────────────────

    fn settings_group_cookie(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::User,
            "Cookie 登录态",
            "用于搜索、查看完整磁链和同步想看或看过的影片。凭证加密保存在本机。",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.label("浏览器登录 JavDB 后，可在开发者工具的「网络」面板中复制本站请求头的 Cookie，或导入浏览器导出的文件。");
                ui.add_space(6.0);
                ui_kit::cookie_editor(ui, &mut self.cookie_draft, 5);
                ui.add_space(6.0);
                ui.label("从 Cookie 文件导入:");
                ui.horizontal_wrapped(|ui| {
                    let w = (ui.available_width() - 210.0).clamp(200.0, 720.0);
                    ui.add(TextEdit::singleline(&mut self.cookie_file_path).desired_width(w))
                        .on_hover_text(&self.cookie_file_path);
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Upload),
                        "读取文件",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        match import_cookie_file(&self.cookie_file_path) {
                            Ok(ck) => {
                                self.cookie_draft = ck;
                                self.toast("已读取 Cookie 到上方文本框（点保存后生效）");
                            }
                            Err(e) => self.toast(e),
                        }
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Folder),
                        "浏览…",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Cookie", &["json", "txt"])
                            .pick_file()
                        {
                            self.cookie_file_path = p.to_string_lossy().to_string();
                        }
                    }
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Check),
                        "保存并验证 Cookie",
                        BtnKind::Primary,
                        true,
                    )
                    .clicked()
                    {
                        let cookie = crate::config::normalize_cookie_input(&self.cookie_draft);
                        if let Err(e) =
                            crate::config::save_with_secrets(&mut self.cfg, &["cookie"], |cfg| {
                                cfg.set_cookie_plain(&cookie)
                            })
                        {
                            self.toast(format!("保存 Cookie 失败：{e}"));
                            return;
                        }
                        self.settings_draft
                            .cookie_enc
                            .clone_from(&self.cfg.cookie_enc);
                        self.cookie_draft = cookie;
                        self.reset_web_session();
                        self.session_checking = true;
                        let _ = self.cmd_tx.send(WorkerCmd::CheckSession {
                            request_id: self.requests.session.advance(),
                            base_url: self.cfg.base_url.clone(),
                            cookie: self.cfg.cookie_plain(),
                            proxy: self.cfg.proxy.clone(),
                            tunnel: self.cfg.tunnel.clone(),
                        });
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Trash),
                        "清除 Cookie",
                        BtnKind::Danger,
                        true,
                    )
                    .clicked()
                    {
                        self.cookie_draft.clear();
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::External),
                        "打开 JavDB 登录页（浏览器）",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        let _ = open::that(format!(
                            "{}/login",
                            self.settings_draft.base_url.trim_end_matches('/')
                        ));
                    }
                });
            },
        );
    }

    fn settings_group_app_jwt(&mut self, ui: &mut Ui) {
        let has_jwt = self.cfg.app_auth.has_jwt();
        let exp = self.cfg.app_auth.jwt_exp;
        ui_kit::section_card(
            ui,
            Icon::Shield,
            "App JWT 登录",
            "解锁进阶搜索 / 幸运随机 / 短评发现 / App 排行 / App 通知（与网页 Cookie 独立）",
            |ui| {
                if has_jwt {
                    let expired = exp != 0 && exp <= subs::now_ts();
                    ui_kit::status_pill(
                        ui,
                        if expired {
                            "JWT 已过期"
                        } else {
                            "JWT 已保存"
                        },
                        if expired {
                            ui_kit::pal().red
                        } else {
                            ui_kit::pal().green
                        },
                    );
                    if exp != 0 {
                        ui.label(format!("有效期至 {}", fmt_ts(exp)));
                    }
                } else {
                    ui_kit::status_pill(ui, "未保存 JWT", ui_kit::pal().text_faint);
                }
            },
            |ui| {
                ui.set_width(ui.available_width());
                ui.label("App 登录账号为邮箱，与网页 Cookie 独立。JWT 与密码优先保存在 Windows 凭据管理器（不可用时回退 DPAPI 加密）。");
                ui.horizontal(|ui| {
                    ui.label("账号(邮箱):");
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.app_auth.username)
                            .desired_width(260.0),
                    );
                    ui.label("密码:");
                    ui.add(
                        TextEdit::singleline(&mut self.app_login_pwd_draft)
                            .password(true)
                            .desired_width((ui.available_width() - 12.0).min(220.0)),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("图形验证码:");
                    let r = ui.add(
                        TextEdit::singleline(&mut self.app_captcha_input)
                            .desired_width(120.0)
                            .hint_text("输入图中字符"),
                    );
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        "获取 / 刷新验证码",
                        BtnKind::Secondary,
                        !self.app_captcha_loading,
                    )
                    .clicked()
                    {
                        self.request_app_captcha();
                    }
                    if self.app_captcha_loading {
                        ui.spinner();
                    }
                    let _ = r;
                });
                if let Some(tex) = &self.app_captcha_tex {
                    let size = tex.size_vec2();
                    let h = 64.0;
                    let w = size.x * (h / size.y.max(1.0));
                    ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::new(w, h)));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Check),
                        "登录 App 并保存 JWT",
                        BtnKind::Primary,
                        true,
                    )
                    .clicked()
                    {
                        self.submit_app_login();
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Shield),
                        "验证已保存的 JWT",
                        BtnKind::Secondary,
                        self.cfg.app_auth.has_jwt(),
                    )
                    .clicked()
                    {
                        let tok = self.cfg.app_auth.jwt();
                        let _ = self.cmd_tx.send(WorkerCmd::AppVerifyJwt {
                            token: tok,
                            proxy: self.cfg.proxy.clone(),
                            tunnel: self.cfg.tunnel.clone(),
                        });
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::X),
                        "退出 App JWT 登录",
                        BtnKind::Danger,
                        has_jwt,
                    )
                    .clicked()
                    {
                        if let Err(e) =
                            crate::config::save_with_secrets(&mut self.cfg, &["app_jwt"], |cfg| {
                                cfg.app_auth.set_jwt("", 0, "")
                            })
                        {
                            self.toast(format!("退出 App 失败：{e}"));
                            return;
                        }
                        self.settings_draft.app_auth = self.cfg.app_auth.clone();
                        self.reset_app_session();
                        self.app_jwt_status = Some(Err("已清除本地 App JWT".into()));
                    }
                });
                match &self.app_jwt_status {
                    Some(Ok(s)) => ui.colored_label(Color32::from_rgb(120, 220, 150), s.clone()),
                    Some(Err(e)) => ui.colored_label(Color32::from_rgb(240, 140, 110), e.clone()),
                    None => ui.label(RichText::new("状态：未登录 App JWT").color(c_text_dim())),
                };
            },
        );
    }

    // ─────────────────────────────────────────────────────────────
    // 2. 下载与自动化
    // ─────────────────────────────────────────────────────────────

    fn settings_group_downloader(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::Download,
            "下载器集成（qBittorrent / aria2）",
            "磁链一键下发、进度跟踪、自动重命名与生成 NFO 海报",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.label("启用后：详情页每条磁链旁出现「发送下载」按钮；「下载管理」页实时显示进度；完成后可自动按「[番号] 标题」重命名并生成 NFO 与海报（保存目录需本机可访问）。");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("下载器:");
                    ComboBox::from_id_salt("dl_client")
                        .width(230.0)
                        .selected_text(self.settings_draft.download.client_label())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.settings_draft.download.client,
                                String::new(),
                                "未启用",
                            );
                            ui.selectable_value(
                                &mut self.settings_draft.download.client,
                                "qbittorrent".to_string(),
                                "qBittorrent（Web API v2）",
                            );
                            ui.selectable_value(
                                &mut self.settings_draft.download.client,
                                "aria2".to_string(),
                                "aria2（JSON-RPC）",
                            );
                        });
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(
                        &mut self.settings_draft.download.auto_rename,
                        "完成后按「[番号] 标题」重命名",
                    );
                    ui.checkbox(
                        &mut self.settings_draft.download.write_nfo,
                        "完成后生成 NFO 和海报",
                    );
                });
                match self.settings_draft.download.client.as_str() {
                    "qbittorrent" => {
                        ui.horizontal(|ui| {
                            ui.label("WebUI 地址:");
                            ui.add(
                                TextEdit::singleline(&mut self.settings_draft.download.qb_url)
                                    .desired_width(230.0)
                                    .hint_text("http://127.0.0.1:8080"),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("用户名:");
                            ui.add(
                                TextEdit::singleline(&mut self.settings_draft.download.qb_username)
                                    .desired_width(100.0),
                            );
                            ui.label("密码:");
                            ui.add(
                                TextEdit::singleline(&mut self.qb_password_draft)
                                    .password(true)
                                    .desired_width(140.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("分类:");
                            ui.add(
                                TextEdit::singleline(&mut self.settings_draft.download.qb_category)
                                    .desired_width(120.0)
                                    .hint_text("javdb"),
                            );
                            ui.label("保存路径:");
                            ui.add(
                                TextEdit::singleline(
                                    &mut self.settings_draft.download.qb_save_path,
                                )
                                .desired_width((ui.available_width() - 12.0).min(480.0))
                                .hint_text("留空使用默认路径"),
                            );
                        });
                        ui.label(RichText::new("提示：qBittorrent → 工具 → 选项 → Web UI 需启用 Web 用户界面；若开启「Host header 验证」，需在「服务器域名」加入 127.0.0.1 或关闭该验证。").size(11.0).color(c_text_dim()));
                    }
                    "aria2" => {
                        ui.horizontal(|ui| {
                            ui.label("JSON-RPC 地址:");
                            ui.add(
                                TextEdit::singleline(&mut self.settings_draft.download.aria2_url)
                                    .desired_width(300.0)
                                    .hint_text("http://127.0.0.1:6800/jsonrpc"),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("RPC Secret:");
                            ui.add(
                                TextEdit::singleline(&mut self.aria2_token_draft)
                                    .password(true)
                                    .desired_width(140.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("下载目录（留空用 aria2 默认）:");
                            ui.add(
                                TextEdit::singleline(&mut self.settings_draft.download.aria2_dir)
                                    .desired_width(360.0),
                            );
                        });
                        ui.label(RichText::new("提示：aria2 需以 --enable-rpc 启动；完成后的本地重命名与 NFO 需要下载目录在本机可访问。").size(11.0).color(c_text_dim()));
                    }
                    _ => {
                        ui.label(
                            RichText::new(
                                "当前未启用下载器：磁链仍可复制 / 调起系统 BT / 导出 TXT。",
                            )
                            .size(12.0)
                            .color(c_text_dim()),
                        );
                    }
                }
                ui.label(
                    RichText::new("密码 / Secret 使用 Windows DPAPI 加密保存（与 Cookie 相同）。")
                        .size(11.0)
                        .color(c_text_dim()),
                );
            },
        );
    }

    fn settings_group_auto_dl(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::Bolt,
            "自动下载安全阀",
            "配合「订阅追更」中的自动下载开关使用，防止过量或误下",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(
                        &mut self.settings_draft.auto_download.enabled,
                        "启用订阅自动下载（总开关）",
                    );
                    ui.label("每日上限:");
                    ui.add(Slider::new(
                        &mut self.settings_draft.auto_download.daily_limit,
                        1..=100,
                    ));
                });
                ui.checkbox(
                    &mut self.settings_draft.auto_download.skip_downloaded,
                    "跳过已下载或已自动下发的番号",
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("失败重试次数（暂缺磁链/网络错误）:");
                    ui.add(Slider::new(
                        &mut self.settings_draft.auto_download.max_retries,
                        0..=8,
                    ));
                });
                ui.horizontal(|ui| {
                    ui.label("重试间隔基数（分钟）:");
                    ui.add(
                        Slider::new(
                            &mut self.settings_draft.auto_download.retry_base_minutes,
                            15..=720,
                        )
                        .logarithmic(true),
                    );
                });
                ui.checkbox(
                    &mut self.settings_draft.auto_download.exclude_ltx,
                    "排除 LTX / 破解 / 无水印 等破解磁链（防下错版本）",
                );
                ui.horizontal(|ui| {
                    ui.label("黑名单关键字:");
                    let w = (ui.available_width() - 20.0).clamp(240.0, 520.0);
                    ui.add(
                        TextEdit::singleline(
                            &mut self.settings_draft.auto_download.blacklist_keywords,
                        )
                        .desired_width(w),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("白名单关键字（留空不限）:");
                    let w = (ui.available_width() - 20.0).clamp(240.0, 520.0);
                    ui.add(
                        TextEdit::singleline(
                            &mut self.settings_draft.auto_download.whitelist_keywords,
                        )
                        .desired_width(w),
                    );
                });
                ui.checkbox(
                    &mut self.settings_draft.auto_download.mark_watched_on_done,
                    "下载完成且观看后自动标记云端「看过」（不联网时仅记本地观看历史）",
                );
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(
                        &mut self.settings_draft.auto_download.quiet_enabled,
                        "免打扰时段:",
                    );
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.auto_download.quiet_start)
                            .desired_width(56.0),
                    );
                    ui.label("至");
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.auto_download.quiet_end)
                            .desired_width(56.0),
                    );
                });
            },
        );
    }

    fn settings_group_player_115(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::Tv,
            "外部播放器与 115 离线下载",
            "本地播放器调起参数与 115 网盘离线推送凭证",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label("播放器路径:");
                    let w = (ui.available_width() - 110.0).min(480.0);
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.player_ext.path)
                            .desired_width(w)
                            .hint_text("留空自动查找 mpv、VLC 或 PotPlayer"),
                    );
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Folder),
                        "浏览…",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("播放器", &["exe"])
                            .pick_file()
                        {
                            self.settings_draft.player_ext.path = p.to_string_lossy().to_string();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("额外参数模板:");
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.player_ext.extra_args)
                            .desired_width(420.0)
                            .hint_text("--referrer={referer}"),
                    );
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("115 Cookie:");
                    ui.add(
                        TextEdit::singleline(&mut self.offline_115_cookie_draft)
                            .desired_width(420.0)
                            .password(true)
                            .hint_text("UID=…; CID=…"),
                    );
                });
                ui.label(RichText::new("提示：115 离线下载 Cookie 可从浏览器登录 115.com 后 F12 复制；推送在详情页磁链或磁力收藏页「推送 115」按钮。").size(11.0).color(c_text_dim()));
            },
        );
    }

    // ─────────────────────────────────────────────────────────────
    // 3. 订阅与推送
    // ─────────────────────────────────────────────────────────────

    fn settings_group_subs(&mut self, ui: &mut Ui) {
        let auto_poll = self.settings_draft.subs.auto_poll;
        ui_kit::section_card(
            ui,
            Icon::Bell,
            "订阅追更",
            "自动检查订阅更新并通过 Windows 系统通知提醒",
            |ui| {
                if auto_poll {
                    ui_kit::status_pill(ui, "自动检查已开启", ui_kit::pal().green);
                } else {
                    ui_kit::status_pill(ui, "自动检查已关闭", ui_kit::pal().text_faint);
                }
            },
            |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.settings_draft.subs.auto_poll, "开启自动检查更新");
                    ui.label("间隔（分钟）:");
                    ui.add(Slider::new(
                        &mut self.settings_draft.subs.poll_minutes,
                        5..=240,
                    ));
                    ui.checkbox(
                        &mut self.settings_draft.subs.windows_toast,
                        "发现新片时弹 Windows 系统通知",
                    );
                });
                ui.label(RichText::new("订阅的演员 / 系列 / 片商 / 标签 / 关键词可在左侧「订阅追更」导航页管理；首次检查只建立基线，不会把已有影片当成新片。").size(11.0).color(c_text_dim()));
            },
        );

        ui.add_space(12.0);
        let p = ui_kit::pal();
        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui_kit::icon_widget(ui, Icon::Clock, 20.0, p.accent_text);
                ui.add_space(4.0);
                ui.label(RichText::new("当前追更状态一览").strong().color(p.text));
            });
            ui.add_space(6.0);
            ui_kit::kv_aligned(
                ui,
                "自动检查",
                if self.settings_draft.subs.auto_poll {
                    "已开启（保存设置后按新间隔执行）"
                } else {
                    "未开启（仅手动刷新订阅时检查）"
                },
            );
            ui_kit::kv_aligned(
                ui,
                "检查间隔",
                &format!("每 {} 分钟检查一次", self.settings_draft.subs.poll_minutes),
            );
            ui_kit::kv_aligned(
                ui,
                "系统通知",
                if self.settings_draft.subs.windows_toast {
                    "发现新片时发送 Windows 原生通知"
                } else {
                    "仅更新应用内订阅列表与未读标记"
                },
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("提示：订阅的具体条目与单条「自动下载」开关请在左侧主导航「订阅追更」页面管理。")
                    .size(11.5)
                    .color(p.text_dim),
            );
        });
    }

    // ─────────────────────────────────────────────────────────────
    // 4. 外观与系统
    // ─────────────────────────────────────────────────────────────

    fn settings_group_appearance(&mut self, ui: &mut Ui) {
        let p = ui_kit::pal();
        let mut picked_theme: Option<&'static str> = None;
        let mut apply_autostart = false;
        let mut check_update = false;
        let mut download_update = false;
        let mut restart_update = false;

        // 主题预览卡 4 张
        ui_kit::section_card(
            ui,
            Icon::Palette,
            "主题外观",
            "四套配色实时切换，点击立即应用并保存主题偏好",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                let presets = theme::theme_presets();
                ui.horizontal_wrapped(|ui| {
                    for (id, name, accent_c) in presets {
                        let sel = self.settings_draft.appearance.theme == id;
                        if self
                            .settings_theme_card(ui, id, name, accent_c, sel)
                            .clicked()
                        {
                            picked_theme = Some(id);
                        }
                        ui.add_space(8.0);
                    }
                });
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("字号缩放:");
                    ui.add(
                        Slider::new(&mut self.settings_draft.appearance.font_scale, 0.85..=1.4)
                            .fixed_decimals(2),
                    );
                    ui.label(
                        RichText::new("（点击底部「保存并应用全部设置」后生效）")
                            .size(11.5)
                            .color(p.text_dim),
                    );
                });
                ui.checkbox(
                    &mut self.settings_draft.appearance.compact_grid,
                    "紧凑卡片模式（减小卡片高度与信息密度）",
                );
            },
        );
        if let Some(id) = picked_theme {
            self.set_theme(id);
        }

        ui.add_space(12.0);
        // 剪贴板与系统集成（托盘、开机自启）
        ui_kit::section_card(
            ui,
            Icon::Settings,
            "剪贴板与系统集成",
            "剪贴板自动识别番号、窗口关闭行为与开机自启动",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.checkbox(
                    &mut self.settings_draft.clipboard.watch_clipboard,
                    "剪贴板监听（复制番号自动打开）",
                );
                ui.checkbox(
                    &mut self.close_to_tray,
                    "点击关闭(X)时最小化到托盘而不退出（默认关闭：点 X 直接退出程序）",
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.auto_start_enabled, "开机自动启动");
                    ui.checkbox(
                        &mut self.settings_draft.subs.start_minimized_on_boot,
                        "开机自启时静默最小化到托盘",
                    );
                });
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Check),
                    "应用开机自启设置",
                    BtnKind::Secondary,
                    true,
                )
                .clicked()
                {
                    apply_autostart = true;
                }
            },
        );
        if apply_autostart {
            match crate::autostart::set_autostart(
                self.auto_start_enabled,
                self.settings_draft.subs.start_minimized_on_boot,
            ) {
                Ok(msg) => self.toast(msg),
                Err(e) => self.toast(format!("设置开机自启失败：{e}")),
            }
        }

        ui.add_space(12.0);
        // 检查、下载、重启分别由用户确认。
        ui_kit::section_card(
            ui,
            Icon::Cloud,
            "客户端更新",
            "手动检查新版本。下载前验证清单签名，下载后核对文件。",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label("更新清单 URL:");
                    let w = (ui.available_width() - 120.0).clamp(220.0, 680.0);
                    let address = ui.add_enabled(
                        !self.update_checking && !self.update_staging,
                        TextEdit::singleline(&mut self.settings_draft.update.update_manifest_url)
                            .desired_width(w)
                            .hint_text("留空使用默认更新地址"),
                    );
                    address
                        .clone()
                        .on_hover_text(&self.settings_draft.update.update_manifest_url);
                    if address.changed() {
                        self.update_info = None;
                        self.update_staged_exe = None;
                        self.update_check_msg = None;
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        "检查更新",
                        BtnKind::Secondary,
                        !self.update_checking && !self.update_staging,
                    )
                    .clicked()
                    {
                        check_update = true;
                    }
                });
                ui.label(
                    RichText::new(format!(
                        "当前版本：v{} · 本地数据目录：{}（崩溃日志在 logs 子目录）",
                        env!("CARGO_PKG_VERSION"),
                        crate::config::default_data_dir().display()
                    ))
                    .size(11.0)
                    .color(c_text_dim()),
                );
                if self.update_checking {
                    ui.label("正在检查更新…");
                } else if let Some(msg) = &self.update_check_msg {
                    ui.label(msg.clone());
                }
                if self.cfg.update.last_check_at > 0 {
                    let ts = self.cfg.update.last_check_at as i64;
                    let (y, mo, d) = crate::autodl::local_ymd(ts);
                    let (h, mi) = crate::autodl::local_hhmm(ts);
                    ui.label(
                        RichText::new(format!(
                            "上次检查时间：{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}"
                        ))
                        .size(11.0)
                        .color(c_text_dim()),
                    );
                }
                if let Some(info) = self.update_info.clone() {
                    ui.horizontal_wrapped(|ui| {
                        if self.update_staged_exe.is_none() {
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Download),
                                &format!("下载 v{} 更新包（SHA-256 校验）", info.version),
                                BtnKind::Primary,
                                !self.update_staging,
                            )
                            .clicked()
                            {
                                download_update = true;
                            }
                        } else {
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Refresh),
                                "立即重启并应用更新",
                                BtnKind::Success,
                                true,
                            )
                            .clicked()
                            {
                                restart_update = true;
                            }
                        }
                    });
                }
                if self.update_staging {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("正在下载更新包…");
                    });
                }
            },
        );

        if check_update {
            self.update_info = None;
            self.update_staged_exe = None;
            self.update_check_msg = None;
            let address = self.settings_draft.update.update_manifest_url.trim();
            let mut next = self.cfg.clone();
            next.update.update_manifest_url = if address.is_empty() {
                next.update_default_manifest.clone()
            } else {
                address.to_owned()
            };
            if let Err(e) = save_config(&next) {
                self.update_check_msg = Some(format!("无法保存更新地址：{e}"));
            } else {
                self.cfg = next;
                self.settings_draft.update = self.cfg.update.clone();
                self.update_checking = self
                    .cmd_tx
                    .send(WorkerCmd::CheckUpdate {
                        manifest_url: self.cfg.update.update_manifest_url.clone(),
                        proxy: self.cfg.proxy.clone(),
                    })
                    .is_ok();
                if !self.update_checking {
                    self.update_check_msg = Some("更新服务未启动，请重启客户端后重试".into());
                }
            }
        }
        if download_update {
            if let Some(info) = self.update_info.clone() {
                self.update_staging = self
                    .cmd_tx
                    .send(WorkerCmd::DownloadAndStageUpdate {
                        info,
                        proxy: self.cfg.proxy.clone(),
                    })
                    .is_ok();
                if !self.update_staging {
                    self.toast("更新服务未启动，请重启客户端后重试");
                }
            }
        }
        if restart_update {
            if let Some(exe) = &self.update_staged_exe {
                match crate::updater::apply_update_and_restart(exe) {
                    Ok(()) => {
                        self.quit_requested = true;
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(e) => self.toast(format!("应用更新失败：{e}")),
                }
            }
        }
    }

    /// 主题预览缩略卡：模拟窗口色块 + 名称 + 选中勾标
    fn settings_theme_card(
        &mut self,
        ui: &mut Ui,
        id: &'static str,
        name: &str,
        accent_c: Color32,
        selected: bool,
    ) -> egui::Response {
        let p = ui_kit::pal();
        let w = 118.0_f32;
        let h = 88.0_f32;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

        // 各主题的真实预览色板（auto 直接用当前激活色板，避免每帧 spawn reg.exe）
        let (win_bg, chrome_bg, card_bg, acc) = match id {
            "ocean" => {
                let tp = crate::theme::OCEAN;
                (tp.bg_window, tp.bg_chrome, tp.card, tp.accent)
            }
            "light" => {
                let tp = crate::theme::LIGHT;
                (tp.bg_window, tp.bg_chrome, tp.card, tp.accent)
            }
            "auto" => {
                let cur = ui_kit::pal();
                (cur.bg_window, cur.bg_chrome, cur.card, accent_c)
            }
            _ => {
                let tp = crate::theme::OBSIDIAN;
                (tp.bg_window, tp.bg_chrome, tp.card, tp.accent)
            }
        };

        let outer_stroke = if selected {
            Stroke::new(2.0_f32, p.accent)
        } else if resp.hovered() {
            Stroke::new(1.2_f32, p.border_light)
        } else {
            Stroke::new(1.0_f32, p.border)
        };
        let outer_fill = if selected { p.accent_soft } else { p.card };
        ui.painter()
            .rect_filled(rect, Rounding::same(10), outer_fill);
        ui.painter().rect_stroke(
            rect,
            Rounding::same(10),
            outer_stroke,
            egui::StrokeKind::Inside,
        );

        // 模拟窗口区域（顶部内边距 9，左右 9，高 54）
        let win = egui::Rect::from_min_max(
            egui::Pos2::new(rect.left() + 9.0, rect.top() + 8.0),
            egui::Pos2::new(rect.right() - 9.0, rect.top() + 62.0),
        );
        ui.painter().rect_filled(win, Rounding::same(6), win_bg);
        // 顶部色条（模拟标题栏 / 窗口顶部条）
        let topbar_h = 10.0_f32;
        let top_rect =
            egui::Rect::from_min_max(win.min, egui::Pos2::new(win.right(), win.top() + topbar_h));
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(top_rect.left(), top_rect.top()),
                Pos2::new(top_rect.right(), top_rect.bottom()),
            ),
            Rounding::ZERO,
            chrome_bg,
        );
        // 左侧边栏色块
        let side_w = 24.0_f32;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::Pos2::new(win.left(), win.top() + topbar_h),
                egui::Pos2::new(win.left() + side_w, win.bottom()),
            ),
            Rounding::ZERO,
            chrome_bg,
        );
        // 侧栏选中项小条（accent）
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::Pos2::new(win.left() + 3.0, win.top() + topbar_h + 5.0),
                Vec2::new(side_w - 6.0, 5.0),
            ),
            Rounding::same(2),
            acc,
        );
        // 右侧主区卡片色块
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::Pos2::new(win.left() + side_w + 5.0, win.top() + topbar_h + 4.0),
                Vec2::new(38.0, 16.0),
            ),
            Rounding::same(3),
            card_bg,
        );
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::Pos2::new(win.left() + side_w + 5.0, win.top() + topbar_h + 23.0),
                Vec2::new(38.0, 10.0),
            ),
            Rounding::same(3),
            card_bg,
        );
        // 底部一条 accent 色模拟选中
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::Pos2::new(win.left() + side_w + 5.0, win.bottom() - 6.5),
                Vec2::new(28.0, 3.0),
            ),
            Rounding::same(2),
            acc,
        );
        ui.painter().rect_stroke(
            win,
            Rounding::same(6),
            Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );

        // 主题名称
        ui.painter().text(
            egui::Pos2::new(rect.center().x, rect.bottom() - 12.0),
            Align2::CENTER_CENTER,
            name,
            if selected {
                theme::bold_font(12.0)
            } else {
                egui::FontId::proportional(12.0)
            },
            if selected { p.accent_text } else { p.text },
        );

        // 右上角打勾小圆标
        if selected {
            let cc = egui::Pos2::new(rect.right() - 11.0, rect.top() + 11.0);
            ui.painter().circle_filled(cc, 8.5, p.accent);
            ui_kit::draw_icon(ui.painter(), cc, 11.0, Icon::Check, p.on_accent);
        }

        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp
    }

    // ─────────────────────────────────────────────────────────────
    // 5. 备份与帮助
    // ─────────────────────────────────────────────────────────────

    fn settings_group_faq(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::Info,
            "使用说明与常见问题",
            "登录态、Cloudflare 拦截、命令行与缓存说明",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.label("1. 主页浏览不需要登录；搜索功能在 JavDB 上通常要求登录态 Cookie。\n2. 若出现 Cloudflare 403 / 503：请开启代理，或先在浏览器通过验证后复制含 cf_clearance 的完整 Cookie，并确认出口 IP 与浏览器一致。\n3. 命令行支持直接传入链接打开详情：javdb-desktop.exe \"https://javdb.com/v/xxxxxx\" 或 --open <URL>。\n4. 卡片、详情页 HTML 有短期本地缓存（90 秒 / 10 分钟），点「刷新」可强制重新拉取。");
            },
        );
    }

    fn settings_group_backup(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::Cloud,
            "加密备份与恢复",
            "XChaCha20-Poly1305 + Argon2id 强加密（密码 ≥8 位），可存本地、自有 SSH 或 WebDAV",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("备份内容：订阅列表、智能片库规则、收藏与历史（含个人评分）、本地资料纠错、非凭证设置（绝不导出 Cookie/JWT/下载器密码）。远程支持 SSH（默认存家目录，无需 root）与下方 WebDAV。").size(11.5).color(c_text_dim()));
                ui.horizontal_wrapped(|ui| {
                    ui.label("远程 SSH 目标（可选）:");
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.backup_ssh_target)
                            .desired_width(190.0)
                            .hint_text("user@host 或别名"),
                    );
                    ui.label("远端目录:");
                    ui.add(
                        TextEdit::singleline(&mut self.settings_draft.backup_ssh_remote_dir)
                            .desired_width(150.0)
                            .hint_text("javdb-backups"),
                    );
                    if ui.small_button("保存 SSH 设置").clicked() {
                        if self.settings_draft.backup_ssh_remote_dir.trim().is_empty() {
                            self.settings_draft.backup_ssh_remote_dir =
                                crate::config::default_ssh_remote_dir();
                        }
                        let mut next = self.cfg.clone();
                        next.backup_ssh_target =
                            self.settings_draft.backup_ssh_target.trim().to_string();
                        next.backup_ssh_remote_dir =
                            self.settings_draft.backup_ssh_remote_dir.trim().to_string();
                        match save_config(&next) {
                            Ok(()) => {
                                self.cfg = next;
                                self.toast("SSH 备份目标与远端目录已保存");
                            }
                            Err(e) => self.toast(format!("保存 SSH 设置失败：{e}")),
                        }
                    }
                });
                ui.label(RichText::new("提示：相对目录（默认 javdb-backups）落在登录用户的 home 目录，普通用户无需 root 权限；也可填自定义绝对目录（需对该目录有写权限）。").size(11.0).color(c_text_dim()));
                ui.horizontal_wrapped(|ui| {
                    ui.label("备份密码（≥8 位）:");
                    ui.add(
                        TextEdit::singleline(&mut self.backup_pwd_input)
                            .password(true)
                            .desired_width(200.0)
                            .hint_text("恢复时需相同密码"),
                    );
                    if self.misc_task_busy {
                        ui.spinner();
                        ui.label(
                            RichText::new("后台备份/传输进行中…")
                                .size(11.5)
                                .color(c_text_dim()),
                        );
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Upload),
                        "备份并上传到 SSH 服务器",
                        BtnKind::Primary,
                        !self.settings_draft.backup_ssh_target.trim().is_empty()
                            && !self.misc_task_busy,
                    )
                    .on_hover_text(
                        "后台线程加密并通过 SSH/SCP 上传到你填写的自有服务器（不卡界面）",
                    )
                    .clicked()
                    {
                        self.start_backup_task(crate::ui::BackupTaskKind::SshUpload {
                            target: self.settings_draft.backup_ssh_target.trim().to_string(),
                            remote_dir: self.settings_draft.backup_ssh_remote_dir.clone(),
                        });
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Folder),
                        "仅保存到本地",
                        BtnKind::Secondary,
                        !self.misc_task_busy,
                    )
                    .clicked()
                    {
                        self.start_backup_task(crate::ui::BackupTaskKind::LocalOnly);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let ssh_target = self.settings_draft.backup_ssh_target.trim().to_string();
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        "刷新远程备份列表",
                        BtnKind::Secondary,
                        !ssh_target.is_empty() && !self.misc_task_busy,
                    )
                    .clicked()
                    {
                        self.start_backup_task(crate::ui::BackupTaskKind::SshList {
                            target: ssh_target.clone(),
                            remote_dir: self.settings_draft.backup_ssh_remote_dir.clone(),
                        });
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Upload),
                        "从本地 .jbk 文件恢复…",
                        BtnKind::Secondary,
                        !self.misc_task_busy,
                    )
                    .clicked()
                    {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("JavDB 备份", &["jbk"])
                            .pick_file()
                        {
                            self.start_backup_task(crate::ui::BackupTaskKind::LocalRestore(p));
                        }
                    }
                });
                ui.add_space(6.0);
                let remote_files = self.backup_remote_files.clone();
                for rf in remote_files.iter().take(10) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(rf).size(11.5).monospace());
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Download),
                            "下载并恢复此备份",
                            BtnKind::Ghost,
                            !self.misc_task_busy,
                        )
                        .clicked()
                        {
                            self.start_backup_task(crate::ui::BackupTaskKind::SshDownload {
                                target: self.settings_draft.backup_ssh_target.clone(),
                                remote_dir: self.settings_draft.backup_ssh_remote_dir.clone(),
                                filename: rf.clone(),
                            });
                        }
                    });
                }
                if !self.backup_status_msg.is_empty() {
                    ui.add_space(4.0);
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(&self.backup_status_msg)
                                .size(12.0)
                                .color(acc_text()),
                        );
                    });
                }
            },
        );
    }

    /// App 端增强接口的设备身份状态与手动导入（默认匿名注册，无需用户干预）
    pub(in crate::ui) fn settings_group_device_identity(&mut self, ui: &mut Ui) {
        let summary = crate::device_store::public_summary();
        let status_txt = match &summary {
            Some((short, src, _)) => {
                let label = match src.as_str() {
                    "custom" => "已使用手动导入的设备凭据",
                    "anonymous" => "已自动匿名注册本机专属设备",
                    _ => "已加载本机设备凭据",
                };
                format!("{label}（ID: {short}）")
            }
            None => "将在首次访问增强接口时自动匿名注册本机专属设备".to_string(),
        };
        ui_kit::section_card(
            ui,
            Icon::Shield,
            "App 增强接口设备身份",
            "本机独立设备签名身份，用于 App 演员榜 / 进阶搜索 / App 登录等功能",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(status_txt)
                        .size(12.5)
                        .color(ui_kit::pal().text),
                );
                ui.label(RichText::new("设备密钥仅保存在本机并用 Windows DPAPI 加密，不会与任何其他用户共享。失效时软件会自动重新注册匿名设备。").size(11.5).color(ui_kit::pal().text_dim));
                ui.add_space(8.0);
                ui.label(RichText::new("如需使用你自己手机 App 的设备身份，可点击下方「导入设备三元组…」直接填写并加密保存（无需手动编辑文件）。").size(11.5).color(ui_kit::pal().text_dim));
                ui.add_space(4.0);
                let mut do_rereg = false;
                ui.horizontal(|ui| {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        if self.misc_task_busy {
                            "后台执行中…"
                        } else {
                            "重置并重新注册匿名设备"
                        },
                        BtnKind::Secondary,
                        !self.misc_task_busy,
                    )
                    .clicked()
                    {
                        do_rereg = true;
                    }
                    if self.misc_task_busy {
                        ui.spinner();
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Folder),
                        "打开数据目录",
                        BtnKind::Ghost,
                        true,
                    )
                    .clicked()
                    {
                        let _ = open::that(crate::config::default_data_dir());
                    }
                });
                if do_rereg {
                    self.start_device_reregister();
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("导入设备三元组…").clicked() {
                        self.show_device_import = true;
                    }
                    if summary.as_ref().is_some_and(|(_, src, _)| src == "custom") {
                        if ui.button("清除自定义凭据（恢复自动匿名注册）").clicked()
                        {
                            self.device_import_status =
                                crate::device_store::clear_custom_credentials()
                                    .map(|_| {
                                        "已清除自定义设备凭据，将在下次请求时自动重新注册匿名设备。"
                                            .to_string()
                                    })
                                    .unwrap_or_else(|e| format!("清除失败：{e}"));
                        }
                    }
                });
                if !self.device_import_status.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(&self.device_import_status)
                            .size(11.5)
                            .color(acc_text()),
                    );
                }
            },
        );
        self.draw_device_import_modal(ui.ctx());
    }

    fn draw_device_import_modal(&mut self, ctx: &egui::Context) {
        if !self.show_device_import {
            return;
        }
        let mut open = self.show_device_import;
        let mut save_ok = false;
        egui::Window::new("导入设备三元组")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.label("导入本人手机 App 或自建服务的设备签名身份（device_secret 将使用 Windows DPAPI 加密后保存在本机）：");
                ui.add_space(10.0);
                egui::Grid::new("device_import_grid")
                    .num_columns(2)
                    .spacing(egui::vec2(12.0, 10.0))
                    .show(ui, |ui| {
                        ui.label("device_id:");
                        ui.text_edit_singleline(&mut self.device_import_id);
                        ui.end_row();
                        ui.label("device_secret:");
                        ui.add(egui::TextEdit::singleline(&mut self.device_import_secret).password(true).desired_width(320.0));
                        ui.end_row();
                        ui.label("device_uuid（可选）:");
                        ui.text_edit_singleline(&mut self.device_import_uuid);
                        ui.end_row();
                    });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui_kit::draw_action_button(ui, Some(Icon::Check), "校验并保存设备凭据", BtnKind::Primary, true).clicked() {
                        match crate::device_store::set_custom_credentials(
                            &self.device_import_id,
                            &self.device_import_secret,
                            &self.device_import_uuid,
                        ) {
                            Ok(()) => {
                                self.device_import_secret.clear();
                                self.device_import_status = "自定义设备凭据已加密保存并生效。".to_string();
                                save_ok = true;
                            }
                            Err(e) => {
                                self.device_import_status = format!("导入失败：{e}");
                            }
                        }
                    }
                    if ui.button("取消").clicked() {
                        self.show_device_import = false;
                    }
                });
                if !self.device_import_status.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&self.device_import_status).size(11.5).color(acc_text()));
                }
            });
        if save_ok || !open {
            self.show_device_import = false;
        }
    }

    /// 网络与运行诊断中心：一键自检（站点/代理/App API/Cookie）+ 脱敏诊断包导出 + 自动更新开关
    pub(in crate::ui) fn settings_group_diagnostics(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::Wand,
            "网络与运行诊断中心",
            "遇到打不开、图片加载不出、磁链为空时，先在这里一键自检并导出诊断包",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(ui, Some(Icon::Globe), "一键网络自检（含出口 IP）", BtnKind::Primary, !self.network_testing).clicked() {
                        self.network_testing = true;
                        self.network_test_result = None;
                        let _ = self.cmd_tx.send(WorkerCmd::TestNetwork {
                            base_url: self.settings_draft.base_url.trim_end_matches('/').to_string(),
                            proxy: self.settings_draft.proxy.clone(),
                            tunnel: self.settings_draft.tunnel.clone(),
                            cookie: self.cookie_draft.clone(),
                        });
                    }
                    if ui_kit::draw_action_button(ui, Some(Icon::Check), "验证 Cookie 登录态", BtnKind::Secondary, !self.session_checking).clicked() {
                        self.session_checking = true;
                        let _ = self.cmd_tx.send(WorkerCmd::CheckSession {
                            request_id: self.requests.session.advance(),
                            base_url: self.settings_draft.base_url.clone(),
                            cookie: crate::config::normalize_cookie_input(&self.cookie_draft),
                            proxy: self.settings_draft.proxy.clone(),
                            tunnel: self.settings_draft.tunnel.clone(),
                        });
                    }
                    if ui_kit::draw_action_button(ui, Some(Icon::Download), "导出脱敏诊断包", BtnKind::Secondary, true).on_hover_text("生成包含版本、脱敏配置与最近崩溃日志的 zip（自动隐藏 Cookie/JWT/密码/密钥），发给开发者排查").clicked() {
                        let status = format!(
                            "tunnel_enabled={} proxy_set={} has_cookie={} downloads_active={} favorites={} subscriptions={}",
                            self.cfg.tunnel.enabled,
                            !self.cfg.proxy.trim().is_empty(),
                            !self.cfg.cookie_plain().is_empty(),
                            self.downloads.len(),
                            self.library.favorites.len(),
                            self.subs.subs.len(),
                        );
                        match crate::updater::export_diagnostic_bundle(&status) {
                            Ok(p) => {
                                self.toast(format!("诊断包已导出：{}", p.display()));
                                if let Some(parent) = p.parent() { let _ = open::that(parent); }
                            }
                            Err(e) => self.toast(format!("导出诊断包失败：{e}")),
                        }
                    }
                });
                if self.network_testing {
                    ui.spinner();
                }
                if let Some(res) = &self.network_test_result {
                    ui.add_space(6.0);
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(res).size(12.0).color(ui_kit::pal().text));
                    });
                }
                ui.add_space(6.0);
                ui.label(RichText::new("诊断小提示：\n· 提示 Cloudflare 403 / 地区限制：请在「网络与线路」填入代理地址，或在浏览器通过验证后复制含 cf_clearance 的 Cookie。\n· 图片加载慢：封面下载支持手动代理与隧道；可在「一键网络自检」确认代理连通。\n· 提示「429 风控限流」：程序已进入自动冷却保护，请暂停频繁搜索几分钟。").size(11.5).color(ui_kit::pal().text_dim));
            },
        );

        ui.add_space(12.0);
        ui_kit::section_card(
            ui,
            Icon::Refresh,
            "更新与维护",
            "在「外观与系统」中手动检查客户端更新",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        "前往客户端更新",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        self.settings_section = 4;
                        self.settings_scroll_end = true;
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Folder),
                        "打开日志目录",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        let dir = crate::config::default_data_dir().join("logs");
                        std::fs::create_dir_all(&dir).ok();
                        let _ = open::that(dir);
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        "清理图片磁盘缓存",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        let n = self.images.clean_disk_cache(30);
                        self.toast(format!("已清理 {n} 个过期封面缓存文件"));
                    }
                });
            },
        );
    }

    /// 凭据安全存储状态：Windows 凭据管理器优先，遗留 DPAPI 自动迁移与清理。
    pub(in crate::ui) fn settings_group_cred_security(&mut self, ui: &mut Ui) {
        let supported = crate::config::cred_store_supported();
        let has_ck = crate::config::get_cred("cookie")
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        let has_jwt = crate::config::get_cred("app_jwt")
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        let legacy_left = self.cfg.has_legacy_secrets();

        ui_kit::section_card(
            ui,
            Icon::Shield,
            "系统级凭据安全存储",
            "Cookie、App JWT 与 App 密码优先保存在 Windows 凭据管理器，不再写入配置文件",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui_kit::status_pill(
                        ui,
                        if supported {
                            "Windows 凭据管理器可用"
                        } else {
                            "当前平台不支持 WCM（回退 DPAPI）"
                        },
                        if supported {
                            ui_kit::pal().green
                        } else {
                            ui_kit::pal().text_dim
                        },
                    );
                    if supported {
                        ui_kit::status_pill(
                            ui,
                            if has_ck {
                                "Cookie 已入凭据库"
                            } else {
                                "Cookie 未在凭据库"
                            },
                            if has_ck {
                                ui_kit::pal().green
                            } else {
                                ui_kit::pal().text_faint
                            },
                        );
                        ui_kit::status_pill(
                            ui,
                            if has_jwt {
                                "App JWT 已入凭据库"
                            } else {
                                "App JWT 未在凭据库"
                            },
                            if has_jwt {
                                ui_kit::pal().green
                            } else {
                                ui_kit::pal().text_faint
                            },
                        );
                    }
                });
                ui.add_space(4.0);
                let status_txt = if legacy_left {
                    "检测到配置文件里仍存有旧版 DPAPI 密文字段，可点击下方按钮立即迁移到凭据管理器并清空 config.json。"
                } else {
                    "config.json 中无 Cookie/JWT/App 密码密文残留；日常读写直接从凭据管理器读取（读取失败时自动回退本机 DPAPI 密文，绝不写入明文）。"
                };
                ui.label(RichText::new(status_txt).size(11.5).color(c_text_dim()));
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(ui, Some(Icon::Refresh), "立即迁移并清理 config.json 密文", BtnKind::Primary, supported).clicked() {
                        let mut c = self.cfg.clone();
                        let changed = crate::config::migrate_secrets_to_wcm(&mut c);
                        let res = save_config(&c);
                        match res {
                            Ok(()) => {
                                self.cfg = c.clone();
                                self.settings_draft = c;
                                self.cred_status_msg = if self.cfg.has_legacy_secrets() {
                                    "部分凭据无法解密或与凭据库冲突，已保留原密文。".into()
                                } else if changed { "迁移并核对凭据成功。".into() } else { "无需迁移。".into() };
                            }
                            Err(e) => self.cred_status_msg = format!("保存配置失败：{e}"),
                        }
                    }
                    let confirm_label = if self.confirm_clear_creds { "再点一次确认清除（将退出登录态）" } else { "清除凭据库中的 Cookie 与 App 登录凭据" };
                    if ui_kit::draw_action_button(ui, Some(Icon::Trash), confirm_label, BtnKind::Danger, supported).clicked() {
                        if self.confirm_clear_creds {
                            let result = crate::config::save_with_secrets(&mut self.cfg,
                                &["cookie", "app_jwt", "app_password"], |cfg| {
                                    cfg.set_cookie_plain("")?;
                                    cfg.app_auth.set_jwt("", 0, "")?;
                                    cfg.app_auth.set_password("")?;
                                    cfg.app_auth.username.clear();
                                    Ok(())
                                });
                            if let Err(e) = result {
                                self.confirm_clear_creds = false;
                                self.toast(format!("清除凭据失败：{e}"));
                                return;
                            }
                            self.settings_draft.cookie_enc.clear();
                            self.settings_draft.app_auth = self.cfg.app_auth.clone();
                            self.cookie_draft.clear();
                            self.app_login_pwd_draft.clear();
                            self.reset_web_session();
                            self.reset_app_session();
                            self.confirm_clear_creds = false;
                            self.cred_status_msg = "已清除 Windows 凭据管理器中的全局 Cookie、App JWT 与 App 密码（档案库独立凭据不受影响）。".into();
                            self.toast("已清除凭据管理器中的登录凭据");
                        } else {
                            self.confirm_clear_creds = true;
                        }
                    }
                });
                if !self.cred_status_msg.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(&self.cred_status_msg)
                            .size(11.5)
                            .color(acc_text()),
                    );
                }
            },
        );
    }

    /// 官方动态线路自愈与移动端无水印原图开关。
    pub(in crate::ui) fn settings_group_line_health(&mut self, ui: &mut Ui) {
        let dc = crate::domain_manager::load();
        let updated_txt = if dc.updated_at > 0 {
            fmt_ts(dc.updated_at)
        } else {
            "尚未同步（首次启动或手动点击同步）".to_string()
        };
        let usable_n = dc
            .api_domains
            .iter()
            .filter(|d| !dc.failed_domains.iter().any(|f| f.eq_ignore_ascii_case(d)))
            .count();
        let summary = format!("主用域名：{} ｜ 可用域名：{} 个 ｜ 时间校准：{:+} 秒 ｜ 失败记录：{} 个 ｜ 最近更新：{}", dc.active_domain, usable_n, dc.clock_offset, dc.failed_domains.len(), updated_txt);
        let img_ep = crate::domain_manager::image_endpoint();
        ui_kit::section_card(
            ui,
            Icon::Globe,
            "官方线路自愈与无水印原图",
            "动态解密官方备用域名池、608 自动切线与服务器时间校准；原图本地 XOR 解密",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.checkbox(&mut self.settings_draft.prefer_dynamic_domains, "启用官方动态域名自愈（自动同步官方 startup 备用域名，遇 HTTP 608 / 域名失效自动切换并校时）");
                ui.checkbox(
                    &mut self.settings_draft.watermark_free_images,
                    "优先下载并本地解密移动端无水印封面/剧照（失败自动回退网页 CDN 图）",
                );
                ui.add_space(4.0);
                ui.label(RichText::new(summary).size(11.5).color(acc_text()));
                ui.label(
                    RichText::new(format!("当前原图 CDN 前缀：{img_ep}"))
                        .size(11.0)
                        .color(c_text_dim()),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        if self.domain_refreshing {
                            "正在同步官方线路…"
                        } else {
                            "立即同步官方备用域名列表"
                        },
                        BtnKind::Primary,
                        !self.domain_refreshing,
                    )
                    .clicked()
                    {
                        self.start_domain_refresh();
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Check),
                        "清空域名失败黑名单记录",
                        BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        let mut dc = crate::domain_manager::load();
                        dc.failed_domains.clear();
                        match crate::domain_manager::save(&dc) {
                            Ok(()) => {
                                self.toast("已清空失败域名记录，下次请求会重新尝试全部候选线路")
                            }
                            Err(e) => self.toast(format!("清除失败：{e}")),
                        }
                    }
                });
                ui.label(RichText::new("说明：动态域名用于 App 接口（首页/演员/详情 API 等），网页端 HTML 仍优先走「站点镜像与 Cookie」里设置的站点地址。").size(11.0).color(c_text_dim()));
            },
        );
    }

    /// WebDAV 加密云备份与多端同步面板（异步执行不阻塞 UI）。
    pub(in crate::ui) fn settings_group_webdav(&mut self, ui: &mut Ui) {
        ui_kit::section_card(
            ui,
            Icon::Cloud,
            "WebDAV 多端同步与历史快照",
            "兼容坚果云 / Nextcloud / 群晖 WebDAV，沿用同一套 XChaCha20-Poly1305 口令加密格式",
            |ui| {},
            |ui| {
                ui.set_width(ui.available_width());
                ui.checkbox(
                    &mut self.settings_draft.webdav.enabled,
                    "启用 WebDAV 远程同步（勾选并填写后点下方「保存 WebDAV 设置」或页面底部保存）",
                );
                egui::Grid::new("webdav_cfg_grid")
                    .num_columns(2)
                    .spacing(Vec2::new(10.0, 6.0))
                    .show(ui, |ui| {
                        ui.label("服务器地址：");
                        ui.add(
                            TextEdit::singleline(&mut self.settings_draft.webdav.base_url)
                                .desired_width(360.0)
                                .hint_text("https://dav.jianguoyun.com/dav/"),
                        );
                        ui.end_row();
                        ui.label("用户名/邮箱：");
                        ui.add(
                            TextEdit::singleline(&mut self.settings_draft.webdav.username)
                                .desired_width(300.0)
                                .hint_text("坚果云登录邮箱"),
                        );
                        ui.end_row();
                        ui.label("应用授权密码：");
                        ui.add(
                            TextEdit::singleline(&mut self.webdav_password_draft)
                                .password(true)
                                .desired_width(280.0)
                                .hint_text("坚果云第三方应用密码"),
                        );
                        ui.end_row();
                        ui.label("云端子目录：");
                        ui.add(
                            TextEdit::singleline(&mut self.settings_draft.webdav.remote_dir)
                                .desired_width(200.0)
                                .hint_text("JavDBDesktop"),
                        );
                        ui.end_row();
                        ui.label("自动上传间隔(分)：");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(
                                    &mut self.settings_draft.webdav.auto_sync_minutes,
                                )
                                .speed(5)
                                .range(0..=1440),
                            );
                            ui.label(
                                RichText::new(
                                    "0 = 关闭定时自动上传；开启需先用下方「记住备份密码」",
                                )
                                .size(11.0)
                                .color(c_text_dim()),
                            );
                        });
                        ui.end_row();
                        ui.label("保留快照份数：");
                        ui.add(
                            egui::DragValue::new(&mut self.settings_draft.webdav.keep_snapshots)
                                .speed(1)
                                .range(1..=100),
                        );
                        ui.end_row();
                        ui.label("自签名证书：");
                        ui.checkbox(
                            &mut self.settings_draft.webdav.accept_invalid_certs,
                            "允许自签 HTTPS 证书（仅限自有内网 NAS）",
                        );
                        ui.end_row();
                    });
                ui.label(RichText::new("坚果云开启方法：网页登录坚果云 → 右上角账号 → 账户信息 → 安全选项 → 第三方应用管理 → 添加应用密码。填好上面「备份密码（≥8 位）」后再上传或恢复。").size(11.0).color(c_text_dim()));
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(ui, Some(Icon::Check), "保存 WebDAV 设置与密码", BtnKind::Secondary, true).clicked() {
                        let mut wd = self.settings_draft.webdav.clone();
                        let result = crate::config::save_with_secrets(&mut self.cfg, &["webdav_password"], |cfg| {
                            if self.webdav_password_draft != cfg.webdav.password() {
                                wd.set_password(&self.webdav_password_draft)?;
                            }
                            cfg.webdav = wd;
                            Ok(())
                        });
                        match result {
                            Ok(()) => {
                                self.settings_draft.webdav = self.cfg.webdav.clone();
                                self.webdav_remote_files.clear();
                                self.toast("WebDAV 设置已保存");
                            }
                            Err(e) => self.toast(format!("保存 WebDAV 设置失败：{e}")),
                        }
                    }
                    if ui_kit::draw_action_button(ui, Some(Icon::Shield), "记住备份密码以开启自动同步", BtnKind::Ghost, true).on_hover_text("把当前「备份密码（≥8位）」安全存入 Windows 凭据管理器，定时自动同步会在后台用它加密上传").clicked() {
                        if self.backup_pwd_input.chars().count() < 8 {
                            self.toast("请先在上方的「备份密码（≥8 位）」框输入加密密码");
                        } else if crate::config::put_cred_verified("backup_password", &self.backup_pwd_input) {
                            self.toast("加密备份密码已安全记入 Windows 凭据管理器（可用于定时自动同步）");
                        } else {
                            self.toast("写入 Windows 凭据管理器失败");
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let idle = !self.webdav_busy;
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Globe),
                        "测试连接",
                        BtnKind::Secondary,
                        idle,
                    )
                    .clicked()
                    {
                        self.start_webdav_action(crate::ui::WebDavActionKind::Test);
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Upload),
                        "上传加密快照到 WebDAV",
                        BtnKind::Primary,
                        idle,
                    )
                    .clicked()
                    {
                        self.start_webdav_action(crate::ui::WebDavActionKind::Upload {
                            auto: false,
                        });
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Refresh),
                        "刷新远端快照列表",
                        BtnKind::Secondary,
                        idle,
                    )
                    .clicked()
                    {
                        self.start_webdav_action(crate::ui::WebDavActionKind::List);
                    }
                    if self.webdav_busy {
                        ui.spinner();
                    }
                });
                let files = self.webdav_remote_files.clone();
                for fname in files {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&fname)
                                .size(11.5)
                                .monospace()
                                .color(ui_kit::pal().text),
                        );
                        if ui.small_button("下载恢复").clicked() && !self.webdav_busy {
                            self.start_webdav_action(crate::ui::WebDavActionKind::Download(
                                fname.clone(),
                            ));
                        }
                        if ui.small_button("删除").clicked() && !self.webdav_busy {
                            self.start_webdav_action(crate::ui::WebDavActionKind::Delete(
                                fname.clone(),
                            ));
                        }
                    });
                }
                if !self.webdav_status_msg.is_empty() {
                    ui.add_space(4.0);
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(&self.webdav_status_msg)
                                .size(11.5)
                                .color(acc_text()),
                        );
                    });
                }
            },
        );
    }
}
