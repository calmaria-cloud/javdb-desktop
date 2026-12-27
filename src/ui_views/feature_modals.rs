//! 新功能 UI 弹窗与异步任务轮询：
//! - 个人 1–5 星评分 + 本地元数据纠错 / 与官方更新对账弹窗；
//! - WhatsLink 磁力在线验车（真实总大小 / 文件数 / 截图预览画廊）弹窗；
//! - WebDAV 后台任务、官方动态线路刷新任务的后台执行与主线程消息泵。

#![allow(clippy::all, unused_variables, unused_mut)]

use super::super::*;
use crate::ui_kit::{self, BtnKind, Icon};
use egui::ColorImage;
use std::sync::atomic::{AtomicBool, Ordering};

static STARTUP_DOMAIN_CHECKED: AtomicBool = AtomicBool::new(false);

fn split_names(s: &str) -> Vec<String> {
    s.split(|c: char| {
        c == ',' || c == '，' || c == '、' || c == '､' || c == '\n' || c == ';' || c == '；'
    })
    .map(|x| x.trim().to_string())
    .filter(|x| !x.is_empty())
    .collect()
}

fn join_names(v: &[String]) -> String {
    v.join("、")
}

fn detail_actors(d: &MovieDetail) -> Vec<String> {
    d.actors.iter().map(|a| a.name.clone()).collect()
}

fn detail_tags(d: &MovieDetail) -> Vec<String> {
    d.tags.iter().map(|t| t.name.clone()).collect()
}

fn detail_maker(d: &MovieDetail) -> String {
    d.maker.first().map(|m| m.name.clone()).unwrap_or_default()
}

impl crate::ui::JavDbApp {
    pub(in crate::ui) fn draw_feature_modals(&mut self, ctx: &Context) {
        self.draw_meta_override_modal(ctx);
        self.draw_inspect_modal(ctx);
    }

    // ------------------------------------------------------------------
    // 本地元数据覆盖 + 个人评分弹窗
    // ------------------------------------------------------------------

    pub(in crate::ui) fn open_meta_override_modal(&mut self) {
        let base = self.detail_official.clone().or_else(|| self.detail.clone());
        let Some(d) = base else { return };
        if self.detail_official.is_none() {
            self.detail_official = Some(d.clone());
        }
        let ov = self.meta_overrides.draft_from_detail(&d);
        self.meta_edit_actors_add_s = join_names(&ov.actors_add);
        self.meta_edit_actors_remove_s = join_names(&ov.actors_remove);
        self.meta_edit_tags_add_s = join_names(&ov.tags_add);
        self.meta_edit_tags_remove_s = join_names(&ov.tags_remove);
        self.meta_edit_draft = ov;
        self.meta_reconcile_lines.clear();
        self.show_meta_edit_modal = true;
    }

    pub(in crate::ui) fn refresh_detail_from_official_pub(&mut self) {
        self.refresh_detail_from_official();
    }

