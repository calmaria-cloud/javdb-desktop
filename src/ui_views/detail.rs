//! 从 ui.rs 拆出的 `detail` 视图实现（同一 impl 块拆分，可访问 JavDbApp 私有字段）。
#![allow(clippy::all, dead_code, unused_variables, unused_mut)]

use super::super::*;
use super::browse::layout_text_lines;
use crate::theme as app_theme;

impl crate::ui::JavDbApp {
    pub(in crate::ui) fn draw_detail(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        if self.detail_loading && self.detail.is_none() {
            draw_detail_skeleton(ui);
            return;
        }

        let detail_snapshot = self.detail.clone();
        if let Some(err) = self.detail_error.clone() {
            self.draw_error_box(ui, &err, actions, true);
            if detail_snapshot.is_none() {
                return;
            }
        }

        let Some(d) = detail_snapshot else { return };
        let p = ui_kit::pal();

        ScrollArea::vertical().id_salt(("detail", &d.url)).show(ui, |ui| {
            let full_w = ui.available_width();
            let cover_tex = self.images.request(
                &self.ctx,
                &self.cmd_tx,
                &d.cover_url,
                &self.cfg.proxy,
                &self.cfg.base_url,
            );

            // ---------------- 1. 沉浸式 Hero 区域 ----------------
            let hero_frame = Frame::new()
                .fill(p.bg_chrome)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(Rounding::same(16))
                .inner_margin(Margin::symmetric(20, 16))
                .show(ui, |ui| {
                    let inner_w = (full_w - 44.0).max(240.0);
                    ui.set_min_width(inner_w);
                    let cover_w = 290.0_f32.min((inner_w - 120.0).max(190.0));
                    let cover_h = cover_w / 1.47;
                    let gap = 24.0;
                    let right_w = (inner_w - cover_w - gap).max(200.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        // 左列：封面（圆角裁切可点原图）+ 评分/磁链摘要卡
                        ui.allocate_ui_with_layout(Vec2::new(cover_w, cover_h + 140.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(cover_w);
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(cover_w, cover_h), Sense::click());
                            ui.painter().rect_filled(rect, Rounding::same(10), p.bg_input);
                            if let Some((tex, tw, th)) = &cover_tex {
                                ui_kit::paint_cover_crop(ui, rect, tex, *tw, *th, 10);
                            } else {
                                ui_kit::draw_icon(ui.painter(), rect.center(), 34.0, Icon::Film, p.text_faint);
                            }
                            ui.painter().rect_stroke(rect, Rounding::same(10), Stroke::new(1.0_f32, p.border_light), egui::StrokeKind::Inside);
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::ZoomIn);
                            }
                            if resp.clicked() {
                                actions.push(UiAction::OpenCoverPreview);
                            }
                            resp.on_hover_text("点击查看原尺寸封面");

                            ui.add_space(10.0);
                            Frame::new()
                                .fill(p.card)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(Rounding::same(10))
                                .inner_margin(Margin::symmetric(12, 9))
                                .show(ui, |ui| {
                                    ui.set_min_width((cover_w - 24.0).max(120.0));
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        if let Some(sc) = d.score {
                                            ui_kit::icon_widget(ui, Icon::StarFill, 16.0, p.accent);
                                            let summary = if d.score_text.is_empty() { format!("{sc:.2} / 5") } else { d.score_text.clone() };
                                            ui.allocate_ui(Vec2::new(140.0, 28.0), |ui| {
                                                ui.add(egui::Label::new(RichText::new(summary).size(12.5).color(p.text)).truncate());
                                            });
                                        } else {
                                            ui.label(RichText::new("暂无评分").size(12.5).color(p.text_dim));
                                        }
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui_kit::status_pill(ui, &format!("{} 磁链", d.magnets.len()), p.blue);
                                        });
                                    });
                                });
                            ui.add_space(6.0);
                            let mut new_stars: Option<u8> = None;
                            let mut open_meta = false;
                            Frame::new()
                                .fill(p.bg_chrome)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(Rounding::same(10))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 3.0;
                                        ui.label(RichText::new("我的评分").size(12.0).color(p.text_dim));
                                        ui.add_space(4.0);
                                        let cur_stars = self.library.personal_rating_detail(&d);
                                        for s in 1..=5u8 {
                                            let col = if cur_stars >= s { p.accent } else { p.text_dim };
                                            if ui.add(egui::Button::new(RichText::new("★").size(20.0).color(col)).frame(false).min_size(Vec2::new(20.0, 24.0))).on_hover_text(format!("打 {s} 星（个人评分，不影响官方分数；再次点击同一颗星可清除）")).clicked() {
                                                new_stars = Some(if cur_stars == s { 0 } else { s });
                                            }
                                        }
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui.small_button("纠错/对账").on_hover_text("本地订正标题/演员/标签、写备注，与官方更新对账").clicked() {
                                                open_meta = true;
                                            }
                                        });
                                    });
                                });
                            if let Some(ns) = new_stars {
                                self.library.set_personal_rating(&d.id, &d.code, ns);
                            }
                            if open_meta {
                                self.open_meta_override_modal();
                            }
                        });

                        ui.add_space(gap);

                        // 右列：番号、标题、元数据、标签、两组操作按钮
                        ui.allocate_ui_with_layout(Vec2::new(right_w, 420.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(right_w);
                            ui.vertical(|ui| {
                                ui.set_width(right_w);

                                // 第一行：大号番号 + 缓存胶囊 + loading + 右侧评分大徽章
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let max_code_w = (ui.available_width() - 222.0).max(80.0);
                                    let code = super::browse::layout_text_lines(ui, &d.code, app_theme::bold_font(30.0), max_code_w, 1)
                                        .into_iter().next().unwrap_or_default();
                                    ui.label(RichText::new(code).font(app_theme::bold_font(30.0)).color(p.accent_text)).on_hover_text(&d.code);
                                    if self.detail_from_cache {
                                        ui_kit::status_pill(ui, "缓存", p.accent_text);
                                    }
                                    if self.detail_loading {
                                        ui.spinner();
                                    }
                                    if d.score.is_some() {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            draw_score_badge(ui, d.score, &d.score_text);
                                        });
                                    }
                                });
                                ui.add_space(2.0);
                                ui.label(RichText::new(&d.title).font(app_theme::bold_font(15.5)).color(p.text));
                                if let Some(ov) = self.meta_overrides.get(&d.code, &d.id) {
                                    ui.horizontal_wrapped(|ui| {
                                        ui_kit::status_pill(ui, "已套用本地资料纠错", p.green);
                                        if !ov.note.trim().is_empty() {
                                            ui.label(RichText::new(format!("备注：{}", ov.note.trim())).size(11.5).color(p.accent_text));
                                        }
                                    });
                                }
                                if !d.origin_title.is_empty() {
                                    ui.label(RichText::new(&d.origin_title).size(12.5).color(p.text_dim));
                                }
                                ui.add_space(10.0);

                                // 元数据：基础两列键值对 + 可点链接行
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 28.0;
                                    draw_kv_item(ui, "发行日期", if d.release_date.is_empty() { "-" } else { &d.release_date });
                                    draw_kv_item(ui, "片长", if d.duration.is_empty() { "-" } else { &d.duration });
                                    if d.score.is_none() && !d.score_text.is_empty() {
                                        draw_kv_item(ui, "评分", &d.score_text);
                                    }
                                });
                                ui.add_space(4.0);

                                self.draw_link_row(ui, "导演", &d.director, actions);
                                self.draw_link_row(ui, "片商", &d.maker, actions);
                                self.draw_link_row(ui, "发行", &d.publisher, actions);
                                self.draw_link_row(ui, "系列", &d.series, actions);
                                self.draw_link_row(ui, "演员", &d.actors, actions);

                                // 标签行：chip 点击筛选 + 小铃铛订阅标签（前 8 个标签带铃铛）
                                if !d.tags.is_empty() {
                                    let mut open_tag: Option<String> = None;
                                    let mut sub_tag: Option<LinkItem> = None;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 5.0);
                                        ui.label(RichText::new("标签").size(12.5).color(p.text_dim));
                                        ui.add_space(4.0);
                                        for (ti, t) in d.tags.iter().take(30).enumerate() {
                                            if ui_kit::chip(ui, &t.name, false)
                                                .on_hover_text("点击筛选该标签的作品")
                                                .clicked()
                                            {
                                                open_tag = Some(t.url.clone());
                                            }
                                            if ti < 8 {
                                                if ui_kit::icon_widget(ui, Icon::Bell, 18.0, p.text_faint)
                                                    .on_hover_text(format!("订阅标签「{}」的新片", t.name))
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    sub_tag = Some(t.clone());
                                                }
                                            }
                                        }
                                    });
                                    if let Some(url) = open_tag {
                                        actions.push(UiAction::OpenTagFilter(url));
                                    }
                                    if let Some(t) = sub_tag {
                                        self.add_subscription(SubKind::Tag, t.name, t.url);
                                    }
                                }

                                ui.add_space(12.0);

                                // 第一组：核心动作按钮
                                let mut act_fav = false;
                                let mut act_cloud = false;
                                let mut act_local: Option<String> = None;
                                let mut act_preview_mp4 = false;
                                let mut act_preview_ext = false;
                                let mut act_play_local_preview: Option<String> = None;

                                // 缓存本地正片/预览路径（按番号 + 下载列表变化失效），避免每帧查询 SQLite 与多次磁盘 stat
                                let (local_main, local_preview) = self.cached_local_paths_for_code(&d.code);
                                let is_fav = self.library.is_favorite(&d.id)
                                    || self.library.favorites.iter().any(|f| f.code == d.code);
                                let has_jwt = self.cfg.app_auth.has_jwt();

                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(7.0, 6.0);
                                    let (fav_icon, fav_txt, fav_kind) = if is_fav {
                                        (Icon::HeartFill, "已收藏", ui_kit::BtnKind::Success)
                                    } else {
                                        (Icon::Heart, "加入收藏", ui_kit::BtnKind::Primary)
                                    };
                                    if ui_kit::draw_action_button(ui, Some(fav_icon), fav_txt, fav_kind, true)
                                        .on_hover_text(if is_fav { "点击取消本地收藏" } else { "加入本地收藏夹" })
                                        .clicked()
                                    {
                                        act_fav = true;
                                    }
                                    if ui_kit::draw_action_button(ui, Some(Icon::Cloud), "云端清单", ui_kit::BtnKind::Secondary, true)
                                        .on_hover_text("同步保存到 JavDB 账号的云端清单")
                                        .clicked()
                                    {
                                        act_cloud = true;
                                    }
                                    if let Some(rec) = &local_main {
                                        if ui_kit::draw_action_button(ui, Some(Icon::Play), "播放已下载正片", ui_kit::BtnKind::Primary, true)
                                            .on_hover_text(rec)
                                            .clicked()
                                        {
                                            act_local = Some(rec.clone());
                                        }
                                    }
                                    if !d.preview_video.is_empty() {
                                        if ui_kit::draw_action_button(ui, Some(Icon::Film), "外部播放器播预览流", ui_kit::BtnKind::Secondary, true)
                                            .on_hover_text("自动带 Referer/Cookie 调 mpv/VLC 播放 HLS 预览流")
                                            .clicked()
                                        {
                                            act_preview_ext = true;
                                        }
                                        if ui_kit::draw_action_button(ui, Some(Icon::Download), "导出预览 MP4", ui_kit::BtnKind::Secondary, true)
                                            .on_hover_text("免费拉取官方 HLS 预览流并解密保存到 Downloads\\JavDB_previews（约2分钟，需 ffmpeg，非 VIP 可用）")
                                            .clicked()
                                        {
                                            act_preview_mp4 = true;
                                        }
                                    }
                                    if let Some(pt) = &local_preview {
                                        if ui_kit::draw_action_button(ui, Some(Icon::Play), "播放已导出预览", ui_kit::BtnKind::Success, true)
                                            .on_hover_text(pt.display().to_string())
                                            .clicked()
                                        {
                                            act_play_local_preview = Some(pt.to_string_lossy().to_string());
                                        }
                                    }
                                });

                                if act_fav {
                                    let summary = MovieSummary {
                                        id: d.id.clone(),
                                        path: d.url.clone(),
                                        code: d.code.clone(),
                                        title: d.title.clone(),
                                        cover_url: d.cover_url.clone(),
                                        release_date: d.release_date.clone(),
                                        score: d.score,
                                        score_text: d.score_text.clone(),
                                        tags: d.tags.iter().map(|t| t.name.clone()).collect(),
                                        has_magnet: !d.magnets.is_empty(),
                                        magnets_count: d.magnets.len() as u32,
                                        duration: 0,
                                        can_play: false,
                                        origin_title: d.origin_title.clone(),
                                        actors: d.actors.iter().map(|a| a.name.clone()).collect(),
                                        maker: d.maker.first().map(|m| m.name.clone()).unwrap_or_default(),
                                    };
                                    actions.push(UiAction::ToggleFav(summary));
                                }
                                if act_cloud {
                                    self.show_list_modal = true;
                                    self.list_options.clear();
                                    self.list_options_error = None;
                                    self.request_list_options();
                                }
                                if let Some(rec) = act_local {
                                    actions.push(UiAction::OpenLocalFile(rec));
                                }
                                if act_preview_ext {
                                    self.play_preview_m3u8_external(&d);
                                }
                                if act_preview_mp4 {
                                    self.toast("正在后台下载并导出免费预览 MP4，完成后会弹出路径提示…");
                                    let _ = self.cmd_tx.send(WorkerCmd::ExportPreviewMp4 {
                                        preview_api_url: d.preview_video.clone(),
                                        detail_url: d.url.clone(),
                                        code: d.code.clone(),
                                        base_url: self.cfg.base_url.clone(),
                                        cookie: self.cfg.cookie_plain(),
                                        proxy: self.cfg.proxy.clone(),
                                        tunnel: self.cfg.tunnel.clone(),
                                    });
                                }
                                if let Some(fp) = act_play_local_preview {
                                    actions.push(UiAction::OpenLocalFile(fp));
                                }

                                // 第二组：次要动作紧凑 Ghost 按钮
                                ui.add_space(5.0);
                                let mut act_copy_code = false;
                                let mut act_copy_url = false;
                                let mut act_open_web = false;
                                let mut act_refresh = false;
                                let mut act_smart_lib = false;
                                let mut act_jwt = false;
                                let mut act_want = false;
                                let mut act_watched = false;

                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                                    if ui_kit::draw_action_button(ui, Some(Icon::Copy), "复制番号", ui_kit::BtnKind::Ghost, true).clicked() {
                                        act_copy_code = true;
                                    }
                                    if ui_kit::draw_action_button(ui, Some(Icon::Link), "复制链接", ui_kit::BtnKind::Ghost, true).clicked() {
                                        act_copy_url = true;
                                    }
                                    if ui_kit::draw_action_button(ui, Some(Icon::External), "浏览器打开", ui_kit::BtnKind::Ghost, true).clicked() {
                                        act_open_web = true;
                                    }
                                    if ui_kit::draw_action_button(ui, Some(Icon::Refresh), "刷新详情", ui_kit::BtnKind::Ghost, true).clicked() {
                                        act_refresh = true;
                                    }
                                    if ui_kit::draw_action_button(ui, Some(Icon::Wand), "智能片库规则", ui_kit::BtnKind::Ghost, true)
                                        .on_hover_text("保存当前影片筛选/标签为智能片库规则")
                                        .clicked()
                                    {
                                        act_smart_lib = true;
                                    }
                                    if has_jwt {
                                        if ui_kit::draw_action_button(ui, Some(Icon::Tv), "App 播放源", ui_kit::BtnKind::Ghost, true)
                                            .on_hover_text("调用 /api/v1/movies/{id}/play 获取 play_sources（需 VIP）")
                                            .clicked()
                                        {
                                            act_jwt = true;
                                        }
                                    }
                                    if !self.cfg.cookie_plain().is_empty() {
                                        if ui_kit::draw_action_button(ui, Some(Icon::Bookmark), "JavDB 想看", ui_kit::BtnKind::Ghost, true)
                                            .on_hover_text("JavDB 标记想看")
                                            .clicked()
                                        {
                                            act_want = true;
                                        }
                                        if ui_kit::draw_action_button(ui, Some(Icon::Check), "JavDB 看过", ui_kit::BtnKind::Ghost, true)
                                            .on_hover_text("JavDB 标记看过")
                                            .clicked()
                                        {
                                            act_watched = true;
                                        }
                                    }
                                });

                                if act_copy_code {
                                    actions.push(UiAction::Copy(d.code.clone(), format!("已复制番号 {}", d.code)));
                                }
                                if act_copy_url {
                                    actions.push(UiAction::Copy(d.url.clone(), "已复制网页链接".to_string()));
                                }
                                if act_open_web {
                                    actions.push(UiAction::OpenExternal(d.url.clone()));
                                }
                                if act_refresh {
                                    self.detail_loading = true;
                                    self.detail_error = None;
                                    let _ = self.cmd_tx.send(WorkerCmd::FetchDetail {
                                        request_id: {
                                            self.detail_request_id += 1;
                                            self.active_detail_request = self.detail_request_id;
                                            self.detail_request_id
                                        },
                                        url: d.url.clone(),
                                        cookie: self.cfg.cookie_plain(),
                                        proxy: self.cfg.proxy.clone(),
                                        tunnel: self.cfg.tunnel.clone(),
                                        base_url: self.cfg.base_url.clone(),
                                        force: true,
                                    });
                                }
                                if act_smart_lib {
                                    self.open_smart_lib_with_context(&d);
                                }
                                if act_jwt {
                                    self.request_app_jwt(AppJwtQuery::PlaySources { movie_id: d.id.clone() }, format!("播放源 {}", d.code));
                                }
                                if act_want {
                                    let _ = self.cmd_tx.send(WorkerCmd::PostReview {
                                        base_url: self.cfg.base_url.clone(),
                                        detail_url: d.url.clone(),
                                        action: "want_to_watch".into(),
                                        cookie: self.cfg.cookie_plain(),
                                        proxy: self.cfg.proxy.clone(),
                                        tunnel: self.cfg.tunnel.clone(),
                                    });
                                }
                                if act_watched {
                                    let _ = self.cmd_tx.send(WorkerCmd::PostReview {
                                        base_url: self.cfg.base_url.clone(),
                                        detail_url: d.url.clone(),
                                        action: "watched".into(),
                                        cookie: self.cfg.cookie_plain(),
                                        proxy: self.cfg.proxy.clone(),
                                        tunnel: self.cfg.tunnel.clone(),
                                    });
                                }
                            });
                        });
                    });
                });



            // ---------------- 2. 现代下划线 Tab 栏 ----------------
            ui.add_space(16.0);
            draw_detail_tab_bar(ui, self, &d);

            ui.add_space(12.0);

            // ---------------- 3. Tab 内容区 ----------------
            if self.detail_tab == DetailTab::Magnets {
                self.draw_magnets_tab(ui, &d, actions);
            }

            if self.detail_tab == DetailTab::Reviews {
                self.draw_reviews_tab(ui, &d);
            }

            if self.detail_tab == DetailTab::Related {
                self.draw_related_tab(ui, &d, actions);
            }

            if self.detail_tab == DetailTab::Samples {
                draw_samples_tab(ui, self, &d, actions);
            }
        });
    }

    /// 磁力列表 Tab（筛选卡片 + 批量操作 + 三栏磁链卡片）
    pub(in crate::ui) fn draw_magnets_tab(
        &mut self,
        ui: &mut Ui,
        d: &MovieDetail,
        actions: &mut Vec<UiAction>,
    ) {
        let p = ui_kit::pal();

        // 顶部工具卡片（两行：筛选/排序 + 批量操作）
        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            // 第一行：说明 + 筛选 + checkbox + 排序 + 提交磁链
            let mut do_submit_magnet = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);

                ui.add(
                    TextEdit::singleline(&mut self.magnet_filter)
                        .desired_width(210.0)
                        .hint_text("关键词或分辨率"),
                );
                ui.checkbox(&mut self.magnet_only_hd, "仅高清");
                ui.checkbox(&mut self.magnet_only_cn, "仅中字");
                ComboBox::from_id_salt("magnet_sort")
                    .width(156.0)
                    .selected_text(match self.magnet_sort {
                        MagnetSort::Default => "默认顺序",
                        MagnetSort::SizeDesc => "体积：大 → 小",
                        MagnetSort::SizeAsc => "体积：小 → 大",
                        MagnetSort::ScoreDesc => "质量评分：高 → 低",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.magnet_sort, MagnetSort::ScoreDesc, "质量评分：高 → 低");
                        ui.selectable_value(&mut self.magnet_sort, MagnetSort::Default, "默认顺序");
                        ui.selectable_value(&mut self.magnet_sort, MagnetSort::SizeDesc, "体积：大 → 小");
                        ui.selectable_value(&mut self.magnet_sort, MagnetSort::SizeAsc, "体积：小 → 大");
                    });
                if ui_kit::draw_action_button(ui, Some(Icon::Trophy), "按评分排序", ui_kit::BtnKind::Ghost, true)
                    .on_hover_text("一键切换到质量评分从高到低")
                    .clicked()
                {
                    self.magnet_sort = MagnetSort::ScoreDesc;
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Plus), "提交磁链", ui_kit::BtnKind::Secondary, true)
                    .on_hover_text("登录后向 JavDB 提交 magnet 或 ed2k 链接（磁链来自网友共享，提交后等待审核公开）")
                    .clicked()
                {
                    do_submit_magnet = true;
                }
            });
            if do_submit_magnet {
                self.open_submit_magnet_modal();
            }

            ui.add_space(8.0);

            // 第二行：批量操作条
            let filtered = self.filtered_magnets();
            let selected_urls: Vec<String> = filtered
                .iter()
                .filter(|v| self.magnet_selected.contains(&v.item.url))
                .map(|v| v.item.url.clone())
                .collect();
            let count = selected_urls.len();
            let filtered_urls: Vec<String> = filtered.iter().map(|v| v.item.url.clone()).collect();

            let mut act_sel_all = false;
            let mut act_clear_sel = false;
            let mut act_copy_sel = false;
            let mut act_save_sel = false;
            let mut act_copy_all = false;
            let mut act_export = false;

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                // 已选计数胶囊徽章
                let badge_txt = format!("已选 {}", count);
                let font = app_theme::bold_font(12.0);
                let bw = ui.painter().layout_no_wrap(badge_txt.clone(), font.clone(), if count > 0 { p.accent_text } else { p.text_dim }).size().x + 22.0;
                let (br, _) = ui.allocate_exact_size(Vec2::new(bw, 27.0), Sense::hover());
                ui.painter().rect_filled(br, Rounding::same(13), if count > 0 { p.accent_soft } else { p.bg_hover_soft });
                ui.painter().text(br.center(), Align2::CENTER_CENTER, badge_txt, font, if count > 0 { p.accent_text } else { p.text_dim });

                if ui_kit::draw_action_button(ui, Some(Icon::Check), "全选", ui_kit::BtnKind::Ghost, !filtered_urls.is_empty()).clicked() {
                    act_sel_all = true;
                }
                if ui_kit::draw_action_button(ui, Some(Icon::X), "清空", ui_kit::BtnKind::Ghost, count > 0).clicked() {
                    act_clear_sel = true;
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Copy), &format!("复制选中 ({count})"), ui_kit::BtnKind::Secondary, count > 0).clicked() {
                    act_copy_sel = true;
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Star), &format!("收藏选中 ({count})"), ui_kit::BtnKind::Secondary, count > 0).clicked() {
                    act_save_sel = true;
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Copy), &format!("复制全部 ({})", filtered_urls.len()), ui_kit::BtnKind::Ghost, !filtered_urls.is_empty()).clicked() {
                    act_copy_all = true;
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Download), "导出 TXT", ui_kit::BtnKind::Ghost, !filtered_urls.is_empty()).clicked() {
                    act_export = true;
                }

                let dup_hidden: usize = filtered.iter().map(|v| v.duplicates.saturating_sub(1)).sum();
                if dup_hidden > 0 {
                    ui.label(RichText::new(format!("已合并 {} 条重复", dup_hidden)).size(11.5).color(p.text_dim));
                }
            });

            if act_sel_all {
                for v in &filtered {
                    self.magnet_selected.insert(v.item.url.clone());
                }
            }
            if act_clear_sel {
                self.magnet_selected.clear();
            }
            if act_copy_sel {
                self.copy_text(selected_urls.join("\n"), &format!("已复制 {count} 条磁力链接"));
            }
            if act_save_sel {
                let mut added = 0;
                for v in &filtered {
                    if self.magnet_selected.contains(&v.item.url)
                        && self.library.save_magnet(&d.code, &d.title, &v.item)
                    {
                        added += 1;
                    }
                }
                self.toast(format!("已收藏 {added} 条新磁力到资料库"));
            }
            if act_copy_all {
                let n = filtered_urls.len();
                self.copy_text(filtered_urls.join("\n"), &format!("已复制全部 {n} 条磁力链接"));
            }
            if act_export {
                actions.push(UiAction::ExportMagnetsTxt(filtered_urls.clone()));
            }
        });

        // 下载器未开启提示做成柔和蓝色提示条
        let downloader_on = self.cfg.download.enabled();
        let client_label = self.cfg.download.client_label().to_string();
        if !downloader_on {
            ui.add_space(6.0);
            Frame::new()
                .fill(ui_kit::rgba_alpha(p.blue, 20))
                .stroke(Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.blue, 60)))
                .corner_radius(Rounding::same(9))
                .inner_margin(Margin::symmetric(12, 7))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui_kit::icon_widget(ui, Icon::Info, 16.0, p.blue);
                        ui.label(
                            RichText::new("可复制磁链或双击调用系统 BT。要直接发送到 qBittorrent 或 aria2，请先配置下载器。")
                                .size(12.0)
                                .color(p.text),
                        );
                        if ui_kit::draw_action_button(ui, Some(Icon::Settings), "下载器设置", ui_kit::BtnKind::Ghost, true).clicked() {
                            self.open_settings_at(SettingsTarget::Downloader);
                        }
                    });
                });
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("按 infohash 去重 · 质量评分综合 分辨率 / 中字 / 编码 / HDR / 体积 · 双击整行调起系统 BT")
                    .size(11.5)
                    .color(p.text_faint),
            );
        });
        ui.add_space(6.0);

        let filtered = self.filtered_magnets();
        if filtered.is_empty() {
            ui_kit::empty_state(
                ui,
                Icon::Magnet,
                if d.magnets.is_empty() {
                    "暂无公开磁力链接"
                } else {
                    "没有匹配的磁力"
                },
                if d.magnets.is_empty() {
                    "本影片暂无公开磁力链接（或需要登录 / VIP 账号查看）。"
                } else {
                    "可尝试清空筛选关键字，或关闭「仅高清」「仅中字」筛选条件。"
                },
                None,
            );
            return;
        }

        let downloaded = self
            .index
            .as_ref()
            .map(|i| i.downloaded_keys())
            .unwrap_or_default();

        let mut toggle_sel: Option<(String, bool)> = None;
        let mut do_copy: Option<(String, String)> = None;
        let mut do_open: Option<String> = None;
        let mut do_save: Option<MagnetItem> = None;
        let mut do_inspect: Option<String> = None;
        let mut do_send: Option<(String, String)> = None;

        for (idx, v) in filtered.iter().enumerate() {
            let m = &v.item;
            let selected = self.magnet_selected.contains(&m.url);
            let grade = v.quality.grade();
            let grade_color = match grade {
                "S" => p.accent,
                "A" => p.green,
                "B" => p.blue,
                _ => p.text_dim,
            };
            let bg = if selected {
                p.accent_soft
            } else if idx % 2 == 0 {
                p.card
            } else {
                p.bg_chrome
            };
            let stroke = if selected {
                Stroke::new(1.2_f32, p.accent)
            } else {
                Stroke::new(1.0_f32, p.border)
            };
            let is_downloaded = downloaded.contains(&v.key);
            let sending = self.magnet_sending.contains(&v.key);
            let mut mid_dbl_open = false;

            Frame::new()
                .fill(bg)
                .stroke(stroke)
                .corner_radius(Rounding::same(10))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    let row_avail = ui.available_width();
                    // 右列宽度：固定 262px（2x2 按钮网格），左列固定 136px，中间自适应剩余宽度
                    let left_w = 136.0_f32;
                    let right_w = 262.0_f32.min((row_avail * 0.42).max(210.0));
                    let mid_w = (row_avail - left_w - right_w - 16.0).max(100.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;

                        // 左列：勾选框 + 质量等级徽章方块 + 体积大字
                        ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(left_w);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    let mut chk = selected;
                                    if ui.checkbox(&mut chk, "").changed() {
                                        toggle_sel = Some((m.url.clone(), chk));
                                    }
                                    let (gr, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                                    let gr_bg = match grade {
                                        "S" => p.accent,
                                        "A" => ui_kit::rgba_alpha(p.green, 36),
                                        "B" => ui_kit::rgba_alpha(p.blue, 36),
                                        _ => p.bg_hover_soft,
                                    };
                                    let gr_fg = match grade {
                                        "S" => p.on_accent,
                                        _ => grade_color,
                                    };
                                    ui.painter().rect_filled(gr, Rounding::same(7), gr_bg);
                                    ui.painter().text(gr.center(), Align2::CENTER_CENTER, grade, app_theme::bold_font(16.0), gr_fg);
                                    ui.interact(gr, Id::new(("magnet_grade", &m.url)), Sense::hover())
                                        .on_hover_text(format!(
                                            "质量评分 {}（{}）\n评分依据：{}",
                                            v.quality.score,
                                            grade,
                                            if v.quality.reasons.is_empty() { "无".to_string() } else { v.quality.reasons.join("，") }
                                        ));
                                    ui.label(RichText::new(format!("{}分", v.quality.score)).size(11.0).color(p.text_dim));
                                });
                                ui.add_space(4.0);
                                let size_str = m.size_label();
                                let size_lines = layout_text_lines(ui, &size_str, app_theme::bold_font(13.5), left_w - 4.0, 2);
                                let line_h = 18.0;
                                let (sr, _) = ui.allocate_exact_size(Vec2::new(left_w - 4.0, size_lines.len() as f32 * line_h), Sense::hover());
                                for (li, sline) in size_lines.iter().enumerate() {
                                    ui.painter().text(
                                        egui::pos2(sr.left(), sr.top() + li as f32 * line_h),
                                        Align2::LEFT_TOP,
                                        sline,
                                        app_theme::bold_font(13.5),
                                        p.text,
                                    );
                                }
                            });
                        });

                        ui.add_space(8.0);

                        // 中列：固定宽度子区域，避免文件名 wrap 挤压右侧按钮
                        ui.allocate_ui_with_layout(Vec2::new(mid_w, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(mid_w);
                            ui.vertical(|ui| {
                                ui.set_width(mid_w);
                                // 第一行：文件名（最多 2 行省略号）+ 紧跟属性小胶囊；双击文件名可直接调起磁力处理器
                                let name_lines = layout_text_lines(ui, &m.name, app_theme::bold_font(12.8), mid_w, 2);
                                for nl in &name_lines {
                                    if ui.add(egui::Label::new(RichText::new(nl).font(app_theme::bold_font(12.8)).color(p.text)).sense(egui::Sense::click()))
                                        .on_hover_text("双击文件名可直接调起系统磁力下载")
                                        .double_clicked()
                                    {
                                        mid_dbl_open = true;
                                    }
                                }
                                // 属性标签 + 已下载 + 合并标记小徽章（紧凑小胶囊绘制，不占太多行高）
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                                    for tag in m.tags.iter().take(6) {
                                        let col = if tag.contains("高清") { p.blue } else { p.green };
                                        draw_mini_pill(ui, tag, col);
                                    }
                                    if is_downloaded {
                                        draw_mini_pill(ui, "✓ 已下载", p.green);
                                    }
                                    if v.duplicates > 1 {
                                        draw_mini_pill(ui, &format!("×{} 已合并", v.duplicates), p.text_dim);
                                    }
                                });
                                // 第二行：质量摘要 + 文件数 + 日期
                                let meta_str = format!(
                                    "{}  ·  文件数 {}  ·  {}",
                                    v.quality.summary(),
                                    if m.files > 0 { m.files.to_string() } else { "-".into() },
                                    m.date
                                );
                                let meta_lines = layout_text_lines(ui, &meta_str, egui::FontId::proportional(11.5), mid_w, 1);
                                ui.label(RichText::new(meta_lines.first().cloned().unwrap_or_default()).size(11.5).color(grade_color));
                            });
                        });

                        ui.add_space(8.0);

                        // 右列：2x2 整齐按钮网格
                        ui.allocate_ui_with_layout(Vec2::new(right_w, 420.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(right_w);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if downloader_on {
                                        if ui_kit::draw_action_button(
                                            ui,
                                            Some(Icon::Download),
                                            if sending { "发送中…" } else { "发送下载" },
                                            ui_kit::BtnKind::Primary,
                                            !sending,
                                        )
                                        .on_hover_text(format!("发送到 {client_label}"))
                                        .clicked()
                                        {
                                            do_send = Some((m.url.clone(), m.name.clone()));
                                        }
                                    } else {
                                        if ui_kit::draw_action_button(ui, Some(Icon::Magnet), "磁力下载", ui_kit::BtnKind::Primary, true)
                                            .on_hover_text("调起系统默认磁力链接处理器（也可双击本行）")
                                            .clicked()
                                        {
                                            do_open = Some(m.url.clone());
                                        }
                                    }
                                    if ui_kit::draw_action_button(ui, Some(Icon::Copy), "复制", ui_kit::BtnKind::Secondary, true).clicked() {
                                        do_copy = Some((m.url.clone(), m.name.clone()));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if ui_kit::draw_action_button(ui, Some(Icon::Star), "收藏", ui_kit::BtnKind::Secondary, true).clicked() {
                                        do_save = Some(m.clone());
                                    }
                                    if ui_kit::draw_action_button(ui, Some(Icon::Search), "在线验车", ui_kit::BtnKind::Ghost, true)
                                        .on_hover_text("通过 WhatsLink 查询种子真实总大小、文件数与内容截图，防止下错假种（双击本行仍可直接打开磁力）")
                                        .clicked()
                                    {
                                        do_inspect = Some(m.url.clone());
                                    }
                                });
                            });
                        });
                    });
                });
            // 不再对整行后置 interact(Sense::click())（会重新置顶整行热区并吞掉行内所有子按钮的单击）；
            // 双击改为绑定在中间文件名 Label 自身的 Response::double_clicked() 上，按钮区完全不受影响。
            if mid_dbl_open {
                do_open = Some(m.url.clone());
            }
            ui.add_space(6.0);
        }

        if let Some((url, chk)) = toggle_sel {
            if chk {
                self.magnet_selected.insert(url);
            } else {
                self.magnet_selected.remove(&url);
            }
        }
        if let Some((u, name)) = do_copy {
            self.copy_text(u, &format!("已复制磁力：{}", truncate_chars(&name, 40)));
        }
        if let Some(u) = do_open {
            let _ = open::that(&u);
            self.toast("已调起系统磁力链接处理器");
        }
        if let Some(m) = do_save {
            if self.library.save_magnet(&d.code, &d.title, &m) {
                self.toast("已加入「磁力收藏」");
            } else {
                self.toast("该磁力已在收藏列表中");
            }
        }
        if let Some((u, _name)) = do_send {
            self.send_to_downloader(&u, &d.code, &d.title);
        }
        if let Some(u) = do_inspect {
            self.open_magnet_inspect(&u);
        }
    }

    pub(in crate::ui) fn draw_reviews_tab(&mut self, ui: &mut Ui, d: &MovieDetail) {
        let p = ui_kit::pal();
        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("短评列表（已加载 {} 条）", self.reviews.len()))
                        .font(app_theme::bold_font(15.0))
                        .color(p.accent_text),
                );
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Refresh),
                    "刷新短评",
                    ui_kit::BtnKind::Secondary,
                    !self.reviews_loading,
                )
                .clicked()
                {
                    let first_url = if d.reviews_url.is_empty() {
                        format!("{}/reviews/lastest", d.url.trim_end_matches('/'))
                    } else {
                        d.reviews_url.clone()
                    };
                    self.request_reviews(d.url.clone(), first_url, false);
                }
                ui.checkbox(&mut self.review_only_with_magnet, "只看带附加磁链的评论");
                if self.reviews_loading {
                    ui.spinner();
                }
            });
            let review_src_tip = if self
                .reviews
                .iter()
                .any(|r| r.like_url.is_empty() && r.watched_count > 0)
            {
                "数据源：App API（完整用户名 · 免登录）"
            } else {
                "提示：JavDB 网页短评需登录 Cookie 查看"
            };
            ui.label(RichText::new(review_src_tip).size(11.5).color(p.green));
        });
        ui.add_space(8.0);

        if let Some(err) = self.reviews_error.clone() {
            if self.reviews.is_empty() {
                Frame::new()
                    .fill(ui_kit::rgba_alpha(p.red, 24))
                    .stroke(Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.red, 80)))
                    .corner_radius(Rounding::same(10))
                    .inner_margin(Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("短评加载失败")
                                .font(app_theme::bold_font(14.0))
                                .color(p.red),
                        );
                        ui.label(RichText::new(&err).color(p.text));
                        ui.add_space(6.0);
                        let mut r_retry = false;
                        let mut r_cookie = false;
                        ui.horizontal(|ui| {
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Refresh),
                                "重试",
                                ui_kit::BtnKind::Primary,
                                true,
                            )
                            .clicked()
                            {
                                r_retry = true;
                            }
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Settings),
                                "去设置 Cookie",
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                r_cookie = true;
                            }
                        });
                        if r_retry {
                            let first_url = if d.reviews_url.is_empty() {
                                format!("{}/reviews/lastest", d.url.trim_end_matches('/'))
                            } else {
                                d.reviews_url.clone()
                            };
                            self.request_reviews(d.url.clone(), first_url, false);
                        }
                        if r_cookie {
                            self.open_settings_at(SettingsTarget::Cookie);
                        }
                    });
                ui.add_space(10.0);
            } else {
                ui.label(RichText::new(format!("部分评论加载提示：{err}")).color(p.accent_text));
            }
        }

        if let Some(notice) = self.reviews_notice.clone() {
            ui_kit::card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new(notice).color(p.accent_text));
                if self.cfg.cookie_plain().is_empty() {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Settings),
                        "去填入 Cookie 登录态",
                        ui_kit::BtnKind::Primary,
                        true,
                    )
                    .clicked()
                    {
                        self.open_settings_at(SettingsTarget::Cookie);
                    }
                }
            });
            return;
        }

        let items: Vec<ReviewItem> = self
            .reviews
            .iter()
            .filter(|r| !self.review_only_with_magnet || !r.magnets.is_empty())
            .cloned()
            .collect();

        if items.is_empty() && !self.reviews_loading {
            ui_kit::empty_state(
                ui,
                Icon::Users,
                "暂无短评",
                if self.reviews.is_empty() {
                    "如果该影片刚发布，通常还没有人写短评。"
                } else {
                    "当前筛选条件下没有含附加磁链的短评。"
                },
                None,
            );
        }

        let logged_in = !self.cfg.cookie_plain().is_empty();
        let mut pending_like: Option<String> = None;
        let mut pending_card: Option<ReviewItem> = None;
        let mut pending_copy_mag: Option<(String, bool)> = None;

        for r in &items {
            ui_kit::card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                // 头部：头像圆 + 作者 + 星级 + 状态/日期（并排）
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (av, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                    ui.painter().circle_filled(av.center(), 17.0, p.accent_soft);
                    ui.painter().circle_stroke(
                        av.center(),
                        17.0,
                        Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.accent, 70)),
                    );
                    let initial = r.author.chars().next().unwrap_or('友').to_string();
                    ui.painter().text(
                        av.center(),
                        Align2::CENTER_CENTER,
                        initial,
                        app_theme::bold_font(14.0),
                        p.accent_text,
                    );

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        if !r.author.is_empty() {
                            ui.label(
                                RichText::new(&r.author)
                                    .font(app_theme::bold_font(13.5))
                                    .color(p.text),
                            );
                        }
                        // 画矢量小星星评分
                        if r.score > 0 {
                            let (sr, _) = ui.allocate_exact_size(
                                Vec2::new(r.score.min(5) as f32 * 16.0 + 4.0, 20.0),
                                Sense::hover(),
                            );
                            for si in 0..r.score.min(5) {
                                ui_kit::draw_icon(
                                    ui.painter(),
                                    egui::pos2(sr.left() + 8.0 + si as f32 * 16.0, sr.center().y),
                                    13.0,
                                    Icon::StarFill,
                                    p.accent,
                                );
                            }
                        }
                        if !r.status_title.is_empty() {
                            draw_mini_pill(ui, &r.status_title, p.blue);
                        }
                        if r.watched_count > 0 {
                            ui.label(
                                RichText::new(format!("累计看过{}部", r.watched_count))
                                    .size(11.0)
                                    .color(p.text_dim),
                            );
                        }
                        if !r.date.is_empty() {
                            ui.label(RichText::new(&r.date).size(11.5).color(p.text_faint));
                        }
                    });
                });
                ui.add_space(6.0);

                if !r.content.is_empty() {
                    ui.label(
                        RichText::new(&r.content)
                            .size(13.5)
                            .color(p.text)
                            .line_height(Some(20.0)),
                    );
                }

                if !r.magnets.is_empty() {
                    ui.add_space(6.0);
                    let mut copy_idx: Option<(String, bool)> = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                        for (mi, mag) in r.magnets.iter().enumerate() {
                            let is_ed2k = mag.starts_with("ed2k:");
                            let btn_label = if is_ed2k {
                                format!("复制附带 ED2K #{}", mi + 1)
                            } else {
                                format!("复制附带磁链 #{}", mi + 1)
                            };
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Magnet),
                                &btn_label,
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .on_hover_text(truncate_chars(mag, 100))
                            .clicked()
                            {
                                copy_idx = Some((mag.clone(), is_ed2k));
                            }
                        }
                    });
                    if let Some(cm) = copy_idx {
                        pending_copy_mag = Some(cm);
                    }
                }

                ui.add_space(4.0);
                ui_kit::right_action_row(ui, |ui| {
                    let already_liked = self.liked_local.contains(&r.like_url);
                    let like_label = if already_liked {
                        format!("已赞 ({})", r.likes)
                    } else {
                        format!("赞 ({})", r.likes)
                    };
                    let can_like = !self.review_action_busy && !r.like_url.is_empty() && logged_in;
                    if ui_kit::draw_action_button(
                        ui,
                        Some(if already_liked {
                            Icon::HeartFill
                        } else {
                            Icon::Heart
                        }),
                        &like_label,
                        if already_liked {
                            ui_kit::BtnKind::Success
                        } else {
                            ui_kit::BtnKind::Ghost
                        },
                        can_like,
                    )
                    .on_hover_text(if r.like_url.is_empty() {
                        "此条短评未提供点赞入口"
                    } else if !logged_in {
                        "需要先在设置中配置 Cookie"
                    } else {
                        "给这条短评点赞"
                    })
                    .clicked()
                    {
                        pending_like = Some(r.like_url.clone());
                    }
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Sparkles),
                        "生成分享卡片",
                        ui_kit::BtnKind::Ghost,
                        true,
                    )
                    .clicked()
                    {
                        pending_card = Some(r.clone());
                    }
                });
            });
            ui.add_space(8.0);
        }

        if let Some((mag, is_ed2k)) = pending_copy_mag {
            self.copy_text(
                mag,
                if is_ed2k {
                    "已复制短评附带的 ED2K 链接"
                } else {
                    "已复制短评里附带的磁力链接"
                },
            );
        }
        if let Some(rc) = pending_card {
            self.open_review_card(rc);
        }
        if let Some(like_url) = pending_like {
            self.review_action_busy = true;
            let _ = self.cmd_tx.send(WorkerCmd::LikeReview {
                base_url: self.cfg.base_url.clone(),
                like_url,
                detail_url: d.url.clone(),
                csrf: d.csrf_token.clone(),
                cookie: self.cfg.cookie_plain(),
                proxy: self.cfg.proxy.clone(),
                tunnel: self.cfg.tunnel.clone(),
            });
        }

        ui.horizontal(|ui| {
            if self.reviews_next_url.is_some() {
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::ArrowRight),
                    "加载下一页短评",
                    ui_kit::BtnKind::Secondary,
                    !self.reviews_loading,
                )
                .clicked()
                {
                    if let Some(next) = self.reviews_next_url.clone() {
                        self.request_reviews(d.url.clone(), next, true);
                    }
                }
            }
            if self.reviews_loading && !self.reviews.is_empty() {
                ui.spinner();
            }
        });

        if logged_in {
            ui.add_space(14.0);
            ui_kit::section_card(
                ui,
                Icon::Users,
                "发表我的短评",
                "提交后自动标记为「看过」",
                |_ui| {},
                |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("我的评分：").size(12.5).color(p.text_dim));
                        for s in 1..=5u32 {
                            let sel = self.new_review_score == s;
                            let label = format!("{s} 星");
                            if ui_kit::chip(ui, &label, sel).clicked() {
                                self.new_review_score = s;
                            }
                        }
                    });
                    ui.add_space(6.0);
                    ui.add(
                        TextEdit::multiline(&mut self.new_review_content)
                            .desired_width(ui.available_width().min(760.0))
                            .desired_rows(3)
                            .hint_text("写下观影心得（内容可留空，请遵守社区短评规则）…"),
                    );
                    ui.add_space(8.0);
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Check),
                        "提交短评",
                        ui_kit::BtnKind::Primary,
                        !self.review_action_busy,
                    )
                    .clicked()
                    {
                        self.review_action_busy = true;
                        let _ = self.cmd_tx.send(WorkerCmd::SubmitUserReview {
                            base_url: self.cfg.base_url.clone(),
                            detail_url: d.url.clone(),
                            csrf: d.csrf_token.clone(),
                            score: self.new_review_score,
                            content: self.new_review_content.clone(),
                            cookie: self.cfg.cookie_plain(),
                            proxy: self.cfg.proxy.clone(),
                            tunnel: self.cfg.tunnel.clone(),
                        });
                    }
                },
            );
        }
    }

    pub(in crate::ui) fn draw_related_tab(
        &mut self,
        ui: &mut Ui,
        d: &MovieDetail,
        actions: &mut Vec<UiAction>,
    ) {
        let p = ui_kit::pal();
        if !self.related_lists.is_empty() {
            ui_kit::section_card(
                ui,
                Icon::List,
                &format!("收录本片的公开云端清单（{}）", self.related_lists.len()),
                "点击片单名称即可在客户端内浏览该清单收录的全部影片",
                |_ui| {},
                |ui| {
                    let mut nav_list: Option<(String, String)> = None;
                    for l in self.related_lists.clone() {
                        Frame::new()
                            .fill(p.card)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(Rounding::same(9))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui_kit::icon_widget(ui, Icon::Folder, 16.0, p.accent_text);
                                    if ui
                                        .add(
                                            Button::new(
                                                RichText::new(&l.name)
                                                    .font(app_theme::bold_font(13.0))
                                                    .color(p.text),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text("在客户端内打开该清单")
                                        .clicked()
                                    {
                                        nav_list =
                                            Some((l.name.clone(), format!("/lists/{}", l.id)));
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "{} 部影片 · {} 次浏览 · {} 人收藏",
                                            l.movies_count, l.views_count, l.collections_count
                                        ))
                                        .size(11.5)
                                        .color(p.text_dim),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui_kit::draw_action_button(
                                            ui,
                                            Some(Icon::ChevronRight),
                                            "浏览清单",
                                            ui_kit::BtnKind::Ghost,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            nav_list =
                                                Some((l.name.clone(), format!("/lists/{}", l.id)));
                                        }
                                    });
                                });
                            });
                        ui.add_space(5.0);
                    }
                    if let Some((name, href)) = nav_list {
                        self.navigate(
                            PageTarget::Url {
                                title: format!("清单：{}", name),
                                href,
                            },
                            true,
                        );
                    }
                },
            );
            ui.add_space(10.0);
        }
        if d.related_groups.is_empty() && self.related_lists.is_empty() {
            ui_kit::empty_state(
                ui,
                Icon::Film,
                "暂无相关推荐数据",
                "相关推荐会在联网获取详情后自动展示。",
                None,
            );
            return;
        }
        for g in &d.related_groups {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui_kit::icon_widget(ui, Icon::Sparkles, 17.0, p.accent_text);
                ui.label(
                    RichText::new(format!("{}（{}）", g.title, g.items.len()))
                        .font(app_theme::bold_font(15.5))
                        .color(p.accent_text),
                );
            });
            ui.add_space(8.0);
            self.draw_movie_grid_inner(ui, &g.items, actions);
            ui.add_space(10.0);
        }
    }

    pub(in crate::ui) fn draw_link_row(
        &mut self,
        ui: &mut Ui,
        label: &str,
        links: &[LinkItem],
        actions: &mut Vec<UiAction>,
    ) {
        if links.is_empty() {
            return;
        }
        let p = ui_kit::pal();
        let mut open_link: Option<String> = None;
        let mut to_subscribe: Option<(SubKind, String, String)> = None;
        let kind = match label {
            "演员" => Some(SubKind::Actor),
            "系列" => Some(SubKind::Series),
            "片商" => Some(SubKind::Maker),
            _ => None,
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // 左侧固定宽度标签，保证各元数据行左对齐
            let (lr, _) = ui.allocate_exact_size(Vec2::new(52.0, 22.0), Sense::hover());
            ui.painter().text(
                egui::pos2(lr.left(), lr.center().y - 7.5),
                Align2::LEFT_TOP,
                label,
                egui::FontId::proportional(12.5),
                p.text_dim,
            );
            let link_area_w = ui.available_width().max(80.0);
            ui.allocate_ui_with_layout(
                Vec2::new(link_area_w, 22.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(link_area_w);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(3.0, 4.0);
                        for l in links {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new(&l.name).size(12.5).color(p.accent_text),
                                    )
                                    .frame(false)
                                    .corner_radius(Rounding::same(5)),
                                )
                                .on_hover_text("点击在客户端内查看相关作品")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                open_link = Some(l.url.clone());
                            }
                            if let Some(k) = &kind {
                                // 紧凑「+」订阅小按钮
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new("+").size(13.0).strong().color(p.green),
                                        )
                                        .fill(ui_kit::rgba_alpha(p.green, 24))
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            ui_kit::rgba_alpha(p.green, 60),
                                        ))
                                        .corner_radius(Rounding::same(6))
                                        .min_size(Vec2::new(22.0, 22.0)),
                                    )
                                    .on_hover_text(format!(
                                        "订阅{}「{}」的新片（新片出现时提醒）",
                                        k.label(),
                                        l.name
                                    ))
                                    .clicked()
                                {
                                    to_subscribe = Some((k.clone(), l.name.clone(), l.url.clone()));
                                }
                            }
                            ui.add_space(4.0);
                        }
                    });
                },
            );
        });
        if let Some(url) = open_link {
            actions.push(UiAction::OpenTagFilter(url));
        }
        if let Some((k, name, href)) = to_subscribe {
            self.add_subscription(k, name, href);
        }
    }
}

