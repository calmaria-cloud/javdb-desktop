//! 从 ui.rs 拆出的 `hub` 视图实现（同一 impl 块拆分，可访问 JavDbApp 私有字段）。
#![allow(clippy::all, dead_code, unused_variables, unused_mut)]

use super::super::*;

/// 通用列表/条目卡片容器：圆角 10，12x10 内边距；highlighted 时使用强调柔底与描边。
fn row_card_frame(highlighted: bool) -> Frame {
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

/// 紧凑状态小胶囊（布局内联版本）。
fn inline_badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(Rounding::same(6))
        .inner_margin(Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(fg));
        });
}

/// 统一的错误提示卡。
fn error_banner(ui: &mut Ui, err: &str) {
    let p = ui_kit::pal();
    Frame::new()
        .fill(ui_kit::rgba_alpha(p.red, 20))
        .stroke(Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.red, 80)))
        .corner_radius(Rounding::same(10))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui_kit::icon_widget(ui, Icon::Info, 16.0, p.red);
                ui.label(RichText::new(err).size(12.5).color(p.red));
            });
        });
    ui.add_space(8.0);
}

/// 分区小标题（矢量图标 + 粗体文字）。
fn section_heading(ui: &mut Ui, icon: Icon, title: &str) {
    let p = ui_kit::pal();
    ui.horizontal(|ui| {
        ui_kit::icon_widget(ui, icon, 16.0, p.accent_text);
        ui.label(
            RichText::new(title)
                .font(crate::theme::bold_font(14.5))
                .color(p.text),
        );
    });
}

