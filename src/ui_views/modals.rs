//! 从 ui.rs 拆出的 `modals` 视图实现（同一 impl 块拆分，可访问 JavDbApp 私有字段）。
#![allow(clippy::all, dead_code, unused_variables, unused_mut)]

use super::super::*;

fn modal_row_frame(highlighted: bool) -> Frame {
    let p = ui_kit::pal();
    Frame::new()
        .fill(if highlighted { p.accent_soft } else { p.card })
        .stroke(Stroke::new(
            1.0_f32,
            if highlighted {
                ui_kit::rgba_alpha(p.accent, 110)
            } else {
                p.border
            },
        ))
        .corner_radius(Rounding::same(10))
        .inner_margin(Margin::symmetric(12, 10))
}

impl crate::ui::JavDbApp {
    pub(in crate::ui) fn draw_v05_modals(&mut self, ctx: &Context) {
        // 恢复确认弹窗
        if let Some((bundle, label)) = self.show_restore_confirm.as_ref() {
            let mut do_restore = false;
            let mut close = false;
            Window::new("确认恢复备份？")
                .collapsible(false)
                .default_width(480.0)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    let p = ui_kit::pal();
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui_kit::kv_aligned(ui, "备份文件", &label);
                        ui_kit::kv_aligned(ui, "备份时间", &format!("{} · 客户端版本 v{}", fmt_ts(bundle.created_at), bundle.app_version));
                    });
                    ui.add_space(10.0);
                    Frame::new()
                        .fill(ui_kit::rgba_alpha(p.accent, 22))
                        .stroke(Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.accent, 70)))
                        .corner_radius(Rounding::same(10))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.label(RichText::new("恢复将覆盖本机的订阅列表、智能片库规则、收藏与历史；当前 Cookie/JWT 登录态会保留不变。").size(12.5).color(p.accent_text));
                            ui.label(RichText::new("（覆盖前会逐一生成 .pre_restore.bak，保留本机凭据与连接设置）").size(11.5).color(p.text_dim));
                        });
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if ui_kit::draw_action_button(ui, Some(Icon::Upload), "确认恢复", ui_kit::BtnKind::Primary, true).clicked() { do_restore = true; }
                        if ui_kit::draw_action_button(ui, Some(Icon::X), "取消", ui_kit::BtnKind::Secondary, true).clicked() { close = true; }
                    });
                });
            if do_restore {
                match crate::cloud_backup::apply_local_bundle(&bundle, &mut self.cfg) {
                    Ok(msg) => {
                        self.subs = SubscriptionData::load();
                        self.smart_store = crate::smart_lists::SmartListStore::load();
                        self.library = LibraryData::load();
                        self.meta_overrides = crate::meta_override::MetaOverrideStore::load();
                        self.refresh_detail_from_official_pub();
                        self.columns = self.cfg.columns;
                        self.images
                            .set_watermark_free(self.cfg.watermark_free_images);
                        crate::theme::apply_appearance(
                            &self.ctx,
                            &self.cfg.appearance.theme,
                            self.cfg.appearance.font_scale,
                        );
                        self.reset_settings_drafts();
                        self.toast(msg);
                    }
                    Err(e) => self.toast(format!("恢复失败：{e}")),
                }
                self.show_restore_confirm = None;
            } else if close {
                self.show_restore_confirm = None;
            }
        }
        // 1) 以图搜片弹窗
        if self.show_image_search {
            let logged_in = self.can_search_image();
            let mut open = self.show_image_search;
            let mut want_close = false;
            Window::new("以图搜片")
                .open(&mut open)
                .collapsible(false)
                .default_width(760.0)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    let p = ui_kit::pal();
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.label(RichText::new("点击「搜索」后才会上传图片。支持 JPG、PNG、WebP、GIF 和 BMP，最大 24 MiB。").size(12.0).color(p.text_dim));
                        if !logged_in {
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui_kit::icon_widget(ui, Icon::Info, 15.0, p.accent_text);
                                ui.label(RichText::new("请先到「设置中心 → 账号与凭证」登录 App JWT。").size(12.0).color(p.accent_text));
                                if ui_kit::draw_action_button(ui, Some(Icon::Settings), "去登录设置", ui_kit::BtnKind::Ghost, true).clicked() {
                                    want_close = true;
                                    self.open_settings_at(SettingsTarget::AppLogin);
                                }
                            });
                        }
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            let path = ui.add_enabled(
                                !self.image_search_busy,
                                TextEdit::singleline(&mut self.image_search_path)
                                    .desired_width((ui.available_width() - 212.0).max(180.0))
                                    .hint_text("粘贴路径或选择本地图片"),
                            );
                            let enter = path.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let mut changed = path.changed();
                            if ui_kit::draw_action_button(ui, Some(Icon::Folder), "选择图片…", ui_kit::BtnKind::Secondary, !self.image_search_busy).clicked() {
                                if let Some(file) = rfd::FileDialog::new().add_filter("图片", &["jpg", "jpeg", "png", "webp", "gif", "bmp"]).pick_file() {
                                    self.image_search_path = file.to_string_lossy().into_owned();
                                    changed = true;
                                }
                            }
                            if changed {
                                self.image_search_results.clear();
                                self.image_search_error = None;
                            }
                            let file = self.image_search_path.trim().trim_matches('"');
                            let enabled = logged_in && !file.is_empty() && !self.image_search_busy;
                            let submit = ui_kit::draw_action_button(ui, Some(Icon::Search), "搜索", ui_kit::BtnKind::Primary, enabled);
                            if enabled && (submit.clicked() || enter) {
                                self.run_image_search_file(std::path::PathBuf::from(file));
                            }
                        });
                    });
                    if self.image_search_busy {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("正在压缩图片并上传到 App 搜索…").size(12.0).color(p.text_dim));
                        });
                    }
                    if let Some(e) = &self.image_search_error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(e.clone()).size(12.0).color(p.red));
                    }
                    if !self.image_search_results.is_empty() {
                        ui.add_space(10.0);
                        let mut click_url: Option<String> = None;
                        let items = self.image_search_results.clone();
                        egui::ScrollArea::vertical().max_height((ctx.screen_rect().height() - 380.0).clamp(120.0, 380.0)).show(ui, |ui| {
                            for m in &items {
                                modal_row_frame(false).show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.set_max_width((ui.available_width() - 132.0).max(80.0));
                                            ui.add(egui::Label::new(RichText::new(format!("[{}] {}", m.code, m.display_title())).font(crate::theme::bold_font(13.0)).color(p.text)).truncate());
                                            ui.label(RichText::new(format!("{} · 评分 {}", m.release_date, m.score_text)).size(11.0).color(p.text_dim));
                                        });
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui_kit::draw_action_button(ui, Some(Icon::ChevronRight), "打开详情", ui_kit::BtnKind::Secondary, true).clicked() {
                                                click_url = Some(m.path.clone());
                                            }
                                        });
                                    });
                                });
                                ui.add_space(5.0);
                            }
                        });
                        if let Some(u) = click_url {
                            want_close = true;
                            self.open_detail_url(u, None);
                        }
                    } else if logged_in && !self.image_search_busy && self.image_search_error.is_none() {
                        ui.add_space(12.0);
                        ui_kit::soft_card_frame().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui_kit::icon_widget(ui, Icon::Image, 18.0, p.accent_text);
                                ui.label(RichText::new("选择本地图片文件或粘贴文件路径后点击「搜索」，相似影片结果将显示在这里").size(12.0).color(p.text_dim));
                            });
                        });
                    }
                    ui.add_space(10.0);
                    ui_kit::right_action_row(ui, |ui| {
                        if ui_kit::draw_action_button(ui, None, "关闭", ui_kit::BtnKind::Secondary, true).clicked() { want_close = true; }
                    });
                });
            self.show_image_search = open && !want_close;
        }

        // 2) 多账号档案切换弹窗
        if !self.show_profile_modal {
            self.profile_delete_confirm = None;
        } else {
            let current_cookie = self.cfg.cookie_plain();
            let current_jwt = self.cfg.app_auth.jwt();
            let has_login = !current_cookie.is_empty() || !current_jwt.is_empty();
            let mut open = self.show_profile_modal;
            let mut switched = false;
            Window::new("多账号凭证档案")
                .open(&mut open)
                .collapsible(false)
                .default_width(580.0)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    let p = ui_kit::pal();
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.label(RichText::new("把网页 Cookie 和 App JWT 保存在本机，方便切换账号。保存同名档案会更新其登录凭证。").size(12.0).color(p.text_dim));
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            if !has_login {
                                ui.label(RichText::new("请先登录，或切换到下方已保存的档案。").size(12.5).color(p.text_dim));
                                if ui_kit::draw_action_button(ui, Some(Icon::Settings), "去登录设置", ui_kit::BtnKind::Secondary, true).clicked() {
                                    self.open_settings_at(SettingsTarget::Cookie);
                                    switched = true;
                                }
                                return;
                            }
                            ui.label(RichText::new("档案名称:").size(12.5).color(p.text));
                            ui.add(TextEdit::singleline(&mut self.profile_label_input).desired_width(200.0).hint_text("例如：常用账号"));
                            let name = self.profile_label_input.trim();
                            let update = self.profiles.profiles.iter().any(|pr| pr.label == name);
                            let label = if update { "更新同名档案" } else { "保存当前凭证为档案" };
                            if ui_kit::draw_action_button(ui, Some(Icon::Plus), label, ui_kit::BtnKind::Primary, !name.is_empty()).clicked() {
                                let label = self.profile_label_input.clone();
                                if let Err(e) = self.profiles.save_current(&label, &current_cookie, &current_jwt, "") {
                                    self.toast(e);
                                } else {
                                    self.profile_label_input.clear();
                                    self.toast(format!("已保存档案「{label}」"));
                                }
                            }
                        });
                    });
                    ui.add_space(10.0);
                    let profs = self.profiles.profiles.clone();
                    if profs.is_empty() {
                        let tip = if has_login { "在上方输入档案名称并保存当前登录凭证" } else { "登录网页或 App 账号后，即可保存第一份档案" };
                        ui_kit::empty_state(ui, Icon::User, "暂无已保存档案", tip, None);
                    }
                    let mut apply_id = None;
                    let mut del_id = None;
                    ScrollArea::vertical().max_height((ctx.screen_rect().height() - 300.0).max(120.0)).show(ui, |ui| {
                        for item in &profs {
                            let cookie = item.cookie();
                            let jwt = item.jwt();
                            let active = has_login && self.profiles.active_id == item.id
                                && current_cookie == cookie && current_jwt == jwt;
                            let confirm = self.profile_delete_confirm.as_ref() == Some(&item.id);
                            modal_row_frame(active).show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.set_max_width((ui.available_width() - 242.0).max(80.0));
                                        ui.add(egui::Label::new(RichText::new(&item.label).font(crate::theme::bold_font(13.5)).color(if active { p.accent_text } else { p.text })).truncate());
                                        if confirm {
                                            ui.label(RichText::new("确认从本机删除此档案？").size(11.5).color(p.red));
                                        } else {
                                            let status = format!("{}网页 {} · App {}",
                                                if active { "当前使用 · " } else { "" },
                                                if cookie.is_empty() { "无" } else { "已保存" },
                                                if jwt.is_empty() { "无" } else { "已保存" });
                                            ui.label(RichText::new(status).size(11.5).color(p.text_dim));
                                        }
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if confirm {
                                            if ui_kit::draw_action_button(ui, None, "确认删除", ui_kit::BtnKind::Danger, true).clicked() {
                                                del_id = Some(item.id.clone());
                                            }
                                            if ui_kit::draw_action_button(ui, None, "取消", ui_kit::BtnKind::Secondary, true).clicked() {
                                                self.profile_delete_confirm = None;
                                            }
                                        } else {
                                            if ui_kit::draw_action_button(ui, Some(Icon::Trash), "删除", ui_kit::BtnKind::Danger, true).clicked() {
                                                self.profile_delete_confirm = Some(item.id.clone());
                                            }
                                            let label = if active { "当前账号" } else { "切换到此账号" };
                                            if ui_kit::draw_action_button(ui, Some(Icon::Check), label, ui_kit::BtnKind::Secondary, !active).clicked() {
                                                apply_id = Some(item.id.clone());
                                            }
                                        }
                                    });
                                });
                            });
                            ui.add_space(6.0);
                        }
                    });
                    if let Some(id) = apply_id {
                        let mut cfg_clone = self.cfg.clone();
                        match self.profiles.apply(&id, &mut cfg_clone) {
                            Ok(label) => {
                                let reopen = (self.view == View::Detail && !self.pending_detail_url.is_empty())
                                    .then(|| self.pending_detail_url.clone());
                                self.cfg = cfg_clone;
                                self.reset_settings_drafts();
                                self.reset_web_session();
                                self.reset_app_session();
                                self.app_jwt_status = self.cfg.app_auth.has_jwt().then(||
                                    Ok(format!("已切换至档案「{label}」的 App JWT")));
                                switched = true;
                                self.toast(format!("已切换到账号档案「{label}」"));
                                if let Some(url) = reopen {
                                    self.load_detail(url, None);
                                }
                            }
                            Err(e) => self.toast(e),
                        }
                    }
                    if let Some(id) = del_id {
                        self.profile_delete_confirm = None;
                        match self.profiles.remove(&id) {
                            Ok(_) => self.toast("账号档案已删除"),
                            Err(e) => self.toast(format!("删除档案失败：{e}")),
                        }
                    }
                });
            self.show_profile_modal = open && !switched;
        }

        // 3) 115 离线推送弹窗
        if self.show_offline_push_modal {
            let mut open = self.show_offline_push_modal;
            Window::new("推送到 115 离线下载")
                .open(&mut open)
                .collapsible(false)
                .default_width(620.0)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    let p = ui_kit::pal();
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.label(RichText::new("粘贴或编辑要推送的 magnet / ed2k 链接（每行一个），将调用 115 官方离线任务接口提交到云端空间。").size(12.0).color(p.text_dim));
                        ui.add_space(6.0);
                        ui.add(TextEdit::multiline(&mut self.offline_push_urls).desired_rows(5).desired_width(f32::INFINITY));
                        let saved_ck = self.cfg.offline_115_cookie();
                        if saved_ck.is_empty() {
                            ui.add_space(6.0);
                            ui.label(RichText::new("尚未在设置中保存 115 Cookie（设置 → 外部播放器与 115 → 粘贴 Cookie 后保存）。").size(11.5).color(p.accent_text));
                        }
                        ui.add_space(8.0);
                        let ck = if !self.offline_115_cookie_input.trim().is_empty() {
                            self.offline_115_cookie_input.clone()
                        } else { saved_ck };
                        if ui_kit::draw_action_button(ui, Some(Icon::Upload), "开始推送", ui_kit::BtnKind::Primary, !self.offline_push_busy && !ck.trim().is_empty()).clicked() {
                            let urls: Vec<String> = self.offline_push_urls.lines().map(|s| s.trim().to_string()).filter(|s| s.starts_with("magnet:") || s.starts_with("ed2k:")).collect();
                            if urls.is_empty() {
                                self.toast("没有可推送的有效 magnet / ed2k 链接");
                            } else {
                                self.offline_push_busy = true;
                                self.offline_push_urls.clear();
                                let _ = self.cmd_tx.send(WorkerCmd::PushTo115 { urls, cookie: ck });
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new("或在下方临时粘贴 115 Cookie:").size(12.0).color(p.text_dim));
                    ui.add(TextEdit::singleline(&mut self.offline_115_cookie_input).desired_width(f32::INFINITY).password(true).hint_text("临时 Cookie（不保存时不会落盘）"));
                    if self.offline_push_busy {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("正在推送到 115…").size(12.0).color(p.text_dim));
                        });
                    }
                    if !self.offline_push_urls.is_empty() && self.offline_push_urls.contains('\n') || self.offline_push_urls.starts_with("115") || self.offline_push_urls.contains("Cookie") {
                        ui.label(&self.offline_push_urls);
                    }
                    ui.add_space(10.0);
                    ui_kit::right_action_row(ui, |ui| {
                        if ui_kit::draw_action_button(ui, None, "关闭", ui_kit::BtnKind::Secondary, true).clicked() { self.show_offline_push_modal = false; }
                    });
                });
            self.show_offline_push_modal = open && self.show_offline_push_modal;
        }

        // 4) 短评卡片弹窗
        if self.show_card_modal.is_some() {
            let mut open = true;
            let mut theme_changed = false;
            let mut close = false;
            Window::new("短评分享卡片")
                .open(&mut open)
                .collapsible(false)
                .default_width(560.0)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("风格:")
                                .size(12.0)
                                .color(ui_kit::pal().text_dim),
                        );
                        for t in crate::cards::THEMES {
                            let sel = self.card_theme_id == t.id;
                            if ui_kit::chip(ui, t.label, sel).clicked() && !sel {
                                self.card_theme_id = t.id.to_string();
                                theme_changed = true;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    if let Some(tex) = &self.card_tex {
                        let size = tex.size_vec2();
                        let h = 500.0;
                        let w = size.x * (h / size.y);
                        ui.vertical_centered(|ui| {
                            Frame::new()
                                .fill(ui_kit::pal().bg_chrome)
                                .stroke(Stroke::new(1.0_f32, ui_kit::pal().border))
                                .corner_radius(Rounding::same(12))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Image::new(tex)
                                            .corner_radius(Rounding::same(8))
                                            .fit_to_exact_size(Vec2::new(w, h)),
                                    );
                                });
                        });
                    }
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Download),
                            "保存 PNG…",
                            ui_kit::BtnKind::Primary,
                            !self.card_preview_path.is_empty(),
                        )
                        .clicked()
                            && !self.card_preview_path.is_empty()
                        {
                            if let Some(dest) = rfd::FileDialog::new()
                                .set_file_name("javdb_card.png")
                                .save_file()
                            {
                                if std::fs::copy(&self.card_preview_path, &dest).is_ok() {
                                    self.toast(format!("已保存卡片到 {}", dest.display()));
                                }
                            }
                        }
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Folder),
                            "打开所在目录",
                            ui_kit::BtnKind::Secondary,
                            !self.card_preview_path.is_empty(),
                        )
                        .clicked()
                            && !self.card_preview_path.is_empty()
                        {
                            if let Some(parent) =
                                std::path::Path::new(&self.card_preview_path).parent()
                            {
                                let _ = open::that(parent);
                            }
                        }
                        if ui_kit::draw_action_button(
                            ui,
                            None,
                            "关闭",
                            ui_kit::BtnKind::Ghost,
                            true,
                        )
                        .clicked()
                        {
                            close = true;
                        }
                    });
                });
            if theme_changed {
                self.render_current_card_texture();
            }
            if close || !open {
                self.show_card_modal = None;
            }
        }

        // 5) 年度报告弹窗
        if self.show_annual_modal {
            let mut open = self.show_annual_modal;
            Window::new(format!("{} 年度数据报告", current_year_local()))
                .open(&mut open)
                .collapsible(false)
                .default_width(520.0)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui_kit::icon_widget(ui, Icon::Trophy, 16.0, ui_kit::pal().accent_text);
                            ui.label(
                                RichText::new("年度观影数据回顾")
                                    .size(12.5)
                                    .color(ui_kit::pal().text_dim),
                            );
                        });
                    });
                    ui.add_space(10.0);
                    if let Some(tex) = &self.annual_tex {
                        let sz = tex.size_vec2();
                        let h = 540.0;
                        let w = sz.x * (h / sz.y);
                        ui.add(
                            egui::Image::new(tex)
                                .corner_radius(Rounding::same(10))
                                .fit_to_exact_size(Vec2::new(w, h)),
                        );
                    }
                    ui.add_space(10.0);
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Download),
                        "保存年度报告 PNG",
                        ui_kit::BtnKind::Primary,
                        !self.annual_path.is_empty(),
                    )
                    .clicked()
                        && !self.annual_path.is_empty()
                    {
                        let fname = format!("javdb_{}_report.png", current_year_local());
                        if let Some(dest) = rfd::FileDialog::new().set_file_name(&fname).save_file()
                        {
                            if std::fs::copy(&self.annual_path, &dest).is_ok() {
                                self.toast(format!("年度报告已保存到 {}", dest.display()));
                            }
                        }
                    }
                });
            self.show_annual_modal = open;
        }
    }

    pub(in crate::ui) fn draw_lightbox(&mut self, ctx: &Context, actions: &mut Vec<UiAction>) {
        let url_opt = if let Some(idx) = self.preview_modal {
            self.detail
                .as_ref()
                .and_then(|d| d.samples.get(idx).cloned())
        } else {
            self.lightbox_url.clone()
        };

        if let Some(url) = url_opt {
            let thumb = self
                .detail
                .as_ref()
                .and_then(|d| self.preview_modal.and_then(|i| d.sample_thumbs.get(i)))
                .cloned()
                .unwrap_or_default();
            let image = self.images.request_with_fallback(
                ctx,
                &self.cmd_tx,
                &url,
                &thumb,
                &self.cfg.proxy,
                &self.cfg.base_url,
            );
            let failed = matches!(self.images.entries.get(&url), Some(ImgState::Failed(_)));
            let mut open = true;
            let sample_pos = match (&self.detail, self.preview_modal) {
                (Some(d), Some(idx)) if !d.samples.is_empty() => {
                    format!("第 {} / {} 张", idx + 1, d.samples.len())
                }
                _ => "大图预览".to_string(),
            };
            Window::new("图片预览")
                .open(&mut open)
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_size(Vec2::new(960.0, 680.0))
                .max_size(
                    (ctx.screen_rect().size() - Vec2::new(64.0, 136.0))
                        .max(Vec2::new(320.0, 260.0)),
                )
                .show(ctx, |ui| {
                    let p = ui_kit::pal();
                    Frame::new()
                        .fill(p.bg_chrome)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(Rounding::same(10))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if let Some(idx) = self.preview_modal {
                                    let count = self.detail.as_ref().map_or(0, |d| d.samples.len());
                                    if ui_kit::draw_action_button(
                                        ui,
                                        Some(Icon::ChevronLeft),
                                        "上一张",
                                        ui_kit::BtnKind::Secondary,
                                        idx > 0,
                                    )
                                    .on_hover_text("上一张（←）")
                                    .clicked()
                                        && idx > 0
                                    {
                                        actions.push(UiAction::OpenPreview(idx - 1));
                                    }
                                    ui.label(
                                        RichText::new(&sample_pos)
                                            .font(crate::theme::bold_font(12.0))
                                            .color(p.text),
                                    );
                                    if ui_kit::draw_action_button(
                                        ui,
                                        Some(Icon::ChevronRight),
                                        "下一张",
                                        ui_kit::BtnKind::Secondary,
                                        idx + 1 < count,
                                    )
                                    .on_hover_text("下一张（→）")
                                    .clicked()
                                    {
                                        actions.push(UiAction::OpenPreview(idx + 1));
                                    }
                                }
                                let size_label = if self.preview_actual_size {
                                    "适应窗口"
                                } else {
                                    "实际像素"
                                };
                                if ui_kit::draw_action_button(
                                    ui,
                                    None,
                                    size_label,
                                    ui_kit::BtnKind::Secondary,
                                    image.is_some(),
                                )
                                .on_hover_text("按显示像素 1:1 查看，可拖动图片")
                                .clicked()
                                {
                                    self.preview_actual_size = !self.preview_actual_size;
                                }
                                ui.separator();
                                if ui_kit::draw_action_button(
                                    ui,
                                    Some(Icon::External),
                                    "浏览器打开原图",
                                    ui_kit::BtnKind::Ghost,
                                    true,
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::OpenExternal(url.clone()));
                                }
                                if ui_kit::draw_action_button(
                                    ui,
                                    Some(Icon::Image),
                                    "以此图搜片",
                                    ui_kit::BtnKind::Secondary,
                                    true,
                                )
                                .on_hover_text(
                                    "下载这张图片到临时目录并用它发起以图搜片（需 App JWT）",
                                )
                                .clicked()
                                {
                                    self.search_by_url_image(&url);
                                }
                            });
                        });
                    ui.horizontal_wrapped(|ui| {
                        if failed {
                            let status = if image.is_some() {
                                "原图加载失败，当前显示缩略图"
                            } else {
                                "原图加载失败"
                            };
                            let reason = ui.label(RichText::new(status).size(12.0).color(p.red));
                            if let Some(ImgState::Failed(message)) = self.images.entries.get(&url) {
                                reason.on_hover_text(message);
                            }
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Refresh),
                                "重试原图",
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                self.images.retry_failed(&url);
                                self.images.retry_failed(&thumb);
                                ctx.request_repaint();
                            }
                        } else if matches!(self.images.entries.get(&url), Some(ImgState::Loading)) {
                            ui.spinner();
                            ui.label(RichText::new("正在加载原图…").size(12.0).color(p.text_dim));
                        }
                        if let Some((_, w, h)) = &image {
                            ui.label(
                                RichText::new(format!("{w} × {h}"))
                                    .size(12.0)
                                    .color(p.text_dim),
                            )
                            .on_hover_text(&url);
                        }
                        ui.label(
                            RichText::new(if self.preview_modal.is_some() {
                                "← → 切换图片    Esc 关闭"
                            } else {
                                "Esc 关闭"
                            })
                            .size(11.5)
                            .color(p.text_dim),
                        );
                    });
                    let available = ui.available_size().max(Vec2::splat(1.0));
                    if let Some((tex, _, _)) = &image {
                        if self.preview_actual_size {
                            let size = tex.size_vec2() / ctx.pixels_per_point();
                            ScrollArea::both()
                                .id_salt(("preview_pixels", &url))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let (slot, _) =
                                        ui.allocate_exact_size(size.max(available), Sense::hover());
                                    ui_kit::paint_image_fit(ui, slot, tex, 0);
                                });
                        } else {
                            let (slot, _) = ui.allocate_exact_size(available, Sense::hover());
                            ui_kit::paint_image_fit(ui, slot, tex, 8);
                        }
                    } else {
                        let (slot, _) = ui.allocate_exact_size(available, Sense::hover());
                        ui_kit::draw_icon(
                            ui.painter(),
                            slot.center(),
                            32.0,
                            Icon::Image,
                            p.text_faint,
                        );
                    }
                });
            if !open {
                self.close_preview();
            }
        } else if self.preview_modal.is_some() {
            self.close_preview();
        }
    }

    pub(in crate::ui) fn draw_submit_magnet_modal(&mut self, ctx: &Context) {
        self.draw_submit_magnet_modal_inner(ctx);
    }

    pub(in crate::ui) fn draw_submit_magnet_modal_inner(&mut self, ctx: &Context) {
        if !self.show_submit_magnet {
            return;
        }
        let mut open = self.show_submit_magnet;
        let mut changed = false;
        let mut submit_clicked = false;
        let mut close_clicked = false;
        Window::new("提交磁链到 JavDB")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(580.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let p = ui_kit::pal();
                let code = self
                    .detail
                    .as_ref()
                    .map(|d| d.code.clone())
                    .unwrap_or_default();
                ui_kit::soft_card_frame().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui_kit::icon_widget(ui, Icon::Magnet, 16.0, p.accent_text);
                        ui.label(
                            RichText::new(format!("为 {code} 提交磁力或 ED2K 链接"))
                                .size(12.5)
                                .font(crate::theme::bold_font(12.5))
                                .color(p.text),
                        );
                    });
                    ui.label(
                        RichText::new("磁链来自网友共享，提交后需等待审核公开")
                            .size(11.5)
                            .color(p.text_dim),
                    );
                });
                ui.add_space(10.0);

                ui_kit::card_frame().show(ui, |ui| {
                    ui.label(
                        RichText::new("磁力链接或 ED2K 链接")
                            .size(12.5)
                            .font(crate::theme::bold_font(12.5))
                            .color(p.text),
                    );
                    ui.add_space(6.0);
                    let resp = ui.add(
                        TextEdit::multiline(&mut self.submit_link)
                            .desired_width(f32::INFINITY)
                            .desired_rows(3)
                            .hint_text("粘贴 magnet:?xt=urn:btih:... 或 ed2k://|file|..."),
                    );
                    if resp.changed() {
                        changed = true;
                    }
                    if let Some(err) = &self.submit_error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(12.0).color(p.red));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("名称:").size(12.5).color(p.text_dim));
                        ui.add(
                            TextEdit::singleline(&mut self.submit_name)
                                .desired_width(440.0)
                                .hint_text("文件名称（留空则用番号）"),
                        );
                    });
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("大小（选填）:").size(12.0).color(p.text_dim));
                        ui.add(TextEdit::singleline(&mut self.submit_size).desired_width(100.0));
                        ComboBox::from_id_salt("submit_unit")
                            .width(64.0)
                            .selected_text(self.submit_unit.clone())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.submit_unit, "MB".to_string(), "MB");
                                ui.selectable_value(&mut self.submit_unit, "GB".to_string(), "GB");
                            });
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("文件数（选填）:")
                                .size(12.0)
                                .color(p.text_dim),
                        );
                        ui.add(TextEdit::singleline(&mut self.submit_files).desired_width(70.0));
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.submit_cn, "含字幕");
                        ui.checkbox(&mut self.submit_hd, "高清");
                    });
                });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let valid = quality::parse_submission_link(&self.submit_link).is_ok();
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Upload),
                        "提交",
                        ui_kit::BtnKind::Primary,
                        valid && !self.submit_busy,
                    )
                    .clicked()
                    {
                        submit_clicked = true;
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::X),
                        "取消",
                        ui_kit::BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        close_clicked = true;
                    }
                    if self.submit_busy {
                        ui.spinner();
                        ui.label(RichText::new("提交中…").size(12.0).color(p.text_dim));
                    }
                });
            });
        if changed {
            self.refresh_submit_parse();
        }
        if submit_clicked {
            self.submit_magnet();
        }
        if close_clicked {
            self.show_submit_magnet = false;
        }
        self.show_submit_magnet = open && self.show_submit_magnet;
    }
}