// ---------------- 详情页文件内辅助函数 ----------------

fn draw_detail_skeleton(ui: &mut Ui) {
    let p = ui_kit::pal();
    let t = (ui.input(|i| i.time) as f32 * 2.4).sin() * 0.5 + 0.5;
    let shimmer = ui_kit::lerp_color(p.bg_hover_soft, p.card_active, t);
    ui.add_space(6.0);
    Frame::new()
        .fill(p.bg_chrome)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(Rounding::same(16))
        .inner_margin(Margin::symmetric(22, 22))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (cr, _) = ui.allocate_exact_size(Vec2::new(330.0, 224.0), Sense::hover());
                ui.painter().rect_filled(cr, Rounding::same(10), shimmer);
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    for (w, h) in [
                        (240.0_f32, 30.0_f32),
                        (420.0, 18.0),
                        (330.0, 14.0),
                        (520.0, 16.0),
                        (480.0, 16.0),
                        (560.0, 34.0),
                    ] {
                        let (r, _) = ui.allocate_exact_size(
                            Vec2::new(w.min(ui.available_width()), h),
                            Sense::hover(),
                        );
                        ui.painter().rect_filled(r, Rounding::same(6), shimmer);
                        ui.add_space(10.0);
                    }
                });
            });
        });
    ui.add_space(18.0);
    ui_kit::skeleton_grid(ui, 4);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(90));
}