impl crate::ui::JavDbApp {
    pub(in crate::ui) fn draw_app_hub(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        let (cur_tab_title, cur_tab_desc) = match self.app_hub_tab {
            AppHubTab::Advanced => ("进阶搜索", "按标签多选、关键词、字幕与播放条件组合筛选影片"),
            AppHubTab::Lucky => ("幸运随机", "不知道看什么？从 App 幸运池随机抽取一部影片"),
            AppHubTab::ReviewsFeed => (
                "短评发现 / 热评榜",
                "浏览社区精选短评与热门点评，一键复制附带磁链",
            ),
            AppHubTab::Rankings => ("App 排行", "影片榜、热播榜与 TOP250 多维榜单"),
            AppHubTab::Notifications => ("App 通知", "官方 App 消息通知与系统提醒"),
            AppHubTab::MagnetSearch => ("全站磁链搜索", "通过字幕组、番号或文件名特征检索全站磁链"),
            AppHubTab::Watched => ("看过记录", "本地播放超过 2 分钟自动记录的观影足迹"),
        };

        ui_kit::page_header(ui, Icon::Compass, "App 数据中心", cur_tab_desc, |ui| {
            if ui_kit::draw_action_button(
                ui,
                Some(Icon::Settings),
                "JWT 登录设置",
                ui_kit::BtnKind::Secondary,
                true,
            )
            .clicked()
            {
                self.open_settings_at(SettingsTarget::AppLogin);
            }
            if let Some(Ok(s)) = &self.app_jwt_status {
                inline_badge(ui, s, p.green, ui_kit::rgba_alpha(p.green, 26));
            } else if let Some(Err(e)) = &self.app_jwt_status {
                inline_badge(ui, e, p.accent_text, p.accent_soft);
            }
        });

        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let tabs = [
                    (AppHubTab::Advanced, "进阶搜索", Icon::Sliders),
                    (AppHubTab::Lucky, "幸运随机", Icon::Sparkles),
                    (AppHubTab::ReviewsFeed, "短评发现/热评榜", Icon::List),
                    (AppHubTab::Rankings, "App 排行", Icon::Trophy),
                    (AppHubTab::Notifications, "App 通知", Icon::Bell),
                    (AppHubTab::MagnetSearch, "全站磁链搜索", Icon::Magnet),
                    (AppHubTab::Watched, "看过记录", Icon::Check),
                ];
                for (t, label, ic) in tabs {
                    let sel = self.app_hub_tab == t;
                    if ui_kit::chip_with(ui, Some(ic), label, sel).clicked() && !sel {
                        self.open_app_hub_tab(t);
                    }
                }
            });
        });
        ui.add_space(10.0);

        section_heading(
            ui,
            Icon::Layers,
            if self.app_jwt_title.is_empty() {
                "App JWT 数据"
            } else {
                &self.app_jwt_title
            },
        );
        ui.add_space(6.0);

        if self.app_jwt_loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("正在通过 JD2 签名 + App JWT 请求…")
                        .size(12.0)
                        .color(p.text_dim),
                );
            });
        }
        if let Some(err) = &self.app_jwt_error {
            ui.add_space(4.0);
            error_banner(ui, err);
        }

        match self.app_hub_tab {
            AppHubTab::Advanced => {
                ui_kit::soft_card_frame().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .checkbox(
                                &mut self.adv_use_tag_panel,
                                "使用标签多选面板（App 原生 :t: 筛选格式）",
                            )
                            .changed()
                        {
                            self.adv_filter_by = self.adv_filter_tokens.clone();
                        }
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Refresh),
                            "加载标签目录",
                            ui_kit::BtnKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            let _ = self.cmd_tx.send(WorkerCmd::FetchTagCatalog {
                                proxy: self.cfg.proxy.clone(),
                                tunnel: self.cfg.tunnel.clone(),
                            });
                            self.toast("正在从公开演员档案提取标签目录…");
                        }
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Image),
                            "以图搜片",
                            ui_kit::BtnKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            self.show_image_search = true;
                        }
                    });
                    if self.adv_use_tag_panel {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("快捷过滤:").size(12.0).color(p.text_dim));
                            for (tok, l) in [("m", "含磁链"), ("c", "含字幕"), ("p", "可播放")]
                            {
                                let sel = self.adv_filter_tokens.split('|').any(|x| {
                                    x.trim() == tok || x.trim() == format!(":t:{tok}::::")
                                });
                                if ui_kit::chip(ui, l, sel).clicked() {
                                    if sel {
                                        self.adv_filter_tokens = self
                                            .adv_filter_tokens
                                            .split('|')
                                            .filter(|x| {
                                                let t = x.trim();
                                                !(t == tok || t == format!(":t:{tok}::::"))
                                            })
                                            .collect::<Vec<_>>()
                                            .join("|");
                                    } else {
                                        self.adv_filter_tokens =
                                            if self.adv_filter_tokens.trim().is_empty() {
                                                tok.to_string()
                                            } else {
                                                format!("{}|{}", self.adv_filter_tokens, tok)
                                            };
                                    }
                                }
                            }
                            if !self.selected_tags.is_empty() {
                                ui.separator();
                                inline_badge(
                                    ui,
                                    &format!("已选 {} 个标签", self.selected_tags.len()),
                                    p.accent_text,
                                    p.accent_soft,
                                );
                                if ui_kit::draw_action_button(
                                    ui,
                                    None,
                                    "清空已选标签",
                                    ui_kit::BtnKind::Ghost,
                                    true,
                                )
                                .clicked()
                                {
                                    self.selected_tags.clear();
                                }
                            }
                        });
                        if !self.tag_catalog.is_empty() {
                            ui.add_space(6.0);
                            Frame::new()
                                .fill(p.card)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(Rounding::same(8))
                                .inner_margin(Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    egui::ScrollArea::vertical()
                                        .max_height(120.0)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                for (id, name, _) in self.tag_catalog.clone() {
                                                    let sel = self.selected_tags.contains(&id);
                                                    if ui_kit::chip(
                                                        ui,
                                                        &format!("{}#{}", name, id),
                                                        sel,
                                                    )
                                                    .clicked()
                                                    {
                                                        if sel {
                                                            self.selected_tags.remove(&id);
                                                        } else {
                                                            self.selected_tags.insert(id);
                                                        }
                                                    }
                                                }
                                            });
                                        });
                                });
                        }
                        let mut toks: Vec<String> = self
                            .adv_filter_tokens
                            .split('|')
                            .map(|s| s.trim().to_string())
                            .filter(|s| {
                                s == "m"
                                    || s == "c"
                                    || s == "p"
                                    || s.starts_with(":t:m")
                                    || s.starts_with(":t:c")
                                    || s.starts_with(":t:p")
                            })
                            .collect();
                        let mut sorted_ids: Vec<&String> = self.selected_tags.iter().collect();
                        sorted_ids.sort();
                        for id in sorted_ids {
                            toks.push(id.clone());
                        }
                        self.adv_filter_by = crate::app_auth::build_filter_tokens(&toks.join("|"));
                    }
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("关键词:").size(12.0).color(p.text_dim));
                        let r = ui.add(
                            TextEdit::singleline(&mut self.adv_q)
                                .desired_width(200.0)
                                .hint_text("可空，配合筛选条件"),
                        );
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            self.adv_page = 1;
                            self.open_app_hub_tab(AppHubTab::Advanced);
                        }
                        ui.label(RichText::new("筛选:").size(12.0).color(p.text_dim));
                        ComboBox::from_id_salt("adv_filter")
                            .width(150.0)
                            .selected_text(match self.adv_filter_by.as_str() {
                                "" => "默认",
                                "m" => "含磁链",
                                "c" => "含中字",
                                "s" => "有码",
                                "u" => "无码",
                                "p" => "可播放",
                                _ => "自定义",
                            })
                            .show_ui(ui, |ui| {
                                for (v, l) in [
                                    ("", "默认"),
                                    ("m", "含磁链"),
                                    ("c", "含中字"),
                                    ("s", "有码"),
                                    ("u", "无码"),
                                    ("p", "可播放"),
                                ] {
                                    ui.selectable_value(&mut self.adv_filter_by, v.to_string(), l);
                                }
                            });
                        ui.label(RichText::new("排序:").size(12.0).color(p.text_dim));
                        ComboBox::from_id_salt("adv_sort")
                            .width(140.0)
                            .selected_text(match self.adv_sort_by.as_str() {
                                "score" => "评分最高",
                                "release_date" => "发行日期",
                                "created_at" => "最新入库",
                                "popular" => "人气",
                                _ => &self.adv_sort_by,
                            })
                            .show_ui(ui, |ui| {
                                for (v, l) in [
                                    ("score", "评分最高"),
                                    ("release_date", "发行日期"),
                                    ("created_at", "最新入库"),
                                    ("popular", "人气"),
                                ] {
                                    ui.selectable_value(&mut self.adv_sort_by, v.to_string(), l);
                                }
                            });
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Search),
                            "搜索",
                            ui_kit::BtnKind::Primary,
                            true,
                        )
                        .clicked()
                        {
                            self.adv_page = 1;
                            self.open_app_hub_tab(AppHubTab::Advanced);
                        }
                        ui.separator();
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronLeft),
                            "上一页",
                            ui_kit::BtnKind::Secondary,
                            self.adv_page > 1,
                        )
                        .clicked()
                        {
                            self.adv_page -= 1;
                            self.open_app_hub_tab(AppHubTab::Advanced);
                        }
                        ui.label(
                            RichText::new(format!("第 {} 页", self.adv_page))
                                .size(12.0)
                                .color(p.text_dim),
                        );
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronRight),
                            "下一页",
                            ui_kit::BtnKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            self.adv_page += 1;
                            self.open_app_hub_tab(AppHubTab::Advanced);
                        }
                    });
                });
                ui.add_space(10.0);
            }
            AppHubTab::Lucky => {
                ui.horizontal(|ui| {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::Sparkles),
                        "再抽一次（幸运随机）",
                        ui_kit::BtnKind::Primary,
                        true,
                    )
                    .clicked()
                    {
                        self.open_app_hub_tab(AppHubTab::Lucky);
                    }
                    ui.label(
                        RichText::new("从 App 幸运池随机抽取影片")
                            .size(11.5)
                            .color(p.text_dim),
                    );
                });
            }
            AppHubTab::ReviewsFeed => {
                ui_kit::soft_card_frame().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (k, l) in [("discover", "短评发现"), ("ranking", "热评榜")] {
                            if ui_kit::chip(ui, l, self.review_feed_kind == k).clicked()
                                && self.review_feed_kind != k
                            {
                                self.review_feed_kind = k.to_string();
                                self.review_feed_page = 1;
                                self.open_app_hub_tab(AppHubTab::ReviewsFeed);
                            }
                        }
                        ui.separator();
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronLeft),
                            "上一页",
                            ui_kit::BtnKind::Secondary,
                            self.review_feed_page > 1,
                        )
                        .clicked()
                        {
                            self.review_feed_page -= 1;
                            self.open_app_hub_tab(AppHubTab::ReviewsFeed);
                        }
                        ui.label(
                            RichText::new(format!("第 {} 页", self.review_feed_page))
                                .size(12.0)
                                .color(p.text_dim),
                        );
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronRight),
                            "下一页",
                            ui_kit::BtnKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            self.review_feed_page += 1;
                            self.open_app_hub_tab(AppHubTab::ReviewsFeed);
                        }
                    });
                });
                ui.add_space(8.0);
                if self.app_jwt_reviews.is_empty() && !self.app_jwt_loading {
                    ui_kit::empty_state(
                        ui,
                        Icon::List,
                        "暂无短评内容",
                        "切换短评发现 / 热评榜，或稍后刷新重试",
                        None,
                    );
                    return;
                }
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for r in self.app_jwt_reviews.clone() {
                            row_card_frame(false).show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!("@{}", r.author))
                                            .strong()
                                            .color(p.accent_text),
                                    );
                                    inline_badge(
                                        ui,
                                        &format!("评分 {} · 赞 {}", r.score, r.likes),
                                        p.accent_text,
                                        p.accent_soft,
                                    );
                                    ui.label(RichText::new(&r.date).size(11.5).color(p.text_dim));
                                    if !r.status_title.is_empty() {
                                        inline_badge(
                                            ui,
                                            &r.status_title,
                                            p.green,
                                            ui_kit::rgba_alpha(p.green, 26),
                                        );
                                    }
                                });
                                ui.add_space(4.0);
                                ui.label(RichText::new(r.content.clone()).size(13.0).color(p.text));
                                if !r.magnets.is_empty() {
                                    ui.add_space(4.0);
                                    ui.horizontal_wrapped(|ui| {
                                        for m in &r.magnets {
                                            let short = m.chars().take(44).collect::<String>();
                                            if ui_kit::draw_action_button(
                                                ui,
                                                Some(Icon::Copy),
                                                &format!("复制 {short}…"),
                                                ui_kit::BtnKind::Ghost,
                                                true,
                                            )
                                            .clicked()
                                            {
                                                self.copy_text(m.clone(), "已复制评论中的磁链");
                                            }
                                        }
                                    });
                                }
                            });
                            ui.add_space(6.0);
                        }
                    });
                return;
            }
            AppHubTab::Rankings => {
                ui_kit::soft_card_frame().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (k, l) in [
                            ("movies", "影片榜"),
                            ("playback", "热播榜"),
                            ("top", "TOP250"),
                        ] {
                            if ui_kit::chip(ui, l, self.rank_kind == k).clicked()
                                && self.rank_kind != k
                            {
                                self.rank_kind = k.to_string();
                                self.rank_page = 1;
                                self.open_app_hub_tab(AppHubTab::Rankings);
                            }
                        }
                        ui.separator();
                        ComboBox::from_id_salt("rank_type")
                            .width(90.0)
                            .selected_text(match self.rank_type.as_str() {
                                "uncensored" => "无码",
                                "western" => "欧美",
                                "fc2" => "FC2",
                                _ => "有码",
                            })
                            .show_ui(ui, |ui| {
                                for (v, l) in [
                                    ("censored", "有码"),
                                    ("uncensored", "无码"),
                                    ("western", "欧美"),
                                    ("fc2", "FC2"),
                                ] {
                                    ui.selectable_value(&mut self.rank_type, v.to_string(), l);
                                }
                            });
                        ComboBox::from_id_salt("rank_period")
                            .width(90.0)
                            .selected_text(match self.rank_period.as_str() {
                                "weekly" => "周榜",
                                "monthly" => "月榜",
                                _ => "日榜",
                            })
                            .show_ui(ui, |ui| {
                                for (v, l) in
                                    [("daily", "日榜"), ("weekly", "周榜"), ("monthly", "月榜")]
                                {
                                    ui.selectable_value(&mut self.rank_period, v.to_string(), l);
                                }
                            });
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Search),
                            "查询",
                            ui_kit::BtnKind::Primary,
                            true,
                        )
                        .clicked()
                        {
                            self.rank_page = 1;
                            self.open_app_hub_tab(AppHubTab::Rankings);
                        }
                        ui.separator();
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronLeft),
                            "上一页",
                            ui_kit::BtnKind::Secondary,
                            self.rank_page > 1,
                        )
                        .clicked()
                        {
                            self.rank_page -= 1;
                            self.open_app_hub_tab(AppHubTab::Rankings);
                        }
                        ui.label(
                            RichText::new(format!("第 {} 页", self.rank_page))
                                .size(12.0)
                                .color(p.text_dim),
                        );
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronRight),
                            "下一页",
                            ui_kit::BtnKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            self.rank_page += 1;
                            self.open_app_hub_tab(AppHubTab::Rankings);
                        }
                    });
                });
                ui.add_space(10.0);
            }
            AppHubTab::Notifications => {
                self.draw_notifications(ui, actions);
                return;
            }
            AppHubTab::MagnetSearch => {
                ui_kit::soft_card_frame().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let r = ui.add(TextEdit::singleline(&mut self.magnet_search_q).desired_width(320.0).hint_text("输入字幕组 / 番号 / 文件名特征，如 LTX 或某字幕组"));
                        if (ui_kit::draw_action_button(ui, Some(Icon::Search), "搜磁链", ui_kit::BtnKind::Primary, self.cfg.app_auth.has_jwt()).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))) && !self.magnet_search_q.trim().is_empty() {
                            self.magnet_search_page = 1;
                            self.request_app_jwt(AppJwtQuery::SearchMagnet { q: self.magnet_search_q.clone(), page: 1 }, format!("全站磁链搜索：{}", self.magnet_search_q));
                        }
                        ui.separator();
                        if ui_kit::draw_action_button(ui, Some(Icon::ChevronLeft), "上一页", ui_kit::BtnKind::Secondary, self.magnet_search_page > 1 && self.cfg.app_auth.has_jwt()).clicked() {
                            self.magnet_search_page -= 1;
                            self.request_app_jwt(AppJwtQuery::SearchMagnet { q: self.magnet_search_q.clone(), page: self.magnet_search_page }, format!("磁链搜索第 {} 页", self.magnet_search_page));
                        }
                        ui.label(RichText::new(format!("第 {} 页", self.magnet_search_page)).size(12.0).color(p.text_dim));
                        if ui_kit::draw_action_button(ui, Some(Icon::ChevronRight), "下一页", ui_kit::BtnKind::Secondary, self.cfg.app_auth.has_jwt()).clicked() {
                            self.magnet_search_page += 1;
                            self.request_app_jwt(AppJwtQuery::SearchMagnet { q: self.magnet_search_q.clone(), page: self.magnet_search_page }, format!("磁链搜索第 {} 页", self.magnet_search_page));
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui_kit::draw_action_button(ui, Some(Icon::Cloud), "同步 App 关注标签到订阅", ui_kit::BtnKind::Secondary, true).on_hover_text("拉取 /api/v1/following_tags 并把未订阅的标签自动加入本地订阅追更（不开启自动下载）").clicked() {
                            self.request_app_jwt(AppJwtQuery::FollowingTags, "拉取关注标签".into());
                        }
                        if !self.following_tags.is_empty() {
                            if ui_kit::draw_action_button(ui, Some(Icon::Download), &format!("立即导入 {} 个关注标签到订阅", self.following_tags.len()), ui_kit::BtnKind::Success, true).clicked() {
                                let mut n = 0;
                                for t in self.following_tags.clone() {
                                    let href = format!("/tags/{}", t.id);
                                    let (added, _) = self.subs.subscribe(SubKind::Tag, t.name, href);
                                    if added { n += 1; }
                                }
                                self.subs.save();
                                self.toast(format!("已新增 {} 个关注标签订阅（其余已订阅过）", n));
                                self.following_tags.clear();
                            }
                        }
                    });
                });
                ui.add_space(8.0);
                if !self.cfg.app_auth.has_jwt() {
                    Frame::new()
                        .fill(ui_kit::rgba_alpha(p.accent, 22))
                        .stroke(Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.accent, 70)))
                        .corner_radius(Rounding::same(10))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui_kit::icon_widget(ui, Icon::Info, 16.0, p.accent_text);
                                ui.label(
                                    RichText::new("全站磁链搜索需要先登录 App 账号。")
                                        .size(12.0)
                                        .color(p.accent_text),
                                );
                                if ui_kit::draw_action_button(
                                    ui,
                                    Some(Icon::Settings),
                                    "前往登录设置",
                                    ui_kit::BtnKind::Secondary,
                                    true,
                                )
                                .clicked()
                                {
                                    self.open_settings_at(SettingsTarget::AppLogin);
                                }
                            });
                        });
                    ui.add_space(8.0);
                }
                if self.magnet_hits.is_empty() && !self.app_jwt_loading {
                    ui_kit::empty_state(
                        ui,
                        Icon::Magnet,
                        "暂无磁链搜索结果",
                        "输入关键词搜索磁链，或检查上方 App JWT 登录状态",
                        None,
                    );
                    return;
                }
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut open_d: Option<String> = None;
                        // 每条磁链独立行支持复制与跳详情
                        for h in &self.magnet_hits.clone() {
                            if h.magnets.is_empty() {
                                row_card_frame(false).show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "[{}] {}",
                                                h.movie.code,
                                                truncate_chars(&h.movie.title, 45)
                                            ))
                                            .size(12.5)
                                            .color(p.text),
                                        );
                                        if ui_kit::draw_action_button(
                                            ui,
                                            Some(Icon::ChevronRight),
                                            "打开详情看磁链",
                                            ui_kit::BtnKind::Ghost,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            open_d = Some(h.movie.path.clone());
                                        }
                                    });
                                });
                                ui.add_space(4.0);
                            }
                            for m in &h.magnets {
                                row_card_frame(false).show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "[{}] {}",
                                                    h.movie.code, m.name
                                                ))
                                                .strong()
                                                .size(12.5)
                                                .color(p.text),
                                            );
                                            ui.label(
                                                RichText::new(&m.date).size(11.0).color(p.text_dim),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui_kit::draw_action_button(
                                                    ui,
                                                    Some(Icon::Copy),
                                                    "复制磁链",
                                                    ui_kit::BtnKind::Secondary,
                                                    true,
                                                )
                                                .clicked()
                                                {
                                                    self.copy_text(m.url.clone(), "已复制磁链");
                                                }
                                                if self.cfg.download.enabled()
                                                    && ui_kit::draw_action_button(
                                                        ui,
                                                        Some(Icon::Download),
                                                        "发送下载",
                                                        ui_kit::BtnKind::Primary,
                                                        true,
                                                    )
                                                    .clicked()
                                                {
                                                    self.send_to_downloader(
                                                        &m.url,
                                                        &h.movie.code,
                                                        &h.movie.title,
                                                    );
                                                }
                                                if ui_kit::draw_action_button(
                                                    ui,
                                                    Some(Icon::Film),
                                                    "打开影片",
                                                    ui_kit::BtnKind::Ghost,
                                                    true,
                                                )
                                                .clicked()
                                                {
                                                    open_d = Some(h.movie.path.clone());
                                                }
                                            },
                                        );
                                    });
                                });
                                ui.add_space(5.0);
                            }
                        }
                        if let Some(u) = open_d {
                            self.open_detail_url(u, None);
                        }
                    });
                return;
            }
            AppHubTab::Watched => {
                let items = self
                    .index
                    .as_ref()
                    .map(|i| i.watched_list(200))
                    .unwrap_or_default();
                ui.horizontal_wrapped(|ui| {
                    inline_badge(
                        ui,
                        &format!(
                            "本地已记录 {} 部",
                            self.index
                                .as_ref()
                                .map(|i| i.watched_count_total())
                                .unwrap_or(0)
                        ),
                        p.accent_text,
                        p.accent_soft,
                    );
                    ui.label(
                        RichText::new("观看时长超过 2 分钟退出播放器自动计入（展示最近 200 部）")
                            .size(12.0)
                            .color(p.text_dim),
                    );
                });
                ui.add_space(8.0);
                if items.is_empty() {
                    ui_kit::empty_state(
                        ui,
                        Icon::Play,
                        "暂无看过记录",
                        "使用内置播放器观看影片超过 2 分钟后会自动记录在这里",
                        None,
                    );
                    return;
                }
                let items2 = items.clone();
                self.draw_movie_grid(ui, &items2, actions);
                return;
            }
        }

        if !self.app_jwt_play_sources.is_empty() {
            ui.add_space(6.0);
            let sources = self.app_jwt_play_sources.clone();
            ui_kit::section_card(
                ui,
                Icon::Play,
                "App play_sources（服务端签发）",
                "在线播放源地址，可复制到外部播放器",
                |ui| {},
                |ui| {
                    for ps in sources {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&ps.name).size(12.5).strong().color(p.text));
                            ui.label(RichText::new(&ps.url).size(11.0).color(p.text_dim));
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Copy),
                                "复制链接",
                                ui_kit::BtnKind::Ghost,
                                true,
                            )
                            .clicked()
                            {
                                self.copy_text(ps.url.clone(), "已复制播放源链接");
                            }
                        });
                        ui.add_space(4.0);
                    }
                },
            );
        }

        ui.add_space(4.0);
        let items = self.app_jwt_movies.clone();
        self.draw_movie_grid(ui, &items, actions);
    }

    pub(in crate::ui) fn draw_notifications(&mut self, ui: &mut Ui, _actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        ui_kit::page_header(
            ui,
            Icon::Bell,
            &format!("App 通知 ({})", self.app_jwt_notifs.len()),
            "官方 App 消息与系统通知，支持分页与一键已读",
            |ui| {
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Refresh),
                    "刷新",
                    ui_kit::BtnKind::Primary,
                    !self.app_jwt_loading && self.cfg.app_auth.has_jwt(),
                )
                .clicked()
                {
                    self.request_app_jwt(
                        AppJwtQuery::Notifications {
                            page: self.notif_page,
                        },
                        "App 消息通知".into(),
                    );
                }
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Check),
                    "全部标为已读",
                    ui_kit::BtnKind::Secondary,
                    self.cfg.app_auth.has_jwt(),
                )
                .clicked()
                {
                    self.request_app_jwt(AppJwtQuery::ReadNotifications, "全部标为已读".into());
                }
            },
        );
        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::ChevronLeft),
                    "上一页",
                    ui_kit::BtnKind::Secondary,
                    !self.app_jwt_loading && self.notif_page > 1,
                )
                .clicked()
                {
                    self.notif_page -= 1;
                    self.request_app_jwt(
                        AppJwtQuery::Notifications {
                            page: self.notif_page,
                        },
                        format!("通知第 {} 页", self.notif_page),
                    );
                }
                ui.label(
                    RichText::new(format!("第 {} 页", self.notif_page))
                        .size(12.0)
                        .color(p.text_dim),
                );
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::ChevronRight),
                    "下一页",
                    ui_kit::BtnKind::Secondary,
                    !self.app_jwt_loading && self.notif_has_more,
                )
                .clicked()
                {
                    self.notif_page += 1;
                    self.request_app_jwt(
                        AppJwtQuery::Notifications {
                            page: self.notif_page,
                        },
                        format!("通知第 {} 页", self.notif_page),
                    );
                }
            });
        });
        ui.add_space(8.0);
        if let Some(err) = &self.app_jwt_error {
            error_banner(ui, err);
        }
        if self.app_jwt_notifs.is_empty() {
            ui_kit::empty_state(
                ui,
                Icon::Bell,
                "暂无通知消息",
                "点击右上角「刷新」拉取最新 App 通知",
                None,
            );
            return;
        }
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for n in self.app_jwt_notifs.clone() {
                    row_card_frame(!n.is_read).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(if n.title.is_empty() {
                                    "系统通知"
                                } else {
                                    &n.title
                                })
                                .font(crate::theme::bold_font(14.0))
                                .color(p.text),
                            );
                            ui.label(RichText::new(&n.date).size(11.0).color(p.text_dim));
                            if !n.is_read {
                                inline_badge(ui, "未读", p.green, ui_kit::rgba_alpha(p.green, 28));
                            }
                        });
                        if !n.content.is_empty() {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(crate::app_auth::html_to_plain_text(&n.content))
                                    .size(12.5)
                                    .color(p.text_dim),
                            );
                        }
                        if !n.url.is_empty() {
                            ui.add_space(4.0);
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::External),
                                "打开相关链接",
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                let u = n.url.clone();
                                if u.contains("/v/") || u.starts_with("http") {
                                    if self.detail_url_allowed(&u) {
                                        self.open_detail_url(u, None);
                                    } else {
                                        self.toast("通知链接域名不在 JavDB 白名单内，已拒绝打开");
                                    }
                                }
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });
    }

    pub(in crate::ui) fn draw_info_hub(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        ui_kit::page_header(
            ui,
            Icon::Info,
            "资讯与帮助中心",
            "官方资讯、常见问题、磁力工具推荐与会员套餐说明",
            |ui| {
                if self.info_loading {
                    ui.spinner();
                }
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Refresh),
                    "刷新",
                    ui_kit::BtnKind::Secondary,
                    !self.info_loading,
                )
                .clicked()
                {
                    let cur = self.info_tab;
                    match cur {
                        InfoHubTab::Articles => self.request_public(AppPublicQuery::Articles {
                            page: self.articles_page.max(1),
                        }),
                        InfoHubTab::Helps => self.request_public(AppPublicQuery::Helps),
                        InfoHubTab::MagnetApps => self.request_public(AppPublicQuery::MagnetApps),
                        InfoHubTab::Plans => self.request_public(AppPublicQuery::Plans {
                            version: self.plans_version.clone(),
                        }),
                    }
                }
            },
        );

        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let tabs = [
                    (InfoHubTab::Articles, "资讯文章", Icon::List),
                    (InfoHubTab::Helps, "帮助 FAQ", Icon::Info),
                    (InfoHubTab::MagnetApps, "推荐磁力 App", Icon::Download),
                    (InfoHubTab::Plans, "会员套餐说明", Icon::Star),
                ];
                for (t, l, ic) in tabs {
                    let sel = self.info_tab == t;
                    if ui_kit::chip_with(ui, Some(ic), l, sel).clicked() && !sel {
                        self.article_detail = None;
                        self.open_info_tab(t);
                    }
                }
            });
        });
        ui.add_space(10.0);
        if let Some(e) = &self.info_error {
            error_banner(ui, e);
        }

        match self.info_tab {
            InfoHubTab::Articles => {
                if let Some(art) = self.article_detail.clone() {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::ArrowLeft),
                        "返回文章列表",
                        ui_kit::BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        self.article_detail = None;
                    }
                    ui.add_space(8.0);
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui_kit::card_frame().show(ui, |ui| {
                                ui.label(
                                    RichText::new(&art.title)
                                        .font(crate::theme::bold_font(20.0))
                                        .color(p.text),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {} · {}",
                                        art.author, art.category, art.released_at
                                    ))
                                    .size(12.0)
                                    .color(p.text_dim),
                                );
                                ui.add_space(12.0);
                                if !art.cover_url.is_empty() {
                                    if let Some((tex, tw, th)) = self.images.request(
                                        &self.ctx,
                                        &self.cmd_tx,
                                        &art.cover_url,
                                        &self.cfg.proxy,
                                        &self.cfg.base_url,
                                    ) {
                                        let w = (tw as f32).min(620.0);
                                        let h = w * (th as f32 / tw.max(1) as f32);
                                        ui.add(
                                            egui::Image::new(&tex)
                                                .corner_radius(Rounding::same(8))
                                                .fit_to_exact_size(Vec2::new(w, h)),
                                        );
                                    }
                                    ui.add_space(12.0);
                                }
                                ui.label(RichText::new(&art.content).size(14.0).color(p.text));
                                if art.content.trim().is_empty() {
                                    ui.label(
                                        RichText::new(
                                            "（正文为空或需登录后查看，可在浏览器打开官网资讯）",
                                        )
                                        .color(p.text_dim),
                                    );
                                }
                            });
                        });
                    return;
                }
                ui_kit::soft_card_frame().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronLeft),
                            "上一页",
                            ui_kit::BtnKind::Secondary,
                            self.articles_page > 1,
                        )
                        .clicked()
                        {
                            self.articles_page -= 1;
                            self.request_public(AppPublicQuery::Articles {
                                page: self.articles_page,
                            });
                        }
                        ui.label(
                            RichText::new(format!("第 {} 页", self.articles_page.max(1)))
                                .size(12.0)
                                .color(p.text),
                        );
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronRight),
                            "下一页",
                            ui_kit::BtnKind::Secondary,
                            self.articles_has_more || self.articles.len() >= 10,
                        )
                        .clicked()
                        {
                            self.articles_page += 1;
                            self.request_public(AppPublicQuery::Articles {
                                page: self.articles_page,
                            });
                        }
                        ui.separator();
                        ui.label(
                            RichText::new("来源：/api/v1/articles（App 官方资讯接口）")
                                .size(11.0)
                                .color(p.text_dim),
                        );
                    });
                });
                ui.add_space(8.0);
                if self.articles.is_empty() && !self.info_loading {
                    ui_kit::empty_state(
                        ui,
                        Icon::List,
                        "暂无资讯文章",
                        "点击右上角「刷新」获取最新官方资讯",
                        None,
                    );
                    return;
                }
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for a in self.articles.clone() {
                            row_card_frame(false).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if !a.cover_url.is_empty() {
                                        let (rect, _) = ui.allocate_exact_size(
                                            Vec2::new(140.0, 90.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            rect,
                                            Rounding::same(8),
                                            p.bg_hover_soft,
                                        );
                                        if let Some((tex, tw, th)) = self.images.request(
                                            &self.ctx,
                                            &self.cmd_tx,
                                            &a.cover_url,
                                            &self.cfg.proxy,
                                            &self.cfg.base_url,
                                        ) {
                                            ui_kit::paint_cover_crop(ui, rect, &tex, tw, th, 8);
                                        }
                                        ui.add_space(12.0);
                                    }
                                    ui.vertical(|ui| {
                                        ui.set_width((ui.available_width() - 8.0).max(160.0));
                                        ui.label(
                                            RichText::new(&a.title)
                                                .size(15.0)
                                                .font(crate::theme::bold_font(15.0))
                                                .color(p.text),
                                        );
                                        ui.add_space(3.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "[{}] {} · {}",
                                                a.category, a.author, a.released_at
                                            ))
                                            .size(11.5)
                                            .color(p.text_dim),
                                        );
                                        ui.add_space(6.0);
                                        if ui_kit::draw_action_button(
                                            ui,
                                            Some(Icon::ChevronRight),
                                            "阅读全文",
                                            ui_kit::BtnKind::Secondary,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            self.request_public(AppPublicQuery::ArticleDetail {
                                                id: a.id.clone(),
                                            });
                                        }
                                    });
                                });
                            });
                            ui.add_space(8.0);
                        }
                    });
            }
            InfoHubTab::Helps => {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("来自官方 App /api/v1/helps 的常见问题解答")
                                .size(12.0)
                                .color(p.text_dim),
                        );
                        if self.helps.is_empty() && !self.info_loading {
                            ui_kit::empty_state(
                                ui,
                                Icon::Info,
                                "暂无常见问题数据",
                                "点击右上角「刷新」拉取帮助 FAQ",
                                None,
                            );
                            return;
                        }
                        for (q, a) in self.helps.clone() {
                            ui.add_space(8.0);
                            row_card_frame(false).show(ui, |ui| {
                                ui.collapsing(
                                    RichText::new(q).strong().size(14.0).color(p.text),
                                    |ui| {
                                        ui.add_space(4.0);
                                        ui.label(RichText::new(a).size(12.5).color(p.text_dim));
                                    },
                                );
                            });
                        }
                    });
            }
            InfoHubTab::MagnetApps => {
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new("来自 /api/v1/magnet_apps 的官方推荐离线下载 / 磁力工具：点击链接可直接跳转官网，下载器中配置完成后也可一键发送磁链。").size(12.0).color(p.text_dim));
                    for app in self.magnet_apps.clone() {
                        ui.add_space(8.0);
                        row_card_frame(false).show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&app.name).size(16.0).font(crate::theme::bold_font(16.0)).color(p.text));
                                if app.recommended {
                                    inline_badge(ui, "官方推荐", p.green, ui_kit::rgba_alpha(p.green, 28));
                                }
                            });
                            ui.add_space(4.0);
                            ui.label(RichText::new(&app.description).size(12.5).color(p.text_dim));
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                for (text, href) in &app.links {
                                    if ui_kit::draw_action_button(ui, Some(Icon::External), text, ui_kit::BtnKind::Secondary, true).clicked() {
                                        actions.push(UiAction::OpenExternal(href.clone()));
                                    }
                                }
                            });
                        });
                    }
                });
            }
            InfoHubTab::Plans => {
                ui_kit::soft_card_frame().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("接口版本:").size(12.0).color(p.text_dim));
                        for v in ["v3", "v4"] {
                            if ui_kit::chip(ui, &format!("/api/{v}/plans"), self.plans_version == v)
                                .clicked()
                                && self.plans_version != v
                            {
                                self.plans_version = v.to_string();
                                self.request_public(AppPublicQuery::Plans {
                                    version: v.to_string(),
                                });
                            }
                        }
                        ui.label(
                            RichText::new("（仅展示官方公开价格与权益说明，本客户端不提供支付）")
                                .size(11.0)
                                .color(p.text_dim),
                        );
                    });
                });
                ui.add_space(8.0);
                if let Some(p) = &self.plans {
                    let intros = p.intros.clone();
                    let plans_list = p.plans.clone();
                    let plan_message = p.plan_message.clone();
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui_kit::section_card(
                                ui,
                                Icon::Check,
                                "权益说明",
                                "",
                                |ui| {},
                                |ui| {
                                    for (t, s) in &intros {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(t)
                                                    .size(12.5)
                                                    .strong()
                                                    .color(p_accent_text_local()),
                                            )
                                            .on_hover_text(t.as_str());
                                            ui.label(
                                                RichText::new(format!("：{s}"))
                                                    .size(12.5)
                                                    .color(ui_kit::pal().text),
                                            );
                                        });
                                    }
                                },
                            );
                            ui.add_space(10.0);
                            ui_kit::section_card(
                                ui,
                                Icon::Star,
                                "会员套餐",
                                "",
                                |ui| {},
                                |ui| {
                                    for pl in &plans_list {
                                        row_card_frame(false).show(ui, |ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new(&pl.name)
                                                        .strong()
                                                        .size(14.0)
                                                        .color(ui_kit::pal().text),
                                                );
                                                inline_badge(
                                                    ui,
                                                    &format!("{} {}", pl.symbol, pl.price),
                                                    ui_kit::pal().accent_text,
                                                    ui_kit::pal().accent_soft,
                                                );
                                                if !pl.origin_price.is_empty()
                                                    && pl.origin_price != "0"
                                                {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "原价 {}",
                                                            pl.origin_price
                                                        ))
                                                        .strikethrough()
                                                        .size(11.5)
                                                        .color(ui_kit::pal().text_dim),
                                                    );
                                                }
                                                ui.label(
                                                    RichText::new(format!(
                                                        "（{} 天 {}）",
                                                        pl.days, pl.daily_fee
                                                    ))
                                                    .size(11.5)
                                                    .color(ui_kit::pal().text_dim),
                                                );
                                            });
                                        });
                                        ui.add_space(6.0);
                                    }
                                    if !plan_message.is_empty() {
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(crate::app_auth::html_to_plain_text(
                                                &plan_message,
                                            ))
                                            .size(12.0)
                                            .color(ui_kit::pal().text_dim),
                                        );
                                    }
                                },
                            );
                        });
                } else if !self.info_loading {
                    ui_kit::empty_state(
                        ui,
                        Icon::Star,
                        "暂无套餐数据",
                        "点击右上角「刷新」拉取会员套餐说明",
                        None,
                    );
                }
            }
        }
    }

    pub(in crate::ui) fn draw_app_movies(&mut self, ui: &mut Ui) {
        let p = ui_kit::pal();
        let title = if self.app_title.is_empty() {
            "App 精选片库"
        } else {
            &self.app_title
        }
        .to_string();
        ui_kit::page_header(
            ui,
            Icon::Film,
            &title,
            "数据源：官方 App JSON API（带时长、精确磁链数、中字/可播标签）",
            |ui| {
                if self.app_loading {
                    ui.spinner();
                }
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Refresh),
                    "刷新",
                    ui_kit::BtnKind::Secondary,
                    !self.app_loading,
                )
                .clicked()
                    && !self.app_loading
                {
                    let q = self.app_query.clone();
                    self.open_app_movies(q);
                }
            },
        );

        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let rec_sel = matches!(
                    self.app_query,
                    crate::client::AppMovieQuery::Recommend { .. }
                );
                if ui_kit::chip_with(ui, Some(Icon::Star), "每周精选推荐（含历史期数）", rec_sel)
                    .clicked()
                    && !rec_sel
                {
                    self.open_app_movies(crate::client::AppMovieQuery::Recommend { period: 0 });
                }
                let lat_sel = matches!(self.app_query, crate::client::AppMovieQuery::Latest { .. });
                if ui_kit::chip_with(ui, Some(Icon::Sparkles), "App 最新片库", lat_sel).clicked()
                    && !lat_sel
                {
                    self.open_app_movies(crate::client::AppMovieQuery::Latest {
                        filter: "m".into(),
                        page: 1,
                    });
                }
            });
            ui.add_space(8.0);
            match self.app_query.clone() {
                crate::client::AppMovieQuery::Recommend { period: _ } => {
                    ui.horizontal_wrapped(|ui| {
                        if !self.app_periods.is_empty() {
                            ui.label(RichText::new("选择历史期数:").size(12.0).color(p.text_dim));
                            let cur_label = self
                                .app_periods
                                .iter()
                                .find(|(p, _)| *p == self.app_period)
                                .map(|(_, l)| l.clone())
                                .unwrap_or_else(|| format!("第 {} 期", self.app_period));
                            ComboBox::from_id_salt("app_period_select")
                                .selected_text(cur_label)
                                .width(200.0)
                                .show_ui(ui, |ui| {
                                    for (p_id, label) in self.app_periods.clone() {
                                        let sel = p_id == self.app_period;
                                        let btn = Button::new(
                                            RichText::new(label).size(12.5).color(if sel {
                                                p.accent_text
                                            } else {
                                                p.text
                                            }),
                                        )
                                        .fill(if sel {
                                            p.accent_soft
                                        } else {
                                            Color32::TRANSPARENT
                                        });
                                        if ui.add(btn).clicked() {
                                            self.open_app_movies(
                                                crate::client::AppMovieQuery::Recommend {
                                                    period: p_id,
                                                },
                                            );
                                        }
                                    }
                                });
                        }
                    });
                }
                crate::client::AppMovieQuery::Latest {
                    ref filter,
                    ref page,
                } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("筛选:").size(12.0).color(p.text_dim));
                        for (val, label) in [("", "全部最新"), ("m", "含磁链"), ("c", "含中字")]
                        {
                            let sel = filter == val;
                            if ui_kit::chip(ui, label, sel).clicked() && !sel {
                                self.open_app_movies(crate::client::AppMovieQuery::Latest {
                                    filter: val.to_string(),
                                    page: 1,
                                });
                            }
                        }
                        ui.separator();
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronLeft),
                            "上一页",
                            ui_kit::BtnKind::Secondary,
                            *page > 1,
                        )
                        .clicked()
                        {
                            self.open_app_movies(crate::client::AppMovieQuery::Latest {
                                filter: filter.clone(),
                                page: page - 1,
                            });
                        }
                        ui.label(
                            RichText::new(format!("第 {page} 页"))
                                .size(12.0)
                                .color(p.text_dim),
                        );
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::ChevronRight),
                            "下一页",
                            ui_kit::BtnKind::Secondary,
                            self.app_has_next || self.app_movies.len() >= 10,
                        )
                        .clicked()
                        {
                            self.open_app_movies(crate::client::AppMovieQuery::Latest {
                                filter: filter.clone(),
                                page: page + 1,
                            });
                        }
                    });
                }
            }
        });
        ui.add_space(10.0);

        if let Some(err) = &self.app_error {
            error_banner(ui, err);
        }
        if self.app_movies.is_empty() {
            if self.app_loading {
                ui_kit::card_frame().show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(40.0);
                        ui.spinner();
                        ui.add_space(8.0);
                        ui.label(RichText::new("正在从 App API 拉取影片数据…").color(p.text_dim));
                        ui.add_space(40.0);
                    });
                });
            } else {
                ui_kit::empty_state(
                    ui,
                    Icon::Film,
                    "本页暂无数据",
                    "切换上方分类或期数，或点击右上角「刷新」重试",
                    None,
                );
            }
            return;
        }

        let items = self.app_movies.clone();
        let mut dummy_actions = Vec::new();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.draw_movie_grid_inner(ui, &items, &mut dummy_actions);
            });
        for a in dummy_actions {
            self.run_actions(vec![a]);
        }
    }

    pub(in crate::ui) fn draw_actors(&mut self, ui: &mut Ui) {
        let p = ui_kit::pal();
        ui_kit::page_header(
            ui,
            Icon::Users,
            "演员库",
            "数据源：App API 演员接口（含头像、别名、作品总数）",
            |ui| {
                if self.actor_loading {
                    ui.spinner();
                }
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Refresh),
                    "刷新",
                    ui_kit::BtnKind::Secondary,
                    !self.actor_loading,
                )
                .clicked()
                    && !self.actor_loading
                {
                    self.open_actors_tab(self.actor_tab, self.actor_page);
                }
            },
        );

        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (tab, label, ic) in [
                    (0u8, "推荐演员榜", Icon::Sparkles),
                    (1u8, "有码演员库", Icon::Users),
                    (2u8, "无码演员库", Icon::Users),
                ] {
                    if ui_kit::chip_with(ui, Some(ic), label, self.actor_tab == tab).clicked()
                        && self.actor_tab != tab
                    {
                        self.open_actors_tab(tab, 1);
                    }
                }
                if self.actor_tab != 0 {
                    ui.separator();
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::ChevronLeft),
                        "上一页",
                        ui_kit::BtnKind::Secondary,
                        self.actor_page > 1 && !self.actor_loading,
                    )
                    .clicked()
                    {
                        self.open_actors_tab(self.actor_tab, self.actor_page - 1);
                    }
                    ui.label(
                        RichText::new(format!("第 {} 页", self.actor_page))
                            .size(12.0)
                            .color(p.text_dim),
                    );
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::ChevronRight),
                        "下一页",
                        ui_kit::BtnKind::Secondary,
                        !self.actor_loading,
                    )
                    .clicked()
                    {
                        self.open_actors_tab(self.actor_tab, self.actor_page + 1);
                    }
                }
            });
        });
        ui.add_space(10.0);

        if let Some(err) = &self.actor_error {
            error_banner(ui, err);
            return;
        }

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.actor_tab == 0 {
                    if self.actor_groups.is_empty() && !self.actor_loading {
                        ui_kit::empty_state(
                            ui,
                            Icon::Users,
                            "暂无演员榜单数据",
                            "点击右上角「刷新」重新拉取推荐演员榜",
                            None,
                        );
                        return;
                    }
                    for g in self.actor_groups.clone() {
                        ui.add_space(6.0);
                        ui_kit::section_card(
                            ui,
                            Icon::Users,
                            &clean_group_title(&g.title),
                            "",
                            |ui| {
                                inline_badge(
                                    ui,
                                    &format!("{} 位", g.items.len()),
                                    p.accent_text,
                                    p.accent_soft,
                                );
                            },
                            |ui| {
                                self.draw_actor_grid(ui, &g.items);
                            },
                        );
                        ui.add_space(10.0);
                    }
                } else {
                    let items = self.actor_items.clone();
                    if items.is_empty() && !self.actor_loading {
                        ui_kit::empty_state(
                            ui,
                            Icon::Users,
                            "暂无演员数据",
                            "切换分页或点击右上角「刷新」",
                            None,
                        );
                        return;
                    }
                    self.draw_actor_grid(ui, &items);
                }
            });
    }

    pub(in crate::ui) fn draw_actor_grid(&mut self, ui: &mut Ui, actors: &[ActorItem]) {
        let p = ui_kit::pal();
        let avail = (ui.available_width() - 16.0).max(200.0);
        let gap = 12.0;
        let cols = ((avail / 165.0).floor() as usize).clamp(2, 8);
        let card_w = (avail - gap * (cols as f32 - 1.0)) / cols as f32;
        let card_h = card_w * 1.08 + 58.0;
        let mut clicked: Option<String> = None;
        let n_rows = actors.len().div_ceil(cols);
        for r in 0..n_rows {
            let mut clicked_data: Option<(String, String)> = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for c in 0..cols {
                    let idx = r * cols + c;
                    if idx >= actors.len() {
                        break;
                    }
                    let a = &actors[idx];
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                    // 用显式列索引的交互 ID 防止任何重叠/复用误判
                    let resp =
                        ui.interact(rect, Id::new(("actor_card", &a.id, idx)), Sense::click());
                    let hov = resp.hovered();
                    let bg = if hov { p.card_hover } else { p.card };
                    let stroke_c = if hov {
                        ui_kit::rgba_alpha(p.accent, 150)
                    } else {
                        p.border
                    };
                    ui.painter().rect_filled(rect, Rounding::same(11), bg);
                    ui.painter().rect_stroke(
                        rect,
                        Rounding::same(11),
                        Stroke::new(if hov { 1.4_f32 } else { 1.0_f32 }, stroke_c),
                        egui::StrokeKind::Inside,
                    );

                    let av_side = (card_w - 20.0).min(card_h - 62.0).max(64.0);
                    let av_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.center().x - av_side * 0.5, rect.top() + 10.0),
                        Vec2::splat(av_side),
                    );
                    ui.painter()
                        .rect_filled(av_rect, Rounding::same(10), p.bg_hover_soft);
                    if let Some((tex, tw, th)) = self.images.request(
                        &self.ctx,
                        &self.cmd_tx,
                        &a.avatar_url,
                        &self.cfg.proxy,
                        &self.cfg.base_url,
                    ) {
                        ui_kit::paint_cover_crop(ui, av_rect, &tex, tw, th, 10);
                    } else {
                        ui_kit::draw_icon(
                            ui.painter(),
                            av_rect.center(),
                            28.0,
                            Icon::User,
                            p.text_faint,
                        );
                    }
                    let name_y = av_rect.bottom() + 8.0;
                    let name_font = crate::theme::bold_font(13.5);
                    let name_txt = truncate_chars(&a.name, 8);
                    ui.painter().text(
                        egui::pos2(rect.center().x, name_y),
                        Align2::CENTER_TOP,
                        name_txt,
                        name_font,
                        p.text,
                    );
                    // 作品数小胶囊（文字级居中绘制）
                    let badge_txt = format!("{} 部作品", a.videos_count);
                    ui.painter().text(
                        egui::pos2(rect.center().x, name_y + 24.0),
                        Align2::CENTER_TOP,
                        badge_txt,
                        egui::FontId::proportional(11.0),
                        p.accent_text,
                    );
                    if hov {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let is_clicked = resp.clicked();
                    resp.on_hover_text(format!("{}\n查看演员档案与相关作品", a.name));
                    if is_clicked {
                        clicked_data = Some((a.id.clone(), a.name.clone()));
                    }
                }
            });
            if let Some((id, _)) = clicked_data {
                clicked = Some(id);
            }
            ui.add_space(gap);
        }
        if let Some(id) = clicked {
            self.open_actor_detail(id);
        }
    }

    pub(in crate::ui) fn draw_actor_bio(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        ui.horizontal(|ui| {
            if ui_kit::draw_action_button(
                ui,
                Some(Icon::ArrowLeft),
                "返回演员库",
                ui_kit::BtnKind::Secondary,
                true,
            )
            .clicked()
            {
                self.view = View::Actors;
            }
            ui.label(
                RichText::new("演员档案")
                    .size(16.0)
                    .font(crate::theme::bold_font(16.0))
                    .color(p.text),
            );
            if self.actor_bio_loading {
                ui.spinner();
            }
        });
        ui.add_space(10.0);

        if let Some(err) = &self.actor_bio_error {
            error_banner(ui, err);
            return;
        }
        let Some(b) = self.actor_bio.clone() else {
            ui_kit::card_frame().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(30.0);
                    ui.spinner();
                    ui.label(RichText::new("正在加载演员详细档案…").color(p.text_dim));
                    ui.add_space(30.0);
                });
            });
            return;
        };

        ScrollArea::vertical().show(ui, |ui| {
            ui_kit::card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(180.0, 180.0), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, Rounding::same(10), p.bg_hover_soft);
                    if let Some((tex, tw, th)) = self.images.request(
                        &self.ctx,
                        &self.cmd_tx,
                        &b.avatar_url,
                        &self.cfg.proxy,
                        &self.cfg.base_url,
                    ) {
                        ui_kit::paint_cover_crop(ui, rect, &tex, tw, th, 10);
                    }
                    ui.add_space(24.0);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 8.0).max(260.0));
                        ui.label(
                            RichText::new(&b.name)
                                .font(crate::theme::bold_font(26.0))
                                .color(p.text),
                        );
                        if !b.other_name.is_empty() {
                            ui.label(
                                RichText::new(format!("别名：{}", b.other_name))
                                    .size(13.0)
                                    .color(p.text_dim),
                            );
                        }
                        ui.add_space(6.0);
                        inline_badge(
                            ui,
                            &format!("作品总数：{} 部", b.videos_count),
                            p.accent_text,
                            p.accent_soft,
                        );
                        ui.add_space(10.0);

                        let kv = |ui: &mut Ui, k: &str, v: &str| {
                            if !v.is_empty() && v != "0" && v != "null" {
                                ui_kit::kv_aligned(ui, k, v);
                            }
                        };
                        kv(ui, "生日", &b.birthday);
                        kv(ui, "年龄", &b.age);
                        kv(
                            ui,
                            "身高",
                            &if b.height.is_empty() {
                                String::new()
                            } else {
                                format!("{} cm", b.height)
                            },
                        );
                        let body = format!(
                            "B{} / W{} / H{} {}",
                            b.bust,
                            b.waist,
                            b.hips,
                            if b.cup.is_empty() {
                                String::new()
                            } else {
                                format!("({}杯)", b.cup)
                            }
                        );
                        if !b.bust.is_empty() || !b.waist.is_empty() {
                            kv(ui, "三围", &body);
                        }
                        kv(
                            ui,
                            "血型",
                            &if b.blood_type.is_empty() {
                                String::new()
                            } else {
                                format!("{} 型", b.blood_type)
                            },
                        );
                        kv(ui, "出生地", &b.birthplace);

                        ui.add_space(12.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Film),
                                "浏览 TA 的全部作品",
                                ui_kit::BtnKind::Primary,
                                true,
                            )
                            .clicked()
                            {
                                self.navigate(
                                    PageTarget::Url {
                                        title: format!("{} 的作品", b.name),
                                        href: format!("/actors/{}", b.id),
                                    },
                                    true,
                                );
                            }
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Search),
                                "搜索 TA 的相关影片",
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                self.search_input = b.name.clone();
                                actions.push(UiAction::SearchSubmit);
                            }
                            if !b.twitter.is_empty() {
                                if ui_kit::draw_action_button(
                                    ui,
                                    Some(Icon::External),
                                    &format!("Twitter: {}", b.twitter),
                                    ui_kit::BtnKind::Ghost,
                                    true,
                                )
                                .clicked()
                                {
                                    let u = if b.twitter.starts_with("http") {
                                        b.twitter.clone()
                                    } else {
                                        format!(
                                            "https://twitter.com/{}",
                                            b.twitter.trim_start_matches('@')
                                        )
                                    };
                                    let _ = open::that(u);
                                }
                            }
                            if !b.instagram.is_empty() {
                                if ui_kit::draw_action_button(
                                    ui,
                                    Some(Icon::External),
                                    &format!("Instagram: {}", b.instagram),
                                    ui_kit::BtnKind::Ghost,
                                    true,
                                )
                                .clicked()
                                {
                                    let u = if b.instagram.starts_with("http") {
                                        b.instagram.clone()
                                    } else {
                                        format!(
                                            "https://www.instagram.com/{}",
                                            b.instagram.trim_start_matches('@')
                                        )
                                    };
                                    let _ = open::that(u);
                                }
                            }
                        });
                    });
                });
            });

            if !b.tags.is_empty() {
                ui.add_space(14.0);
                ui_kit::section_card(
                    ui,
                    Icon::Tag,
                    "常见标签",
                    "括号内为该标签作品数，点击标签按此标签搜索",
                    |ui| {},
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for t in b.tags.iter().take(60) {
                                if ui_kit::chip(ui, &t.name, false).clicked() {
                                    let clean_name =
                                        t.name.split(" (").next().unwrap_or(&t.name).to_string();
                                    self.search_input = clean_name;
                                    actions.push(UiAction::SearchSubmit);
                                }
                            }
                        });
                    },
                );
            }
        });
    }
}

fn p_accent_text_local() -> Color32 {
    ui_kit::pal().accent_text
}

fn clean_group_title(raw: &str) -> String {
    let t: String = raw
        .chars()
        .filter(|c| {
            !c.is_control()
                && (*c as u32) > 0x20
                && !matches!(*c as u32, 0x2000..=0x2BFF | 0x1F000..=0x1FAFF)
        })
        .collect();
    t.trim().to_string()
}
