//! 从 ui.rs 拆出的 `browse` 视图实现（同一 impl 块拆分，可访问 JavDbApp 私有字段）。
#![allow(clippy::all, dead_code, unused_variables, unused_mut)]

use super::super::*;
use crate::theme as app_theme;

impl crate::ui::JavDbApp {
    pub(in crate::ui) fn draw_browse(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        // 外部链接冷启动或账号切换后，首次回到列表时再加载，保留正常返回时的列表和位置。
        if self.current_url.is_empty() && !self.offline_demo && !self.list_loading {
            self.fetch_list(self.current_target.clone(), false);
        }
        let p = ui_kit::pal();
        let (header_icon, subtitle) = match &self.current_target {
            PageTarget::Home { .. } => (Icon::Home, "点击卡片查看详情，点击右上角心形收藏"),
            PageTarget::Search { .. } => (Icon::Search, "点击卡片查看详情，切换排序可调整结果顺序"),
            PageTarget::Url { .. } => (Icon::Compass, "点击卡片查看详情，点击右上角心形收藏"),
        };
        let mut refresh_clicked = false;
        let title = layout_text_lines(
            ui,
            &self.heading,
            app_theme::bold_font(21.0),
            ui.available_width() - 164.0,
            1,
        )
        .into_iter()
        .next()
        .unwrap_or_default();
        ui_kit::page_header(ui, header_icon, &title, subtitle, |ui| {
            if ui_kit::draw_action_button(
                ui,
                Some(Icon::Refresh),
                "刷新",
                ui_kit::BtnKind::Secondary,
                !self.list_loading,
            )
            .on_hover_text(format!("刷新当前页面\n{}", self.current_url))
            .clicked()
            {
                refresh_clicked = true;
            }
        });
        if refresh_clicked {
            self.fetch_list(self.current_target.clone(), true);
        }

        // 搜索排序（与网页版一致：sb=0 相关度 / sb=1 发布时间）
        let search_sort_now: Option<String> = if self.search_use_app {
            None
        } else {
            match &self.current_target {
                PageTarget::Search { sort, .. } => Some(sort.clone()),
                _ => None,
            }
        };
        if let Some(cur_sort) = search_sort_now {
            let mut picked_sort: Option<String> = None;
            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui_kit::icon_widget(ui, Icon::Search, 15.0, p.accent_text);
                    ui.label(RichText::new("搜索排序").size(12.5).color(p.text_dim));
                    ComboBox::from_id_salt("search_sort_browse")
                        .width(110.0)
                        .selected_text(if cur_sort == "1" {
                            "发布时间"
                        } else {
                            "相关度"
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut picked_sort, Some("0".to_string()), "相关度");
                            ui.selectable_value(
                                &mut picked_sort,
                                Some("1".to_string()),
                                "发布时间",
                            );
                        });
                    ui.label(
                        RichText::new(if cur_sort == "1" {
                            "最新发布的排在前面"
                        } else {
                            "优先显示匹配度高的结果"
                        })
                        .size(11.0)
                        .color(p.text_faint),
                    );
                });
            });
            if let Some(sort) = picked_sort {
                if sort != cur_sort {
                    if let PageTarget::Search {
                        query,
                        kind,
                        filter,
                        ..
                    } = self.current_target.clone()
                    {
                        self.search_sort_by = sort.clone();
                        self.navigate(
                            PageTarget::Search {
                                query,
                                kind,
                                filter,
                                page: 1,
                                sort,
                            },
                            true,
                        );
                    }
                }
            }
        }

        // App 原生搜索（/api/v2/search）：需 App JWT；提供影片类型/排序/筛选
        if matches!(self.current_target, PageTarget::Search { .. }) && self.cfg.app_auth.has_jwt() {
            let mut app_search_changed = false;
            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui_kit::icon_widget(ui, Icon::Box, 15.0, p.accent_text);
                    if ui
                        .checkbox(&mut self.search_use_app, "App 原生搜索（/api/v2/search）")
                        .changed()
                    {
                        app_search_changed = true;
                    }
                    if self.search_use_app
                        && matches!(&self.current_target, PageTarget::Search { kind, .. } if kind == "preview")
                    {
                        ui.label(
                            RichText::new("提示：App 接口无「预览图」筛选，当前已自动回退网页搜索")
                                .size(11.5)
                                .color(p.accent_text),
                        );
                    }
                    if self.search_use_app {
                        ui.label(RichText::new("影片类型:").size(12.0).color(p.text_dim));
                        ComboBox::from_id_salt("search_app_movie_type")
                            .width(84.0)
                            .selected_text(match self.search_app_movie_type.as_str() {
                                "0" => "有码",
                                "1" => "无码",
                                "2" => "欧美",
                                "3" => "FC2",
                                "4" => "动漫",
                                _ => "全部",
                            })
                            .show_ui(ui, |ui| {
                                for (v, l) in [
                                    ("all", "全部"),
                                    ("0", "有码"),
                                    ("1", "无码"),
                                    ("2", "欧美"),
                                    ("3", "FC2"),
                                    ("4", "动漫"),
                                ] {
                                    if ui
                                        .selectable_value(
                                            &mut self.search_app_movie_type,
                                            v.to_string(),
                                            l,
                                        )
                                        .changed()
                                    {
                                        app_search_changed = true;
                                    }
                                }
                            });
                        ui.label(RichText::new("排序:").size(12.0).color(p.text_dim));
                        ComboBox::from_id_salt("search_app_sort")
                            .width(94.0)
                            .selected_text(match self.search_app_sort_by.as_str() {
                                "release" => "发布时间",
                                "update" => "更新时间",
                                "score" => "评分最高",
                                _ => "相关度",
                            })
                            .show_ui(ui, |ui| {
                                for (v, l) in [
                                    ("relevance", "相关度"),
                                    ("release", "发布时间"),
                                    ("update", "更新时间"),
                                    ("score", "评分最高"),
                                ] {
                                    if ui
                                        .selectable_value(
                                            &mut self.search_app_sort_by,
                                            v.to_string(),
                                            l,
                                        )
                                        .changed()
                                    {
                                        app_search_changed = true;
                                    }
                                }
                            });
                        ui.label(RichText::new("筛选:").size(12.0).color(p.text_dim));
                        ComboBox::from_id_salt("search_app_filter")
                            .width(90.0)
                            .selected_text(match self.search_app_filter_by.as_str() {
                                "can_play" => "可播放",
                                "magnets" => "含磁链",
                                "subtitle" => "字幕",
                                "single" => "单体",
                                _ => "全部",
                            })
                            .show_ui(ui, |ui| {
                                for (v, l) in [
                                    ("all", "全部"),
                                    ("can_play", "可播放"),
                                    ("magnets", "含磁链"),
                                    ("subtitle", "字幕"),
                                    ("single", "单体"),
                                ] {
                                    if ui
                                        .selectable_value(
                                            &mut self.search_app_filter_by,
                                            v.to_string(),
                                            l,
                                        )
                                        .changed()
                                    {
                                        app_search_changed = true;
                                    }
                                }
                            });
                    } else {
                        ui.label(
                            RichText::new(
                                "勾选后切换为 App 原生搜索（支持影片类型 / 排序 / 筛选）",
                            )
                            .size(11.0)
                            .color(p.text_faint),
                        );
                    }
                });
            });
            if app_search_changed {
                self.fetch_list(self.current_target.clone(), true);
            }
        }

        // 按窗口显示实际列数，保留用户设置的首选值。
        let max_columns = ui_kit::MovieGrid::capacity(ui.available_width());
        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let can_prev = !self.list_loading && (self.prev_href.is_some() || self.page > 1);
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::ChevronLeft),
                    "上一页",
                    ui_kit::BtnKind::Secondary,
                    can_prev,
                )
                .clicked()
                {
                    self.goto_adjacent_page(false, actions);
                }
                ui.add_space(4.0);
                // 页码胶囊徽章
                let page_txt = format!("第 {} 页", self.page);
                let font = app_theme::bold_font(13.0);
                let pw = ui
                    .painter()
                    .layout_no_wrap(page_txt.clone(), font.clone(), p.accent_text)
                    .size()
                    .x
                    + 26.0;
                let (pr, _) = ui.allocate_exact_size(Vec2::new(pw, 28.0), Sense::hover());
                ui.painter()
                    .rect_filled(pr, Rounding::same(14), p.accent_soft);
                ui.painter().rect_stroke(
                    pr,
                    Rounding::same(14),
                    Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.accent, 90)),
                    egui::StrokeKind::Inside,
                );
                ui.painter().text(
                    pr.center(),
                    Align2::CENTER_CENTER,
                    page_txt,
                    font,
                    p.accent_text,
                );

                ui.add_space(4.0);
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::ChevronRight),
                    "下一页",
                    ui_kit::BtnKind::Secondary,
                    !self.list_loading && self.next_href.is_some(),
                )
                .clicked()
                {
                    self.goto_adjacent_page(true, actions);
                }
                if self.columns > max_columns {
                    ui.label(RichText::new(format!("当前窗口每行 {max_columns} 列")).size(11.5).color(p.text_dim));
                }

                // 右侧每行列数紧凑按钮组
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut picked: Option<usize> = None;
                    for c in [8usize, 7, 6, 5, 4, 3] {
                        let sel = self.columns == c;
                        let bg = if sel { p.accent_soft } else { p.card };
                        let fg = if sel { p.accent_text } else { p.text_dim };
                        let stroke = if sel {
                            Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.accent, 120))
                        } else {
                            Stroke::new(1.0_f32, p.border)
                        };
                        let btn =
                            Button::new(RichText::new(c.to_string()).size(12.5).strong().color(fg))
                                .fill(bg)
                                .stroke(stroke)
                                .corner_radius(Rounding::same(7))
                                .min_size(Vec2::new(32.0, 27.0));
                        if ui
                            .add(btn)
                            .on_hover_text(if c > max_columns {
                                format!("首选 {c} 列，当前窗口最多显示 {max_columns} 列，放宽窗口后自动调整")
                            } else {
                                format!("每行显示 {c} 列")
                            })
                            .clicked()
                        {
                            picked = Some(c);
                        }
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new("首选列数").size(12.0).color(p.text_dim));
                    if let Some(c) = picked {
                        self.columns = c;
                        self.cfg.columns = self.columns;
                        let _ = save_config(&self.cfg);
                    }
                });
            });
        });

        if !self.hot_keywords.is_empty() && matches!(self.current_target, PageTarget::Home { .. }) {
            let mut picked_kw: Option<String> = None;
            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                    ui_kit::draw_icon(ui.painter(), ir.center(), 16.0, Icon::Flame, p.accent_text);
                    ui.label(
                        RichText::new("热搜")
                            .font(app_theme::bold_font(12.5))
                            .color(p.accent_text),
                    );
                    ui.add_space(4.0);
                    for kw in self
                        .hot_keywords
                        .iter()
                        .take(18)
                        .cloned()
                        .collect::<Vec<_>>()
                    {
                        if ui_kit::chip(ui, &kw, false).clicked() {
                            picked_kw = Some(kw);
                        }
                    }
                });
            });
            if let Some(kw) = picked_kw {
                self.search_input = kw;
                self.submit_search();
            }
        }

        if !self.library.search_history.is_empty()
            && matches!(self.current_target, PageTarget::Home { .. })
        {
            let mut picked_q: Option<String> = None;
            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                    ui_kit::draw_icon(ui.painter(), ir.center(), 15.0, Icon::Clock, p.text_dim);
                    ui.label(
                        RichText::new("最近")
                            .font(app_theme::bold_font(12.5))
                            .color(p.text_dim),
                    );
                    ui.add_space(4.0);
                    for q in self
                        .library
                        .search_history
                        .iter()
                        .take(10)
                        .cloned()
                        .collect::<Vec<_>>()
                    {
                        if ui_kit::chip(ui, &q, false).clicked() {
                            picked_q = Some(q);
                        }
                    }
                });
            });
            if let Some(q) = picked_q {
                self.search_input = q;
                self.submit_search();
            }
        }

        if !self.entities.is_empty() {
            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui_kit::icon_widget(ui, Icon::Layers, 16.0, p.accent_text);
                    ui.label(
                        RichText::new("相关条目")
                            .font(app_theme::bold_font(13.0))
                            .color(p.accent_text),
                    );
                    ui.label(
                        RichText::new("（点击胶囊浏览对应作品列表）")
                            .size(11.5)
                            .color(p.text_dim),
                    );
                });
                ui.add_space(6.0);
                let mut target_entity: Option<SearchEntity> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(7.0, 6.0);
                    for e in self.entities.iter().take(24).cloned().collect::<Vec<_>>() {
                        let label = format!("{} · {}", e.kind, e.name);
                        if ui_kit::chip_with(ui, Some(Icon::Tag), &label, false).clicked() {
                            target_entity = Some(e);
                        }
                    }
                });
                if let Some(e) = target_entity {
                    let url = e.href.clone();
                    self.navigate(
                        PageTarget::Url {
                            title: format!("{} {}", e.kind, e.name),
                            href: url,
                        },
                        true,
                    );
                }
            });
        }

        ui.add_space(8.0);
        if let Some(err) = self.list_error.clone() {
            self.draw_error_box(ui, &err, actions, false);
            return;
        }

        if self.list_items.is_empty() {
            if self.list_loading {
                ui_kit::MovieGrid::new(
                    ui.available_width(),
                    self.columns,
                    self.cfg.appearance.compact_grid,
                )
                .skeleton(ui);
            } else {
                if let Some(resp) = ui_kit::empty_state(
                    ui,
                    Icon::Film,
                    "没有找到影片卡片",
                    "可尝试更换关键字、改用「全部」搜索类型，或在结果页切换排序；也可到「App 数据中心 → 进阶搜索」按标签/字幕/可播放筛选。",
                    Some("载入内置样本预览界面效果（离线可用）"),
                ) {
                    if resp.clicked() {
                        self.load_demo_fixture();
                    }
                }
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("提示：离线样本可直接预览界面效果，不影响本地收藏配置")
                            .size(11.5)
                            .color(p.text_faint),
                    );
                });
            }
            return;
        }

        self.draw_movie_grid(ui, &self.list_items.clone(), actions);
    }

    pub(in crate::ui) fn goto_adjacent_page(&mut self, next: bool, _actions: &mut Vec<UiAction>) {
        let next_page = if next {
            self.page + 1
        } else {
            self.page.saturating_sub(1).max(1)
        };
        match &self.current_target {
            PageTarget::Home { .. } => {
                let t = PageTarget::Home { page: next_page };
                self.navigate(t, true);
            }
            PageTarget::Search {
                query,
                kind,
                filter,
                sort,
                ..
            } => {
                let t = PageTarget::Search {
                    query: query.clone(),
                    kind: kind.clone(),
                    filter: filter.clone(),
                    page: next_page,
                    sort: sort.clone(),
                };
                self.navigate(t, true);
            }
            PageTarget::Url { title, href } => {
                let new_url = parser::adjust_page_param(href, next_page);
                self.navigate(
                    PageTarget::Url {
                        title: title.clone(),
                        href: new_url,
                    },
                    true,
                );
            }
        }
    }

    pub(in crate::ui) fn draw_error_box(
        &mut self,
        ui: &mut Ui,
        err: &str,
        _actions: &mut Vec<UiAction>,
        is_detail: bool,
    ) {
        let p = ui_kit::pal();
        ui.add_space(14.0);
        let mut retry = false;
        let mut open_settings = false;
        let r = Frame::new()
            .fill(ui_kit::rgba_alpha(p.red, 26))
            .stroke(Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.red, 90)))
            .corner_radius(Rounding::same(12))
            .inner_margin(Margin::symmetric(18, 16))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let content_left = ui.cursor().min.x;
                let content_top = ui.cursor().min.y;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let (ic_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                            ui_kit::draw_icon(
                                ui.painter(),
                                ic_rect.center(),
                                20.0,
                                Icon::Info,
                                p.red,
                            );
                            ui.label(
                                RichText::new("请求未完成")
                                    .font(app_theme::bold_font(16.0))
                                    .color(p.red),
                            );
                            ui.label(
                                RichText::new("网络波动或登录态可能已失效")
                                    .size(12.0)
                                    .color(p.text_dim),
                            );
                        });
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(13.0).color(p.text));
                        ui.add_space(12.0);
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
                                retry = true;
                            }
                            ui.add_space(6.0);
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Settings),
                                "打开网络设置",
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                open_settings = true;
                            }
                        });
                    });
                });
                let bar_rect = egui::Rect::from_min_max(
                    egui::pos2(content_left - 10.0, content_top + 2.0),
                    egui::pos2(content_left - 6.5, ui.cursor().max.y - 2.0),
                );
                ui.painter().rect_filled(bar_rect, Rounding::same(2), p.red);
            });
        if retry {
            if is_detail {
                let u = if !self.pending_detail_url.is_empty() {
                    self.pending_detail_url.clone()
                } else if let Some(d) = &self.detail {
                    d.url.clone()
                } else {
                    String::new()
                };
                if !u.is_empty() {
                    self.open_detail_url(u, None);
                }
            } else {
                self.fetch_list(self.current_target.clone(), true);
            }
        }
        if open_settings {
            self.open_settings_at(SettingsTarget::Network);
        }
        let _ = r;
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui_kit::icon_widget(ui, Icon::Sparkles, 16.0, p.accent_text);
            if ui_kit::draw_action_button(
                ui,
                Some(Icon::Play),
                "离线预览界面效果（载入内置真实样本）",
                ui_kit::BtnKind::Secondary,
                true,
            )
            .on_hover_text("无需网络即可载入内置真实样本，预览界面与交互效果")
            .clicked()
            {
                self.load_demo_fixture();
            }
        });
        ui.add_space(10.0);
    }

    pub(in crate::ui) fn draw_movie_grid(
        &mut self,
        ui: &mut Ui,
        items: &[MovieSummary],
        actions: &mut Vec<UiAction>,
    ) {
        ScrollArea::vertical()
            .id_salt(("movie_grid", self.view, &self.current_target))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.draw_movie_grid_inner(ui, items, actions);
            });
    }

    pub(in crate::ui) fn draw_movie_grid_inner(
        &mut self,
        ui: &mut Ui,
        items: &[MovieSummary],
        actions: &mut Vec<UiAction>,
    ) {
        let ui_kit::MovieGrid {
            cols,
            gap,
            card_w,
            cover_h,
            card_h,
        } = ui_kit::MovieGrid::new(
            ui.available_width(),
            self.columns,
            self.cfg.appearance.compact_grid,
        );

        // 虚拟滚动（兼容父级 ScrollArea）：利用父滚动区的 clip_rect 计算可视行区间，
        // 不可见行用垂直占位空间跳过，只实例化屏幕内（含少量上下预取）的卡片。
        let rows = items.len().div_ceil(cols);
        let row_h = card_h + gap;
        let origin_y = ui.cursor().min.y;
        let clip = ui.clip_rect();
        let visible_top = (clip.min.y - origin_y).max(0.0);
        let visible_bottom = (clip.max.y - origin_y).max(0.0);
        let first_row = ((visible_top / row_h).floor() as usize)
            .saturating_sub(2)
            .min(rows);
        let last_row_excl = (((visible_bottom / row_h).ceil() as usize) + 2).min(rows);
        if first_row > 0 {
            ui.add_space(first_row as f32 * row_h);
        }
        for r in first_row..last_row_excl.max(first_row) {
            let start = r * cols;
            if start >= items.len() {
                break;
            }
            let mut index = start;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for c in 0..cols {
                    if index >= items.len() {
                        break;
                    }
                    if c > 0 {
                        ui.add_space(gap);
                    }
                    let m = items[index].clone();
                    let is_fav = self.library.is_favorite(&m.id)
                        || self.library.favorites.iter().any(|f| f.code == m.code);
                    self.draw_movie_card(ui, &m, card_w, cover_h, card_h, is_fav, actions);
                    index += 1;
                }
            });
            ui.add_space((gap - ui.spacing().item_spacing.y).max(0.0));
        }
        let tail_space = (rows.saturating_sub(last_row_excl)) as f32 * row_h;
        if tail_space > 0.0 {
            ui.add_space(tail_space);
        }
    }

    pub(in crate::ui) fn draw_movie_card(
        &mut self,
        ui: &mut Ui,
        m: &MovieSummary,
        w: f32,
        cover_h: f32,
        h: f32,
        is_fav: bool,
        actions: &mut Vec<UiAction>,
    ) {
        let p = ui_kit::pal();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
        let star_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 8.0 - 15.0, rect.top() + 8.0 + 15.0),
            Vec2::splat(30.0),
        );
        let star_id = Id::new(("card_fav", if m.id.is_empty() { &m.path } else { &m.id }));
        let star_resp = ui.interact(star_rect, star_id, Sense::click());
        let hovered = resp.hovered() || star_resp.hovered();

        // 悬浮时画柔和投影光晕
        if hovered {
            let shadow = rect.expand(2.0);
            ui.painter()
                .rect_filled(shadow, Rounding::same(14), ui_kit::rgba_alpha(p.accent, 26));
        }
        let bg = if hovered { p.card_hover } else { p.card };
        let border_stroke = if hovered {
            Stroke::new(1.5_f32, p.accent)
        } else {
            Stroke::new(1.0_f32, p.border)
        };
        ui.painter().rect_filled(rect, Rounding::same(12), bg);
        ui.painter().rect_stroke(
            rect,
            Rounding::same(12),
            border_stroke,
            egui::StrokeKind::Inside,
        );

        let cover_rect = egui::Rect::from_min_size(
            rect.min + Vec2::new(8.0, 8.0),
            Vec2::new((w - 16.0).max(40.0), cover_h.max(40.0)),
        );
        ui.painter()
            .rect_filled(cover_rect, Rounding::same(9), p.bg_input);
        let cover = if self.offline_demo {
            None
        } else {
            crate::image_cache::full_cover_url(&m.cover_url)
        };
        if let Some((tex, tw, th)) = self.images.request_with_fallback(
            &self.ctx,
            &self.cmd_tx,
            cover.as_deref().unwrap_or(&m.cover_url),
            &m.cover_url,
            &self.cfg.proxy,
            &self.cfg.base_url,
        ) {
            if tw < th {
                ui_kit::paint_image_fit(ui, cover_rect, &tex, 9);
            } else {
                ui_kit::paint_cover_crop(ui, cover_rect, &tex, tw, th, 9);
            }
        } else {
            let failed = matches!(
                self.images.entries.get(&m.cover_url),
                Some(ImgState::Failed(_))
            );
            let label = if failed {
                "封面加载失败"
            } else {
                "加载封面…"
            };
            ui.painter().text(
                cover_rect.center(),
                Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(11.5),
                p.text_faint,
            );
        }

        // 封面左上角多徽标（半透明深色底 + 高亮彩色文字）
        let dark_bg = ui_kit::rgba_alpha(Color32::BLACK, 185);
        let mut bx = cover_rect.left() + 6.0;
        let by = cover_rect.top() + 6.0;
        let max_bx = if is_fav || hovered {
            star_rect.left() - 4.0
        } else {
            cover_rect.right() - 4.0
        };
        let mut push_badge = |text: &str, fg: Color32| {
            let tw_est = text
                .chars()
                .map(|c| if c.is_ascii() { 7.0 } else { 12.0 })
                .sum::<f32>()
                + 16.0;
            if bx + tw_est <= max_bx {
                let bw = ui_kit::badge(ui.painter(), egui::pos2(bx, by), text, fg, dark_bg);
                bx += bw + 4.0;
            }
        };
        // 徽标底色一直是深色的，浅色主题也需要明亮的前景色。
        let badge_colors = if p.dark { p } else { app_theme::OBSIDIAN };
        if m.tags.iter().any(|t| t.contains("中字")) {
            push_badge("中字", Color32::from_rgb(110, 245, 165));
        }
        if m.magnets_count > 0 {
            push_badge(&format!("磁链 {}", m.magnets_count), badge_colors.blue);
        } else if m.has_magnet {
            push_badge("磁链", badge_colors.blue);
        }
        if m.can_play {
            push_badge("可播", badge_colors.purple);
        } else if m.tags.iter().any(|t| t.contains("高清")) {
            push_badge("HD", badge_colors.accent);
        }

        // 封面右下角评分小胶囊
        if let Some(score) = m.score {
            let txt = format!("{:.2}", score);
            let font = app_theme::bold_font(11.5);
            let tw_px = ui
                .painter()
                .layout_no_wrap(txt.clone(), font.clone(), ACCENT)
                .size()
                .x;
            let pill_w = tw_px + 30.0;
            let pill_h = 21.0;
            let pill_rect = egui::Rect::from_min_size(
                egui::pos2(
                    cover_rect.right() - pill_w - 7.0,
                    cover_rect.bottom() - pill_h - 7.0,
                ),
                Vec2::new(pill_w, pill_h),
            );
            ui.painter().rect_filled(
                pill_rect,
                Rounding::same(6),
                Color32::from_rgba_unmultiplied(0, 0, 0, 195),
            );
            ui_kit::draw_icon(
                ui.painter(),
                egui::pos2(pill_rect.left() + 11.5, pill_rect.center().y),
                12.5,
                Icon::StarFill,
                ACCENT,
            );
            ui.painter().text(
                egui::pos2(pill_rect.left() + 20.0, pill_rect.center().y - 7.0),
                Align2::LEFT_TOP,
                txt,
                font,
                Color32::from_rgb(255, 214, 120),
            );
        }

        // 右上角悬浮快捷收藏按钮（独立命中测试，点击直接 return 不触发卡片详情）
        if is_fav || hovered || star_resp.hovered() {
            let circle_bg = if is_fav {
                Color32::from_rgba_unmultiplied(24, 18, 8, 210)
            } else {
                Color32::from_rgba_unmultiplied(
                    0,
                    0,
                    0,
                    if star_resp.hovered() { 210 } else { 155 },
                )
            };
            ui.painter()
                .circle_filled(star_rect.center(), 14.0, circle_bg);
            let icon_col = if is_fav {
                ACCENT
            } else if star_resp.hovered() {
                Color32::from_rgb(255, 120, 150)
            } else {
                Color32::from_rgb(235, 238, 245)
            };
            ui_kit::draw_icon(
                ui.painter(),
                star_rect.center(),
                15.5,
                if is_fav { Icon::HeartFill } else { Icon::Heart },
                icon_col,
            );
        }
        if star_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            star_resp.clone().on_hover_text(if is_fav {
                "取消收藏"
            } else {
                "快速加入收藏"
            });
        }
        if star_resp.clicked() {
            actions.push(UiAction::ToggleFav(m.clone()));
            return;
        }

        // 信息区：番号行 + 2 行标题 + 底部元信息行
        let left = rect.left() + 11.0;
        let right = rect.right() - 11.0;
        let info_w = (right - left).max(40.0);
        let mut y = cover_rect.bottom() + 8.0;

        // 第一行：番号（粗体强调色） + 右侧日期
        let code_font = app_theme::bold_font(14.5);
        let code_text = layout_text_lines(ui, &m.code, code_font.clone(), info_w, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        let code_rect = ui.painter().text(
            egui::pos2(left, y),
            Align2::LEFT_TOP,
            code_text,
            code_font,
            p.accent_text,
        );
        let date_text = if m.maker.is_empty() && m.actors.is_empty() {
            String::new()
        } else if m.release_date.len() >= 10 {
            m.release_date.chars().skip(5).take(5).collect::<String>()
        } else {
            m.release_date.clone()
        };
        if !date_text.is_empty() {
            let date_font = egui::FontId::proportional(11.0);
            let dw = ui
                .painter()
                .layout_no_wrap(date_text.clone(), date_font.clone(), p.text_dim)
                .size()
                .x;
            if right - dw > code_rect.right() + 6.0 {
                ui.painter().text(
                    egui::pos2(right, y + 2.5),
                    Align2::RIGHT_TOP,
                    date_text,
                    date_font,
                    p.text_dim,
                );
            }
        }
        y += 23.0;

        // 第二、三行：标题最多 2 行（按字符宽度排版 + 省略号，不截半个字）
        let title_str = if m.title.trim().is_empty() {
            m.origin_title.clone()
        } else {
            m.title.clone()
        };
        let lines = layout_text_lines(ui, &title_str, egui::FontId::proportional(12.5), info_w, 2);
        let title_font = egui::FontId::proportional(12.5);
        for (i, line) in lines.iter().enumerate() {
            ui.painter().text(
                egui::pos2(left, y + i as f32 * 18.0),
                Align2::LEFT_TOP,
                line,
                title_font.clone(),
                p.text,
            );
        }
        y += 38.0;

        // 底部一行：片长 · 片商/演员
        let mut meta_parts: Vec<String> = Vec::new();
        if m.duration > 0 {
            meta_parts.push(format!("{}分", m.duration));
        }
        if !m.maker.is_empty() {
            meta_parts.push(m.maker.clone());
        } else if !m.actors.is_empty() {
            meta_parts.push(
                m.actors
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" / "),
            );
        } else if !m.release_date.is_empty() {
            meta_parts.push(m.release_date.clone());
        }
        if !meta_parts.is_empty() {
            let meta_str = meta_parts.join(" · ");
            let meta_lines =
                layout_text_lines(ui, &meta_str, egui::FontId::proportional(11.0), info_w, 1);
            ui.painter().text(
                egui::pos2(left, y),
                Align2::LEFT_TOP,
                meta_lines.first().cloned().unwrap_or_default(),
                egui::FontId::proportional(11.0),
                p.text_faint,
            );
        }

        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp.clone().on_hover_text(format!(
            "{}\n{}\n点击打开详情与磁力 · 右上角心形快速收藏",
            m.code,
            m.display_title()
        ));
        if resp.clicked() {
            actions.push(UiAction::OpenDetail(m.path.clone(), Some(m.clone())));
        }
    }
}

/// 基于 egui 排版引擎分行（自动按英文单词/中文断行规则折行），最多取 `max_lines` 行并在末尾补省略号 `…`。
pub(in crate::ui) fn layout_text_lines(
    ui: &Ui,
    text: &str,
    font_id: egui::FontId,
    max_w: f32,
    max_lines: usize,
) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let clean = text.replace(['\n', '\r'], " ");
    if clean.trim().is_empty() {
        return Vec::new();
    }
    let galley = ui.fonts(|f| f.layout(clean, font_id.clone(), Color32::WHITE, max_w.max(24.0)));
    let mut lines: Vec<String> = galley
        .rows
        .iter()
        .take(max_lines)
        .map(|r| r.text().trim_end().to_string())
        .collect();
    if galley.rows.len() > max_lines {
        if let Some(last) = lines.last_mut() {
            while last.chars().count() > 1 {
                let candidate = format!("{}…", last);
                let w = ui.fonts(|f| {
                    f.layout_no_wrap(candidate.clone(), font_id.clone(), Color32::WHITE)
                        .size()
                        .x
                });
                if w <= max_w {
                    break;
                }
                last.pop();
            }
            last.push('…');
        }
    }
    lines
}