fn draw_score_badge(ui: &mut Ui, score: Option<f32>, score_text: &str) {
    let Some(sc) = score else { return };
    let p = ui_kit::pal();
    let txt = format!("{:.2} / 5", sc);
    let font = app_theme::bold_font(18.0);
    let tw = ui
        .painter()
        .layout_no_wrap(txt.clone(), font.clone(), p.accent_text)
        .size()
        .x;
    let w = tw + 54.0;
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 38.0), Sense::hover());
    ui.painter()
        .rect_filled(r, Rounding::same(10), p.accent_soft);
    ui.painter().rect_stroke(
        r,
        Rounding::same(10),
        Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.accent, 90)),
        egui::StrokeKind::Inside,
    );
    ui_kit::draw_icon(
        ui.painter(),
        egui::pos2(r.left() + 19.0, r.center().y),
        18.0,
        Icon::StarFill,
        p.accent,
    );
    ui.painter().text(
        egui::pos2(r.left() + 33.0, r.center().y),
        Align2::LEFT_CENTER,
        txt,
        font,
        p.accent_text,
    );
    let tip = if score_text.is_empty() {
        "JavDB 用户综合评分".to_string()
    } else {
        format!("JavDB 用户综合评分\n{score_text}")
    };
    let _ = score_text;
    ui.interact(r, Id::new("detail_score_badge"), Sense::hover())
        .on_hover_text(tip);
}