    /// 详情页本地正片/预览文件路径缓存（番号或下载列表状态变化时才重算）。
    pub(in crate::ui) fn cached_local_paths_for_code(
        &mut self,
        code: &str,
    ) -> (Option<String>, Option<std::path::PathBuf>) {
        let max_upd = self
            .downloads
            .iter()
            .map(|r| r.updated_at)
            .max()
            .unwrap_or(0);
        let len = self.downloads.len();
        if let Some((c, l, t, lp, pv)) = &self.detail_local_paths_cache {
            if c == code && *l == len && *t == max_upd {
                return (lp.clone(), pv.clone());
            }
        }
        let lp = self.find_local_playable_for_code(code);
        let pv: Option<std::path::PathBuf> = {
            let fallback = std::path::PathBuf::from(format!(
                "{}\\JavDB_previews\\{}_preview.mp4",
                std::env::var("USERPROFILE").unwrap_or_default(),
                code.chars()
                    .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    })
                    .collect::<String>()
            ));
            let recorded = self.index.as_ref().and_then(|i| i.preview_for_code(code));
            recorded
                .map(std::path::PathBuf::from)
                .filter(|pt| pt.exists())
                .or_else(|| {
                    if fallback.exists() {
                        Some(fallback)
                    } else {
                        None
                    }
                })
        };
        self.detail_local_paths_cache =
            Some((code.to_string(), len, max_upd, lp.clone(), pv.clone()));
        (lp, pv)
    }

    // ------------------------------------------------------------------
    // 后台 SSH 备份 / 设备重注册任务（杜绝 UI 线程同步 ssh/scp 阻塞）
    // ------------------------------------------------------------------

    pub(in crate::ui) fn start_backup_task(&mut self, kind: crate::ui::BackupTaskKind) {
        if self.misc_task_busy {
            self.toast("已有后台备份/设备任务正在运行，请稍候");
            return;
        }
        let cfg_snap = self.cfg.clone();
        let pwd = self.backup_pwd_input.clone();
        match &kind {
            crate::ui::BackupTaskKind::LocalOnly | crate::ui::BackupTaskKind::SshUpload { .. } => {
                if pwd.chars().count() < 8 {
                    self.toast("备份密码至少 8 个字符（用于 Argon2id 强加密保护）");
                    return;
                }
            }
            crate::ui::BackupTaskKind::SshDownload { .. }
            | crate::ui::BackupTaskKind::LocalRestore(_) => {
                if pwd.is_empty() {
                    self.toast("请先输入备份密码");
                    return;
                }
            }
            _ => {}
        }
        self.misc_task_busy = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.misc_task_rx = Some(rx);
        std::thread::spawn(move || {
            let msg = match kind {
                crate::ui::BackupTaskKind::LocalRestore(path) => {
                    let label = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    MiscUiMsg::RestoreReady(
                        crate::cloud_backup::read_backup_file(&path, &pwd).map(|b| (label, b)),
                    )
                }
                crate::ui::BackupTaskKind::LocalOnly
                | crate::ui::BackupTaskKind::SshUpload { .. } => {
                    let res = (|| -> Result<String, String> {
                        let bundle = crate::cloud_backup::try_collect_local_bundle(&cfg_snap)?;
                        let enc = crate::cloud_backup::encrypt_bundle(&bundle, &pwd)?;
                        let path = crate::cloud_backup::default_backup_local_dir()
                            .join(crate::cloud_backup::backup_name());
                        crate::config::atomic_write_bytes(&path, &enc)?;
                        if let crate::ui::BackupTaskKind::SshUpload { target, remote_dir } = kind {
                            let remote = crate::cloud_backup::upload_to_ssh_dir(
                                &path,
                                &target,
                                &remote_dir,
                            )?;
                            Ok(format!(
                                "加密备份成功并已上传（{} KB）→ {remote}",
                                enc.len() / 1024
                            ))
                        } else {
                            Ok(format!(
                                "已加密备份到本地（{} KB）：{}",
                                enc.len() / 1024,
                                path.display()
                            ))
                        }
                    })();
                    MiscUiMsg::BackupDone(res)
                }
                crate::ui::BackupTaskKind::SshList { target, remote_dir } => {
                    MiscUiMsg::SshListDone(crate::cloud_backup::list_ssh_backups(
                        &target,
                        &remote_dir,
                    ))
                }
                crate::ui::BackupTaskKind::SshDownload {
                    target,
                    remote_dir,
                    filename,
                } => {
                    let res = crate::cloud_backup::restore_from_ssh(
                        &target,
                        &filename,
                        &remote_dir,
                        &pwd,
                    );
                    MiscUiMsg::RestoreReady(res.map(|b| (filename, b)))
                }
            };
            let _ = tx.send(msg);
        });
    }

    pub(in crate::ui) fn start_device_reregister(&mut self) {
        if self.misc_task_busy {
            self.toast("已有后台任务正在执行，请稍候");
            return;
        }
        let proxy = self.settings_draft.effective_proxy();
        self.misc_task_busy = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.misc_task_rx = Some(rx);
        std::thread::spawn(move || {
            let r = crate::device_store::force_reregister(&proxy)
                .map(|_| "已重新注册本机专属匿名设备".to_string());
            let _ = tx.send(MiscUiMsg::DeviceReregisterDone(r));
        });
    }

    fn refresh_detail_from_official(&mut self) {
        if let Some(raw) = &self.detail_official {
            let mut d = raw.clone();
            self.meta_overrides.apply_to_detail(&mut d);
            self.detail = Some(d);
        }
        // 注意：不修改 self.library.favorites 存储的原始数据，收藏卡片在展示层动态合并覆盖即可。
    }

    fn draw_meta_override_modal(&mut self, ctx: &Context) {
        if !self.show_meta_edit_modal {
            return;
        }
        let mut open = self.show_meta_edit_modal;
        let mut want_close = false;
        let mut do_save = false;
        let mut do_remove = false;
        let mut do_reconcile = false;
        let mut do_rebase = false;
        let mut picked_stars: Option<u8> = None;
        let p = ui_kit::pal();

        Window::new("个人评分与本地资料纠错")
            .open(&mut open)
            .collapsible(false)
            .default_width(720.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(720.0);
                let code_label = self.meta_edit_draft.code.clone();
                ui.label(RichText::new(format!("番号：{code_label}　（所有修改只存在你的电脑上，不提交官方，不污染原始数据）")).size(12.0).color(p.text_dim));
                ui.add_space(8.0);

                // 个人 1–5 星评分
                Frame::new()
                    .fill(p.bg_chrome)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(Rounding::same(10))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("我的个人评分：").size(13.0).strong().color(p.text));
                            let cur = self.detail.as_ref().map(|d| self.library.personal_rating_detail(d)).unwrap_or(0);
                            for s in 1..=5u8 {
                                let col = if cur >= s { p.accent } else { p.text_faint };
                                if ui.add(egui::Button::new(RichText::new("★").size(24.0).color(col)).frame(false)).on_hover_text(format!("打 {s} 星")).clicked() {
                                    picked_stars = Some(s);
                                }
                                ui.add_space(2.0);
                            }
                            ui.add_space(8.0);
                            ui.label(RichText::new(if cur == 0 { "未评分".to_string() } else { format!("{cur} / 5 星（官方评分不受影响）") }).size(12.0).color(p.text_dim));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if cur > 0 && ui.small_button("清除个人评分").clicked() {
                                    picked_stars = Some(0);
                                }
                            });
                        });
                    });

                ui.add_space(8.0);
                let scroll_h = (ctx.screen_rect().height() * 0.42).clamp(160.0, 300.0);
                ScrollArea::vertical().max_height(scroll_h).id_salt("meta_ov_fields_scroll").show(ui, |ui| {
                    ui.label(RichText::new("本地资料纠错（留空表示跟随官方；演员/标签用逗号或顿号分隔）").size(12.0).color(p.text_dim));
                    ui.add_space(4.0);
                    egui::Grid::new("meta_ov_grid").num_columns(2).spacing(Vec2::new(12.0, 7.0)).show(ui, |ui| {
                        ui.label("标题覆盖：");
                        ui.add(TextEdit::singleline(&mut self.meta_edit_draft.title).desired_width(460.0).hint_text("留空使用官方标题"));
                        ui.end_row();
                        ui.label("片商覆盖：");
                        ui.add(TextEdit::singleline(&mut self.meta_edit_draft.maker).desired_width(460.0).hint_text("留空使用官方片商"));
                        ui.end_row();
                        ui.label("追加演员：");
                        ui.add(TextEdit::singleline(&mut self.meta_edit_actors_add_s).desired_width(460.0).hint_text("漏录的演员名字"));
                        ui.end_row();
                        ui.label("移除演员：");
                        ui.add(TextEdit::singleline(&mut self.meta_edit_actors_remove_s).desired_width(460.0).hint_text("多标/错标需隐藏的演员"));
                        ui.end_row();
                        ui.label("追加标签：");
                        ui.add(TextEdit::singleline(&mut self.meta_edit_tags_add_s).desired_width(460.0).hint_text("补充分类标签"));
                        ui.end_row();
                        ui.label("移除标签：");
                        ui.add(TextEdit::singleline(&mut self.meta_edit_tags_remove_s).desired_width(460.0).hint_text("不想看到的标签"));
                        ui.end_row();
                        ui.label("私人备注：");
                        ui.add(TextEdit::multiline(&mut self.meta_edit_draft.note).desired_rows(2).desired_width(460.0).hint_text("仅自己可见的备注文字"));
                        ui.end_row();
                    });
                    if !self.meta_reconcile_lines.is_empty() {
                        ui.add_space(8.0);
                        Frame::new().fill(p.bg_input).corner_radius(Rounding::same(8)).inner_margin(Margin::symmetric(10, 10)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for line in &self.meta_reconcile_lines {
                                ui.label(RichText::new(line).size(12.0).color(p.text));
                            }
                        });
                    }
                });
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui_kit::draw_action_button(ui, Some(Icon::Check), "保存本地修改", BtnKind::Primary, true).clicked() { do_save = true; }
                    if ui_kit::draw_action_button(ui, Some(Icon::Refresh), "与官方最新对账", BtnKind::Secondary, true).on_hover_text("对比保存覆盖时的官方基准与现在官方最新数据，判断是否需要合并").clicked() { do_reconcile = true; }
                    if ui_kit::draw_action_button(ui, Some(Icon::Shield), "重定官方基准", BtnKind::Ghost, true).on_hover_text("保留我的增删改，但认可当前官方最新数据为新基准（不再提示已看过的上游变动）").clicked() { do_rebase = true; }
                    if ui_kit::draw_action_button(ui, Some(Icon::Trash), "删除全部本地覆盖", BtnKind::Danger, true).clicked() { do_remove = true; }
                });
            });

        if let Some(stars) = picked_stars {
            if let Some(d) = self.detail.as_ref() {
                let (id, code) = (d.id.clone(), d.code.clone());
                self.library.set_personal_rating(&id, &code, stars);
                self.toast(if stars == 0 {
                    "已清除个人评分".into()
                } else {
                    format!("个人评分已设为 {stars} 星")
                });
            }
        }

        if do_save {
            self.meta_edit_draft.actors_add = split_names(&self.meta_edit_actors_add_s);
            self.meta_edit_draft.actors_remove = split_names(&self.meta_edit_actors_remove_s);
            self.meta_edit_draft.tags_add = split_names(&self.meta_edit_tags_add_s);
            self.meta_edit_draft.tags_remove = split_names(&self.meta_edit_tags_remove_s);
            if let Some(raw) = self.detail_official.as_ref() {
                // 若用户清空了修改项，自动更新基准避免误报差异
                self.meta_edit_draft.key = crate::meta_override::canonical_key(&raw.code, &raw.id);
                self.meta_edit_draft.code = raw.code.clone();
            }
            if self.meta_edit_draft.is_empty_content() {
                let (c, id) = (
                    self.meta_edit_draft.code.clone(),
                    self.meta_edit_draft
                        .key
                        .strip_prefix("id:")
                        .unwrap_or("")
                        .to_string(),
                );
                let _ = self.meta_overrides.remove(&c, &id);
                self.toast("本地修改为空，已恢复显示官方原始数据");
            } else {
                match self.meta_overrides.upsert(self.meta_edit_draft.clone()) {
                    Ok(()) => self.toast("本地纠错已保存并即时生效"),
                    Err(e) => self.toast(format!("保存失败：{e}")),
                }
            }
            self.refresh_detail_from_official();
            want_close = true;
        }
        if do_remove {
            if let Some(d) = self.detail_official.as_ref() {
                let (c, id) = (d.code.clone(), d.id.clone());
                match self.meta_overrides.remove(&c, &id) {
                    Ok(_) => {
                        self.toast("已删除本地纠错覆盖，恢复官方原样");
                        self.refresh_detail_from_official();
                        self.meta_reconcile_lines.clear();
                        want_close = true;
                    }
                    Err(e) => self.toast(format!("删除失败：{e}")),
                }
            }
        }
        if do_reconcile {
            self.meta_edit_draft.actors_add = split_names(&self.meta_edit_actors_add_s);
            self.meta_edit_draft.actors_remove = split_names(&self.meta_edit_actors_remove_s);
            self.meta_edit_draft.tags_add = split_names(&self.meta_edit_tags_add_s);
            self.meta_edit_draft.tags_remove = split_names(&self.meta_edit_tags_remove_s);
            if let Some(raw) = self.detail_official.as_ref() {
                let rep = self.meta_overrides.reconcile(
                    &self.meta_edit_draft,
                    &raw.title,
                    &detail_actors(raw),
                    &detail_tags(raw),
                    &detail_maker(raw),
                );
                let mut lines = Vec::new();
                if rep.official_unchanged {
                    lines.push(
                        "[一致] 官方基准未变：自你上次修改以来官方未改动这些字段。".to_string(),
                    );
                } else {
                    lines.push("[检测到更新] 官方后续订正对账结果：".to_string());
                    for f in &rep.official_changed_fields {
                        lines.push(format!("  · {f}"));
                    }
                    lines.push(
                        "当前本地增删改规则可直接合并，如认可可点「重定官方基准」记录新基线。"
                            .to_string(),
                    );
                }
                if !rep.merged_preview.is_empty() {
                    lines.push("生效中的本地合并结果：".to_string());
                    for l in &rep.merged_preview {
                        lines.push(format!("  · {l}"));
                    }
                }
                self.meta_reconcile_lines = lines;
            }
        }
        if do_rebase {
            if let Some(raw) = self.detail_official.as_ref() {
                let res = self.meta_overrides.rebase(
                    &raw.code,
                    &raw.id,
                    &raw.title,
                    &detail_actors(raw),
                    &detail_tags(raw),
                    &detail_maker(raw),
                );
                match res {
                    Ok(()) => {
                        self.meta_reconcile_lines =
                            vec!["[已重定] 以当前官方数据为新基线，本地增删改继续生效。".into()];
                        self.toast("已重定官方基准");
                    }
                    Err(e) => self.toast(format!("重定基准失败：{e}")),
                }
            }
        }
        self.show_meta_edit_modal = open && !want_close;
    }

    // ------------------------------------------------------------------
    // 磁力在线验车弹窗
    // ------------------------------------------------------------------

    pub(in crate::ui) fn open_magnet_inspect(&mut self, magnet_url: &str) {
        self.show_inspect_modal = true;
        self.inspect_error = None;
        self.inspect_rx = None;
        self.inspect_result = None;
        self.inspect_shots.clear();
        self.inspect_selected_shot = None;
        self.inspect_shot_rx = None;
        self.inspect_shot_bytes.clear();

        let proxy = self.cfg.effective_proxy();
        let cached = crate::magnet_inspect::extract_infohash(magnet_url)
            .and_then(|h| crate::magnet_inspect::load_cached(&h));
        if let Some(r) = cached {
            self.apply_inspect_result(r, true);
            return; // 已有 7 天内缓存，直接展示并自动加载截图
        }
        self.inspect_busy = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.inspect_rx = Some(rx);
        let magnet = magnet_url.to_string();
        std::thread::spawn(move || {
            let res = crate::magnet_inspect::inspect_magnet_cached(&magnet, &proxy);
            let _ = tx.send(res);
        });
    }

    fn apply_inspect_result(
        &mut self,
        r: crate::magnet_inspect::MagnetInspectResult,
        trigger_shots: bool,
    ) {
        self.inspect_busy = false;
        self.inspect_error = None;
        let shot_urls: Vec<String> = r.screenshots.iter().take(8).cloned().collect();
        self.inspect_shots = shot_urls.into_iter().map(|u| (u, None, false)).collect();
        self.inspect_selected_shot = if self.inspect_shots.is_empty() {
            None
        } else {
            Some(0)
        };
        self.inspect_result = Some(r);
        if trigger_shots {
            self.request_inspect_shots(8);
        }
    }

    pub(in crate::ui) fn request_inspect_shots(&mut self, max_count: usize) {
        if self.inspect_shot_rx.is_some() {
            return; // 当前一批截图仍在下载中
        }
        let Some(res) = &self.inspect_result else {
            return;
        };
        let existing: Vec<(String, bool)> = self
            .inspect_shots
            .iter()
            .map(|(u, t, _)| {
                (
                    u.clone(),
                    t.is_some() || self.inspect_shot_bytes.contains_key(u),
                )
            })
            .collect();
        let (merged_urls, need_fetch) =
            crate::magnet_inspect::plan_shot_fetch_queue(&existing, &res.screenshots, max_count);
        let mut merged: Vec<(String, Option<TextureHandle>, bool)> = Vec::new();
        for u in merged_urls {
            if let Some(old) = self.inspect_shots.iter().find(|(k, _, _)| *k == u) {
                let mut slot = old.clone();
                if need_fetch.contains(&u) {
                    slot.2 = false;
                }
                merged.push(slot);
            } else {
                merged.push((u, None, false));
            }
        }
        self.inspect_shots = merged;
        if self.inspect_selected_shot.is_none() && !self.inspect_shots.is_empty() {
            self.inspect_selected_shot = Some(0);
        }
        if need_fetch.is_empty() {
            return;
        }
        let proxy = self.cfg.effective_proxy();
        let (tx, rx) = std::sync::mpsc::channel();
        self.inspect_shot_rx = Some(rx);
        std::thread::spawn(move || {
            for u in need_fetch {
                let r = crate::magnet_inspect::fetch_image_bytes(&u, None, &proxy);
                if tx.send((u, r)).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    }

    fn draw_inspect_modal(&mut self, ctx: &Context) {
        if !self.show_inspect_modal {
            return;
        }
        let mut open = self.show_inspect_modal;
        let mut want_close = false;
        let mut load_more_shots = false;
        let mut save_selected_shot = false;
        let mut click_shot: Option<usize> = None;
        let p = ui_kit::pal();

        Window::new("磁力在线验车（WhatsLink 真实内容核验）")
            .open(&mut open)
            .collapsible(false)
            .default_width(860.0)
            .default_height(680.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(840.0);
                if self.inspect_busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("正在查询 WhatsLink 种子库（校验种子真实体积与内容截图）…").size(12.5).color(p.text_dim));
                    });
                }
                if let Some(err) = &self.inspect_error {
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(format!("未能完成验车：{err}")).size(12.5).color(p.red));
                        ui.label(RichText::new("提示：新发布的冷门磁力可能尚未被收录，这不代表磁力一定无效；可稍后重试，或结合来源与大小判断。").size(11.5).color(p.text_dim));
                    });
                }
                if let Some(res) = self.inspect_result.clone() {
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(&res.name).size(14.0).strong().color(p.text));
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui_kit::status_pill(ui, &format!("文件数 {}", res.file_count), p.blue);
                            ui_kit::status_pill(ui, &format!("总大小 {}", crate::magnet_inspect::human_size(res.total_size)), p.accent);
                            ui_kit::status_pill(ui, &format!("截图 {} 张", res.screenshots.len()), p.green);
                            if res.cached {
                                ui_kit::status_pill(ui, "7天内缓存", p.text_dim);
                            }
                        });
                        ui.label(RichText::new(format!("InfoHash: {}  ·  来源: {}", res.infohash, res.provider)).size(11.0).monospace().color(p.text_faint));
                    });

                    ui.add_space(6.0);
                    if !res.files.is_empty() {
                        ui.label(RichText::new(format!("文件清单（已返回 {} 条）：", res.files.len())).size(12.0).color(p.text_dim));
                        ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for f in res.files.iter().take(300) {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(crate::magnet_inspect::human_size(f.size)).size(11.5).monospace().color(p.accent_text));
                                    ui.add_space(8.0);
                                    ui.label(RichText::new(&f.name).size(12.0).color(p.text));
                                });
                            }
                        });
                    } else {
                        ui.label(RichText::new("说明：WhatsLink 公开接口提供种子聚合总大小、文件数与内容截图（截图是验真假、防货不对板的核心依据），不提供多文件种子逐文件清单。").size(11.0).color(p.text_faint));
                    }

                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        let pending = self.inspect_shot_rx.is_some();
                        if ui_kit::draw_action_button(ui, Some(Icon::Refresh), if pending { "截图加载中…" } else { "加载前 8 张截图" }, BtnKind::Primary, !pending).clicked() {
                            load_more_shots = true;
                        }
                        let all_n = res.screenshots.len().min(24);
                        let retry = self.inspect_shots.iter().any(|(_, _, failed)| *failed);
                        if ui_kit::draw_action_button(ui, Some(Icon::Film), &format!("加载全部截图（最多 {all_n} 张）"), BtnKind::Secondary, !pending && (retry || all_n > self.inspect_shots.len())).clicked() {
                            self.request_inspect_shots(all_n);
                        }
                    });
                    if load_more_shots {
                        self.request_inspect_shots(8);
                    }

                    ui.add_space(6.0);
                    // 选中大图
                    if let Some(si) = self.inspect_selected_shot.filter(|i| *i < self.inspect_shots.len()) {
                        let (u, tex_opt, failed) = self.inspect_shots[si].clone();
                        if let Some(tex) = tex_opt {
                            let max_w = 780.0_f32;
                            let max_h = 250.0_f32;
                            let ar = tex.size()[0] as f32 / tex.size()[1].max(1) as f32;
                            let mut w = max_w.min(max_h * ar);
                            let mut h = w / ar;
                            if h > max_h { h = max_h; w = h * ar; }
                            ui.horizontal(|ui| {
                                ui.add(egui::Image::new((tex.id(), Vec2::new(w, h))).corner_radius(Rounding::same(8)));
                                ui.vertical(|ui| {
                                    if ui_kit::draw_action_button(ui, Some(Icon::Download), "保存此截图到本地", BtnKind::Secondary, true).clicked() {
                                        save_selected_shot = true;
                                    }
                                    if ui_kit::draw_action_button(ui, Some(Icon::Link), "浏览器打开原图", BtnKind::Ghost, true).clicked() {
                                        let _ = open::that(&u);
                                    }
                                    if si > 0 && ui.small_button("← 上一张").clicked() {
                                        self.inspect_selected_shot = Some(si - 1);
                                    }
                                    if si + 1 < self.inspect_shots.len() && ui.small_button("下一张 →").clicked() {
                                        self.inspect_selected_shot = Some(si + 1);
                                    }
                                });
                            });
                        } else if failed {
                            ui.label(RichText::new("该截图下载失败或已被源站清理").size(12.0).color(p.text_dim));
                        } else {
                            ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("截图下载中…").size(12.0).color(p.text_dim)); });
                        }
                    }

                    // 缩略图条
                    ScrollArea::horizontal().id_salt("inspect_thumbs_strip").show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (i, (u, tex_opt, failed)) in self.inspect_shots.iter().enumerate() {
                                let selected = self.inspect_selected_shot == Some(i);
                                let border = if selected { Stroke::new(2.0_f32, p.accent) } else { Stroke::new(1.0_f32, p.border) };
                                Frame::new().stroke(border).corner_radius(Rounding::same(8)).inner_margin(Margin::symmetric(3, 3)).show(ui, |ui| {
                                    if let Some(tex) = tex_opt {
                                        let r = ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::new(140.0, 80.0)).sense(Sense::click()));
                                        if r.clicked() { click_shot = Some(i); }
                                    } else {
                                        let (rect, r) = ui.allocate_exact_size(Vec2::new(140.0, 80.0), Sense::click());
                                        ui.painter().rect_filled(rect, Rounding::same(6), p.bg_input);
                                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, if *failed { "加载失败" } else { "加载中…" }, egui::FontId::proportional(11.0), p.text_faint);
                                        if r.clicked() { click_shot = Some(i); }
                                    }
                                });
                            }
                        });
                    });
                    if res.screenshots.len() > 24 {
                        ui.label(RichText::new("（最多展示前 24 张截图，完整截图可点浏览器打开源页面查看）").size(10.5).color(p.text_faint));
                    }
                }
            });

        if let Some(i) = click_shot {
            self.inspect_selected_shot = Some(i);
        }
        if save_selected_shot {
            if let Some(si) = self.inspect_selected_shot {
                if let Some((u, _, _)) = self.inspect_shots.get(si) {
                    if let Some(bytes) = self.inspect_shot_bytes.get(u) {
                        let fname = format!(
                            "inspect_{}_{}.png",
                            self.inspect_result
                                .as_ref()
                                .map(|r| r.infohash.chars().take(8).collect::<String>())
                                .unwrap_or_default(),
                            si + 1
                        );
                        let dest = std::env::var_os("USERPROFILE")
                            .map(std::path::PathBuf::from)
                            .map(|p| p.join("Downloads"))
                            .unwrap_or_else(std::env::temp_dir)
                            .join(fname);
                        match std::fs::write(&dest, bytes) {
                            Ok(()) => self.toast(format!("截图已保存：{}", dest.display())),
                            Err(e) => self.toast(format!("保存截图失败：{e}")),
                        }
                    }
                }
            }
        }
        self.show_inspect_modal = open && !want_close;
    }

    // ------------------------------------------------------------------
    // WebDAV 与动态线路异步任务泵
    // ------------------------------------------------------------------

    pub(in crate::ui) fn start_domain_refresh(&mut self) {
        if self.domain_refreshing {
            return;
        }
        self.domain_refreshing = true;
        let proxy = self.cfg.effective_proxy();
        let (tx, rx) = std::sync::mpsc::channel();
        self.domain_refresh_rx = Some(rx);
        std::thread::spawn(move || {
            let r = crate::domain_manager::refresh_startup(&proxy, 15).map(|cfg| {
                format!(
                    "官方线路已同步：{} 个 API 域名，当前主用 {}，clock_offset {} 秒",
                    cfg.api_domains.len(),
                    cfg.active_domain,
                    cfg.clock_offset
                )
            });
            let _ = tx.send(r);
        });
    }

    /// 构建 WebDAV 客户端：手动操作（测试/上传/列表等）用当前编辑草稿；后台自动同步只用已保存生效的 `self.cfg.webdav`。
    fn webdav_client_for(
        &self,
        auto: bool,
    ) -> Result<(crate::webdav::WebDavClient, crate::config::WebDavSettings), String> {
        let wd = if auto {
            self.cfg.webdav.clone()
        } else {
            self.settings_draft.webdav.clone()
        };
        if auto && !wd.enabled {
            return Err("自动同步未在已保存设置中启用".into());
        }
        if wd.base_url.trim().is_empty() {
            return Err("请先填写 WebDAV 服务器地址（如 https://dav.jianguoyun.com/dav/）".into());
        }
        let wcfg = crate::webdav::WebDavConfig {
            enabled: wd.enabled,
            base_url: wd.base_url.clone(),
            username: wd.username.clone(),
            remote_dir: wd.remote_dir.clone(),
            auto_sync_minutes: wd.auto_sync_minutes,
            keep_snapshots: wd.keep_snapshots,
        };
        let pwd = if auto {
            wd.password()
        } else {
            self.webdav_password_draft.clone()
        };
        let proxy = if auto {
            self.cfg.effective_proxy()
        } else {
            self.settings_draft.effective_proxy()
        };
        let client = crate::webdav::WebDavClient::new_with_options(
            &wcfg,
            &pwd,
            &proxy,
            wd.accept_invalid_certs,
        )?;
        Ok((client, wd))
    }

    fn backup_password_for_action(&self) -> String {
        if !self.backup_pwd_input.trim().is_empty() {
            self.backup_pwd_input.clone()
        } else {
            crate::config::get_cred("backup_password").unwrap_or_default()
        }
    }

    pub(in crate::ui) fn start_webdav_action(&mut self, kind: WebDavActionKind) {
        if self.webdav_busy {
            return;
        }
        let is_auto_upload = matches!(kind, WebDavActionKind::Upload { auto: true });
        if is_auto_upload {
            // 每次尝试都重置计时，包含配置错误、凭据不可用、连接失败及后台任务中断。
            self.last_webdav_auto_sync = Some(Instant::now());
        }
        let bkp_pwd = match kind {
            WebDavActionKind::Upload { auto: true } => {
                crate::config::get_cred("backup_password").unwrap_or_default()
            }
            WebDavActionKind::Upload { auto: false } | WebDavActionKind::Download(_) => {
                self.backup_password_for_action()
            }
            _ => String::new(),
        };
        if matches!(kind, WebDavActionKind::Upload { .. }) && bkp_pwd.chars().count() < 8 {
            self.webdav_status_msg = if is_auto_upload {
                "未启用自动上传：请先记住至少 8 位的备份密码".into()
            } else {
                "上传前请先输入至少 8 位的备份密码".into()
            };
            if !is_auto_upload {
                self.toast(self.webdav_status_msg.clone());
            }
            return;
        }
        if matches!(kind, WebDavActionKind::Download(_)) && bkp_pwd.is_empty() {
            self.toast("请先输入备份密码");
            return;
        }
        let (client, wd_cfg) = match self.webdav_client_for(is_auto_upload) {
            Ok(v) => v,
            Err(e) => {
                if !is_auto_upload {
                    self.toast(e.clone());
                }
                self.webdav_status_msg = e;
                return;
            }
        };
        self.webdav_busy = true;
        let cur_cfg = self.cfg.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.webdav_rx = Some(rx);
        std::thread::spawn(move || {
            let msg = match kind {
                WebDavActionKind::Test => WebDavUiMsg::Tested(client.test_connection()),
                WebDavActionKind::List => WebDavUiMsg::Listed(
                    client
                        .list_backups()
                        .map(|items| items.into_iter().map(|i| i.name).collect()),
                ),
                WebDavActionKind::Upload { auto } => {
                    let res = (|| -> Result<(String, Vec<String>), String> {
                        let bundle = crate::cloud_backup::try_collect_local_bundle(&cur_cfg)?;
                        let enc = crate::cloud_backup::encrypt_bundle(&bundle, &bkp_pwd)?;
                        let fname = crate::cloud_backup::backup_name();
                        client.ensure_dir()?;
                        let saved = client.upload(&fname, &enc)?;
                        let keep = wd_cfg.keep_snapshots.clamp(1, 200);
                        let pruned = client
                            .prune_app_backups(keep, &saved)
                            .map_err(|e| format!("快照已保存，清理旧备份失败：{e}"))?;
                        Ok((saved, pruned))
                    })();
                    WebDavUiMsg::Uploaded { res, auto }
                }
                WebDavActionKind::Download(fname) => {
                    let res =
                        (|| -> Result<(String, crate::cloud_backup::BackupBundle), String> {
                            let bytes = client.download(&fname)?;
                            let bundle = crate::cloud_backup::decrypt_bundle(&bytes, &bkp_pwd)?;
                            Ok((fname, bundle))
                        })();
                    WebDavUiMsg::Downloaded(res)
                }
                WebDavActionKind::Delete(fname) => {
                    WebDavUiMsg::Deleted(client.delete(&fname).map(|_| fname))
                }
            };
            let _ = tx.send(msg);
        });
    }

    pub(in crate::ui) fn poll_v11_async(&mut self, ctx: &Context) {
        // 0. 卡片封面后台下载与 SSH/备份后台任务消息
        if self.card_cover_rx.is_some() {
            let mut got: Option<(String, Option<Vec<u8>>)> = None;
            let mut closed = false;
            if let Some(rx) = &self.card_cover_rx {
                match rx.try_recv() {
                    Ok(v) => got = Some(v),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint_after(Duration::from_millis(250))
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => closed = true,
                }
            }
            if closed {
                self.card_cover_rx = None;
            } else if let Some((url, bytes_opt)) = got {
                self.card_cover_rx = None;
                if let Some(bytes) = bytes_opt {
                    if let Ok(img) = crate::image_cache::decode_image(&bytes) {
                        self.card_cover_loaded = Some((url, img.to_rgba8()));
                        if self.show_card_modal.is_some() {
                            self.render_current_card_texture();
                        }
                    }
                }
            }
        }

        if self.misc_task_rx.is_some() {
            let mut recv: Option<MiscUiMsg> = None;
            let mut closed = false;
            if let Some(rx) = &self.misc_task_rx {
                match rx.try_recv() {
                    Ok(m) => recv = Some(m),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint_after(Duration::from_millis(250))
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => closed = true,
                }
            }
            if closed {
                self.misc_task_rx = None;
                self.misc_task_busy = false;
            } else if let Some(m) = recv {
                self.misc_task_rx = None;
                self.misc_task_busy = false;
                match m {
                    MiscUiMsg::BackupDone(res) => match res {
                        Ok(msg) => {
                            self.backup_status_msg = msg.clone();
                            self.toast(msg);
                        }
                        Err(e) => {
                            self.backup_status_msg = format!("备份失败：{e}");
                            self.toast(self.backup_status_msg.clone());
                        }
                    },
                    MiscUiMsg::SshListDone(res) => match res {
                        Ok(list) => {
                            self.backup_remote_files = list;
                            self.backup_status_msg =
                                format!("远端目录共有 {} 个备份", self.backup_remote_files.len());
                        }
                        Err(e) => {
                            self.backup_status_msg = format!("查询远端备份失败：{e}");
                        }
                    },
                    MiscUiMsg::RestoreReady(res) => match res {
                        Ok((label, bundle)) => {
                            self.show_restore_confirm = Some((bundle, label));
                        }
                        Err(e) => {
                            self.toast(format!("读取或解密备份失败：{e}"));
                        }
                    },
                    MiscUiMsg::DeviceReregisterDone(res) => match res {
                        Ok(msg) => self.toast(msg),
                        Err(e) => self.toast(format!("重新注册失败：{e}")),
                    },
                }
            }
        }

        // 1. 磁力验车结果
        if let Some(rx) = &self.inspect_rx {
            match rx.try_recv() {
                Ok(Ok(r)) => {
                    self.inspect_rx = None;
                    self.apply_inspect_result(r, true);
                }
                Ok(Err(e)) => {
                    self.inspect_rx = None;
                    self.inspect_busy = false;
                    self.inspect_error = Some(e);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.inspect_rx = None;
                    self.inspect_busy = false;
                    self.inspect_error = Some("验车后台任务意外中断".into());
                }
            }
        }

        // 2. 验车截图纹理生成
        if self.inspect_shot_rx.is_some() {
            let mut events = Vec::new();
            let mut disconnected = false;
            if let Some(rx) = &self.inspect_shot_rx {
                loop {
                    match rx.try_recv() {
                        Ok(item) => events.push(item),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
            }
            for (url, res) in events {
                match res {
                    Ok(bytes) => {
                        if let Ok(img) = crate::image_cache::decode_image(&bytes) {
                            let rgba = img.to_rgba8();
                            let (w, h) = (rgba.width(), rgba.height());
                            let pixels: Vec<Color32> = rgba
                                .pixels()
                                .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
                                .collect();
                            let tex = ctx.load_texture(
                                format!("inspect_shot_{url}"),
                                ColorImage {
                                    size: [w as usize, h as usize],
                                    pixels,
                                },
                                egui::TextureOptions::LINEAR,
                            );
                            if self.inspect_shot_bytes.len() < 32 {
                                self.inspect_shot_bytes.insert(url.clone(), bytes);
                            }
                            if let Some(slot) =
                                self.inspect_shots.iter_mut().find(|(k, _, _)| *k == url)
                            {
                                slot.1 = Some(tex);
                                slot.2 = false;
                            }
                        } else if let Some(slot) =
                            self.inspect_shots.iter_mut().find(|(k, _, _)| *k == url)
                        {
                            slot.2 = true;
                        }
                    }
                    Err(_) => {
                        if let Some(slot) =
                            self.inspect_shots.iter_mut().find(|(k, _, _)| *k == url)
                        {
                            slot.2 = true;
                        }
                    }
                }
            }
            let pending_left = self
                .inspect_shots
                .iter()
                .any(|(_, t, f)| t.is_none() && !*f);
            if disconnected || !pending_left {
                for (_, tex, failed) in &mut self.inspect_shots {
                    if tex.is_none() {
                        *failed = true;
                    }
                }
                self.inspect_shot_rx = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }

        // 3. 动态线路刷新结果
        if let Some(rx) = &self.domain_refresh_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.domain_refresh_rx = None;
                    self.domain_refreshing = false;
                    match res {
                        Ok(m) => self.toast(m),
                        Err(e) => {
                            self.toast(format!("同步官方线路失败（已保留本地兜底域名）：{e}"))
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(300))
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.domain_refresh_rx = None;
                    self.domain_refreshing = false;
                }
            }
        }

        // 启动后首次自动同步官方域名（若超过 6 小时未更新）
        if !STARTUP_DOMAIN_CHECKED.swap(true, Ordering::SeqCst) && self.cfg.prefer_dynamic_domains {
            let dc = crate::domain_manager::load();
            let now = crate::subs::now_ts();
            if dc.updated_at == 0 || now.saturating_sub(dc.updated_at) > 6 * 3600 {
                self.start_domain_refresh();
            }
        }

        // 4. WebDAV 任务消息
        let message = self.webdav_rx.as_ref().map(|rx| rx.try_recv());
        if let Some(Err(reason)) = &message {
            if *reason == std::sync::mpsc::TryRecvError::Disconnected {
                self.webdav_rx = None;
                self.webdav_busy = false;
                self.webdav_status_msg = "WebDAV 后台任务意外中断，请重试".into();
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
        if let Some(Ok(m)) = message {
            self.webdav_busy = false;
            self.webdav_rx = None;
            match m {
                WebDavUiMsg::Tested(res) => {
                    let text = match &res {
                        Ok(s) => format!("[成功] {s}"),
                        Err(e) => format!("[失败] 连接失败：{e}"),
                    };
                    self.webdav_status_msg = text.clone();
                    self.toast(text);
                }
                WebDavUiMsg::Uploaded { res, auto } => match res {
                    Ok((fname, pruned)) => {
                        let msg = if pruned.is_empty() {
                            format!("已上传加密快照 {fname}")
                        } else {
                            format!("已上传加密快照 {fname}，并清理 {} 个旧快照", pruned.len())
                        };
                        self.webdav_status_msg = msg.clone();
                        self.last_webdav_auto_sync = Some(Instant::now());
                        if !auto {
                            self.toast(msg);
                        }
                    }
                    Err(e) => {
                        let msg = format!("WebDAV 上传失败：{e}");
                        self.webdav_status_msg = msg.clone();
                        if !auto {
                            self.toast(msg);
                        }
                    }
                },
                WebDavUiMsg::Listed(res) => match res {
                    Ok(list) => {
                        self.webdav_remote_files = list;
                        self.webdav_status_msg =
                            format!("远端共有 {} 个加密备份快照", self.webdav_remote_files.len());
                    }
                    Err(e) => {
                        self.webdav_status_msg = format!("获取 WebDAV 列表失败：{e}");
                        self.toast(self.webdav_status_msg.clone());
                    }
                },
                WebDavUiMsg::Downloaded(res) => match res {
                    Ok((label, bundle)) => {
                        self.show_restore_confirm = Some((bundle, format!("WebDAV · {label}")));
                    }
                    Err(e) => {
                        self.toast(format!("下载/解密 WebDAV 备份失败：{e}"));
                        self.webdav_status_msg = format!("下载失败：{e}");
                    }
                },
                WebDavUiMsg::Deleted(res) => match res {
                    Ok(fname) => {
                        self.webdav_remote_files.retain(|x| x != &fname);
                        self.toast(format!("已删除远端快照 {fname}"));
                    }
                    Err(e) => self.toast(format!("删除远端快照失败：{e}")),
                },
            }
        }

        // 5. WebDAV 定时自动同步仅使用已保存的备份密码。
        if self.cfg.webdav.enabled && self.cfg.webdav.auto_sync_minutes >= 1 && !self.webdav_busy {
            let interval_secs = (self.cfg.webdav.auto_sync_minutes as u64).clamp(1, 1440) * 60;
            let due = self
                .last_webdav_auto_sync
                .map(|t| t.elapsed().as_secs() >= interval_secs)
                .unwrap_or(false);
            if self.last_webdav_auto_sync.is_none() {
                self.last_webdav_auto_sync = Some(Instant::now());
            } else if due {
                self.start_webdav_action(WebDavActionKind::Upload { auto: true });
            }
        }
    }
}