fn draw_kv_item(ui: &mut Ui, label: &str, value: &str) {
    let p = ui_kit::pal();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new(label).size(12.5).color(p.text_dim));
        ui.label(
            RichText::new(value)
                .size(13.0)
                .font(app_theme::bold_font(12.5))
                .color(p.text),
        );
    });
}

fn draw_mini_pill(ui: &mut Ui, text: &str, color: Color32) {
    let font = egui::FontId::proportional(11.0);
    let tw = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), color)
        .size()
        .x;
    let (r, _) = ui.allocate_exact_size(Vec2::new(tw + 12.0, 20.0), Sense::hover());
    ui.painter()
        .rect_filled(r, Rounding::same(5), ui_kit::rgba_alpha(color, 26));
    ui.painter().text(
        egui::pos2(r.left() + 6.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        color,
    );
}

fn draw_detail_tab_bar(ui: &mut Ui, app: &mut crate::ui::JavDbApp, d: &MovieDetail) {
    let p = ui_kit::pal();
    let review_count_str = if d.review_count.is_empty() {
        app.reviews.len().to_string()
    } else {
        d.review_count.clone()
    };
    let related_count: usize = d.related_groups.iter().map(|g| g.items.len()).sum();
    let tabs = [
        (
            DetailTab::Magnets,
            Icon::Magnet,
            format!("磁力链接 ({})", d.magnets.len()),
        ),
        (
            DetailTab::Reviews,
            Icon::Users,
            format!("短评·评论 ({review_count_str})"),
        ),
        (
            DetailTab::Samples,
            Icon::Image,
            format!("预览截图 ({})", d.samples.len()),
        ),
        (
            DetailTab::Related,
            Icon::Sparkles,
            format!("相关推荐 ({related_count})"),
        ),
    ];
    let mut picked: Option<DetailTab> = None;
    let bar_top = ui.cursor().min.y;
    let mut max_right = ui.cursor().min.x;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 22.0;
        for (tab, icon, label) in tabs {
            let selected = app.detail_tab == tab;
            let font = if selected {
                app_theme::bold_font(14.0)
            } else {
                egui::FontId::proportional(14.0)
            };
            let fg = if selected { p.accent_text } else { p.text_dim };
            let galley = ui.painter().layout_no_wrap(label, font, fg);
            let w = galley.size().x + 32.0;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 42.0), Sense::click());
            let hov = resp.hovered();
            let draw_fg = if selected {
                p.accent_text
            } else if hov {
                p.text
            } else {
                p.text_dim
            };
            let draw_icon_col = draw_fg;
            ui_kit::draw_icon(
                ui.painter(),
                egui::pos2(rect.left() + 10.0, rect.center().y),
                16.0,
                icon,
                draw_icon_col,
            );
            ui.painter().galley(
                egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y * 0.5),
                galley,
                draw_fg,
            );
            if selected {
                let line = egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 4.0, rect.bottom() - 3.0),
                    egui::pos2(rect.right() - 4.0, rect.bottom()),
                );
                ui.painter().rect_filled(line, Rounding::same(2), p.accent);
            } else if hov {
                let line = egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 8.0, rect.bottom() - 2.0),
                    egui::pos2(rect.right() - 8.0, rect.bottom()),
                );
                ui.painter()
                    .rect_filled(line, Rounding::same(1), p.border_light);
            }
            if hov {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                picked = Some(tab);
            }
            max_right = rect.right();
        }
    });
    // 底部分隔线贯穿整个宽度
    let line_rect = egui::Rect::from_min_max(
        egui::pos2(ui.clip_rect().left(), bar_top + 41.0),
        egui::pos2(ui.clip_rect().right(), bar_top + 42.0),
    );
    ui.painter()
        .rect_filled(line_rect, Rounding::ZERO, p.border);
    let _ = max_right;
    if let Some(tab) = picked {
        app.detail_tab = tab;
    }
}

fn draw_samples_tab(
    ui: &mut Ui,
    app: &mut crate::ui::JavDbApp,
    d: &MovieDetail,
    actions: &mut Vec<UiAction>,
) {
    let p = ui_kit::pal();
    if d.samples.is_empty() {
        ui_kit::empty_state(
            ui,
            Icon::Image,
            "暂无预览截图",
            "本影片暂未提供公开预览截图。",
            None,
        );
        return;
    }
    ui.horizontal(|ui| {
        ui_kit::icon_widget(ui, Icon::Image, 18.0, p.accent_text);
        ui.label(
            RichText::new(format!("预览截图（共 {} 张）", d.samples.len()))
                .font(app_theme::bold_font(15.5))
                .color(p.accent_text),
        );
        ui.label(
            RichText::new("点击任意截图查看原图")
                .size(11.5)
                .color(p.text_dim),
        );
    });
    ui.add_space(10.0);

    // 多行响应式缩略图网格：按可用宽度自适应每行 3~5 张，精确列宽不溢出
    let avail = (ui.available_width() - 18.0).max(300.0);
    let cols = ((avail / 240.0).floor() as usize).clamp(3, 5);
    let gap = 12.0;
    let thumb_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(140.0);
    let thumb_h = thumb_w * 9.0 / 16.0;
    for (row, samples) in d.samples.chunks(cols).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (c, sample) in samples.iter().enumerate() {
                let idx = row * cols + c;
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(thumb_w, thumb_h), Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let thumb = d.sample_thumbs.get(idx).map(String::as_str).unwrap_or("");
                ui.painter()
                    .rect_filled(rect, Rounding::same(8), p.bg_input);
                if let Some((tex, _, _)) = app.images.request_with_fallback(
                    &app.ctx,
                    &app.cmd_tx,
                    sample,
                    thumb,
                    &app.cfg.proxy,
                    &app.cfg.base_url,
                ) {
                    ui_kit::paint_image_fit(ui, rect, &tex, 8);
                } else {
                    ui_kit::draw_icon(ui.painter(), rect.center(), 22.0, Icon::Image, p.text_faint);
                }
                let failed = matches!(app.images.entries.get(sample), Some(ImgState::Failed(_)));
                if failed {
                    let status =
                        if matches!(app.images.entries.get(thumb), Some(ImgState::Ready { .. })) {
                            "缩略图"
                        } else if matches!(app.images.entries.get(thumb), Some(ImgState::Loading)) {
                            "正在加载缩略图"
                        } else {
                            "加载失败"
                        };
                    ui_kit::badge(
                        ui.painter(),
                        rect.min + Vec2::splat(6.0),
                        status,
                        Color32::WHITE,
                        Color32::from_black_alpha(202),
                    );
                }
                let border_c = if resp.hovered() { p.accent } else { p.border };
                let sw = if resp.hovered() { 1.6_f32 } else { 1.0_f32 };
                ui.painter().rect_stroke(
                    rect,
                    Rounding::same(8),
                    Stroke::new(sw, border_c),
                    egui::StrokeKind::Inside,
                );
                draw_thumb_index(ui.painter(), rect, idx + 1);
                if resp.clicked() {
                    actions.push(UiAction::OpenPreview(idx));
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                resp.on_hover_text(if failed {
                    "原图加载失败，打开预览后可重试".to_string()
                } else {
                    format!("点击查看第 {} 张原图", idx + 1)
                });
            }
        });
        ui.add_space(gap);
    }
}

fn draw_thumb_index(painter: &egui::Painter, rect: egui::Rect, idx: usize) {
    let txt = format!("#{idx}");
    let font = egui::FontId::proportional(10.5);
    let tw = painter
        .layout_no_wrap(txt.clone(), font.clone(), Color32::WHITE)
        .size()
        .x
        + 12.0;
    let pr = egui::Rect::from_min_size(
        egui::pos2(rect.right() - tw - 6.0, rect.bottom() - 22.0),
        Vec2::new(tw, 17.0),
    );
    painter.rect_filled(
        pr,
        Rounding::same(4),
        Color32::from_rgba_unmultiplied(0, 0, 0, 170),
    );
    painter.text(
        pr.center(),
        Align2::CENTER_CENTER,
        txt,
        font,
        Color32::from_rgb(235, 238, 245),
    );
}
