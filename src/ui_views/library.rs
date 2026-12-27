//! 从 ui.rs 拆出的 `library` 视图实现（同一 impl 块拆分，可访问 JavDbApp 私有字段）。
#![allow(clippy::all, dead_code, unused_variables, unused_mut)]

use super::super::*;

fn lib_row_frame(highlighted: bool) -> Frame {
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

fn lib_badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(Rounding::same(6))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(fg));
        });
}

fn lib_error_banner(ui: &mut Ui, prefix: &str, err: &str) {
    let p = ui_kit::pal();
    Frame::new()
        .fill(ui_kit::rgba_alpha(p.red, 20))
        .stroke(Stroke::new(1.0_f32, ui_kit::rgba_alpha(p.red, 80)))
        .corner_radius(Rounding::same(10))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui_kit::icon_widget(ui, Icon::Info, 16.0, p.red);
                ui.label(
                    RichText::new(format!("{prefix}{err}"))
                        .size(12.0)
                        .color(p.red),
                );
            });
        });
}

fn lib_section_title(ui: &mut Ui, icon: Icon, title: &str) {
    let p = ui_kit::pal();
    ui.horizontal(|ui| {
        ui_kit::icon_widget(ui, icon, 16.0, p.accent_text);
        ui.label(
            RichText::new(title)
                .font(crate::theme::bold_font(15.0))
                .color(p.text),
        );
    });
}

impl crate::ui::JavDbApp {
    pub(in crate::ui) fn draw_saved_movies(
        &mut self,
        ui: &mut Ui,
        actions: &mut Vec<UiAction>,
        favorites: bool,
    ) {
        ui_kit::page_header(
            ui,
            if favorites { Icon::Star } else { Icon::Clock },
            if favorites {
                "我的本地收藏"
            } else {
                "浏览历史"
            },
            if favorites {
                "存储在本地配置目录，可随时导出或取消"
            } else {
                "自动记录最近查看过的 200 部影片"
            },
            |ui| {
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Trash),
                    "清空",
                    ui_kit::BtnKind::Danger,
                    true,
                )
                .clicked()
                {
                    if favorites {
                        self.library.favorites.clear();
                    } else {
                        self.library.history.clear();
                    }
                    self.library.save();
                }
            },
        );
        // 个人评分筛选与排序工具条（与官方评分完全独立）
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("个人评分筛选：")
                    .size(12.0)
                    .color(ui_kit::pal().text_dim),
            );
            ComboBox::from_id_salt(("lib_rating_filter", favorites))
                .selected_text(match self.lib_rating_min_stars {
                    0 => "全部（含未打分）".to_string(),
                    1 => "已打分的（≥1 星）".to_string(),
                    n => format!("{n} 星及以上"),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.lib_rating_min_stars, 0, "全部（含未打分）");
                    ui.selectable_value(&mut self.lib_rating_min_stars, 1, "已打分的（≥1 星）");
                    ui.selectable_value(&mut self.lib_rating_min_stars, 3, "3 星及以上");
                    ui.selectable_value(&mut self.lib_rating_min_stars, 4, "4 星及以上");
                    ui.selectable_value(&mut self.lib_rating_min_stars, 5, "5 星满分");
                });
            ui.add_space(12.0);
            ui.label(
                RichText::new("排序：")
                    .size(12.0)
                    .color(ui_kit::pal().text_dim),
            );
            ComboBox::from_id_salt(("lib_rating_sort", favorites))
                .selected_text(match self.lib_rating_sort {
                    1 => "个人评分：高 → 低",
                    2 => "个人评分：低 → 高",
                    _ => "默认顺序",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.lib_rating_sort, 0, "默认顺序");
                    ui.selectable_value(&mut self.lib_rating_sort, 1, "个人评分：高 → 低");
                    ui.selectable_value(&mut self.lib_rating_sort, 2, "个人评分：低 → 高");
                });
            let rated_cnt = self.library.ratings.len();
            ui.label(
                RichText::new(format!("（共 {rated_cnt} 部已打个人评分）"))
                    .size(11.5)
                    .color(ui_kit::pal().text_faint),
            );
        });
        ui.add_space(6.0);
        let mut items = if favorites {
            self.library.favorites.clone()
        } else {
            self.library.history.clone()
        };
        for m in &mut items {
            self.meta_overrides.apply_to_summary(m);
        }
        if self.lib_rating_min_stars > 0 {
            let min_s = self.lib_rating_min_stars;
            items.retain(|m| self.library.personal_rating_for_movie(m) >= min_s);
        }
        if self.lib_rating_sort != 0 {
            let asc = self.lib_rating_sort == 2;
            let lib_ref = &self.library;
            items.sort_by(|a, b| {
                let ra = lib_ref.personal_rating_for_movie(a);
                let rb = lib_ref.personal_rating_for_movie(b);
                if asc {
                    ra.cmp(&rb)
                } else {
                    rb.cmp(&ra)
                }
            });
        }
        if items.is_empty() {
            ui_kit::empty_state(
                ui,
                if favorites { Icon::Star } else { Icon::Clock },
                if favorites {
                    "没有符合当前个人评分筛选的收藏"
                } else {
                    "没有符合当前个人评分筛选的历史"
                },
                "可尝试把上方「个人评分筛选」改回「全部（含未打分）」。",
                None,
            );
            return;
        }
        self.draw_movie_grid(ui, &items, actions);
    }

    pub(in crate::ui) fn draw_saved_magnets(&mut self, ui: &mut Ui, _actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        let has_items = !self.library.magnets.is_empty();
        ui_kit::page_header(
            ui,
            Icon::Magnet,
            &format!("磁力收藏 ({})", self.library.magnets.len()),
            "收藏常用磁力链接，支持一键复制、导出 TXT、推送 115 离线与下载",
            |ui| {
                let all_urls: Vec<String> =
                    self.library.magnets.iter().map(|m| m.url.clone()).collect();
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Copy),
                    "复制全部",
                    ui_kit::BtnKind::Secondary,
                    has_items,
                )
                .clicked()
                {
                    self.copy_text(all_urls.join("\n"), "已复制收藏的全部磁力");
                }
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Download),
                    "导出 TXT…",
                    ui_kit::BtnKind::Secondary,
                    has_items,
                )
                .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name("javdb_magnets.txt")
                        .save_file()
                    {
                        if std::fs::write(&path, all_urls.join("\r\n")).is_ok() {
                            self.toast(format!("已导出到 {}", path.display()));
                        }
                    }
                }
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Trash),
                    "清空收藏",
                    ui_kit::BtnKind::Danger,
                    has_items,
                )
                .clicked()
                {
                    self.library.magnets.clear();
                    self.library.save();
                }
            },
        );
        let magnets = self.library.magnets.clone();
        if magnets.is_empty() {
            ui_kit::empty_state(
                ui,
                Icon::Magnet,
                "尚未收藏磁力",
                "在影片详情页点击磁力条目右侧的「收藏」即可加入",
                None,
            );
            return;
        }
        let mut remove_url: Option<String> = None;
        ScrollArea::vertical().show(ui, |ui| {
            for m in &magnets {
                lib_row_frame(false).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(format!("[{}] {}", m.movie_code, m.magnet_name))
                                    .font(crate::theme::bold_font(13.0))
                                    .color(p.text),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(format!("{} · {}", m.size_label, m.movie_title))
                                    .size(12.0)
                                    .color(p.text_dim),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Trash),
                                "删除",
                                ui_kit::BtnKind::Danger,
                                true,
                            )
                            .clicked()
                            {
                                remove_url = Some(m.url.clone());
                            }
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Download),
                                "磁力下载",
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                let _ = open::that(&m.url);
                            }
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Cloud),
                                "推送115",
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                self.open_offline_push_single(&m.url);
                            }
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Copy),
                                "复制链接",
                                ui_kit::BtnKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                self.copy_text(m.url.clone(), "已复制磁力");
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
        if let Some(u) = remove_url {
            self.library.remove_magnet(&u);
        }
    }

    pub(in crate::ui) fn draw_cloud(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        ui_kit::page_header(
            ui,
            Icon::Cloud,
            "云端资料库",
            "同步 JavDB 云端清单、想看、看过与收藏条目（需登录 Cookie）",
            |ui| {
                if self.cloud_loading {
                    ui.spinner();
                }
                if ui_kit::draw_action_button(
                    ui,
                    Some(Icon::Refresh),
                    "刷新",
                    ui_kit::BtnKind::Secondary,
                    !self.cloud_loading && !self.cloud_page_path.is_empty(),
                )
                .clicked()
                    && !self.cloud_loading
                    && !self.cloud_page_path.is_empty()
                {
                    let p = self.cloud_page_path.clone();
                    self.load_cloud_url(&p);
                }
                if self.cloud_list_detail.is_some() {
                    if ui_kit::draw_action_button(
                        ui,
                        Some(Icon::ArrowLeft),
                        "返回我的清单列表",
                        ui_kit::BtnKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        self.open_cloud_section(CloudSection::Lists);
                    }
                }
            },
        );

        ui_kit::soft_card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let sec_icons = [
                    (CloudSection::Lists, Icon::Layers),
                    (CloudSection::WantWatch, Icon::Bookmark),
                    (CloudSection::Watched, Icon::Check),
                    (CloudSection::Recent, Icon::Clock),
                    (CloudSection::Actors, Icon::Users),
                    (CloudSection::Series, Icon::Film),
                    (CloudSection::Makers, Icon::Box),
                    (CloudSection::Codes, Icon::Tag),
                ];
                for (sec, ic) in sec_icons {
                    let sel = self.cloud_section == sec && self.cloud_list_detail.is_none();
                    if ui_kit::chip_with(ui, Some(ic), sec.label(), sel).clicked() {
                        self.open_cloud_section(sec);
                    }
                }
            });
            if self.cloud_list_detail.is_some() {
                ui.add_space(4.0);
                if let Some((_, name)) = &self.cloud_list_detail {
                    ui.label(
                        RichText::new(format!("清单：{name}"))
                            .size(13.0)
                            .font(crate::theme::bold_font(13.0))
                            .color(p.accent_text),
                    );
                }
            }
        });
        ui.add_space(10.0);

        if let Some(err) = self.cloud_error.clone() {
            ui_kit::section_card(
                ui,
                Icon::Info,
                "云端数据加载失败",
                "",
                |ui| {},
                |ui| {
                    ui.label(RichText::new(err).size(12.5).color(p.red));
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Refresh),
                            "重试",
                            ui_kit::BtnKind::Primary,
                            !self.cloud_page_path.is_empty(),
                        )
                        .clicked()
                            && !self.cloud_page_path.is_empty()
                        {
                            let p = self.cloud_page_path.clone();
                            self.load_cloud_url(&p);
                        }
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Settings),
                            "去设置 Cookie 登录态",
                            ui_kit::BtnKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            self.settings_draft = self.cfg.clone();
                            self.cookie_draft = self.cfg.cookie_plain();
                            self.view = View::Settings;
                        }
                    });
                },
            );
            return;
        }

        if self.cloud_page.is_none() && self.cloud_loading {
            ui_kit::card_frame().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    ui.spinner();
                    ui.add_space(8.0);
                    ui.label(RichText::new("正在从 JavDB 读取你的云端资料…").color(p.text_dim));
                    ui.add_space(40.0);
                });
            });
            return;
        }

        let Some(cp) = self.cloud_page.clone() else {
            ui_kit::empty_state(
                ui,
                Icon::Cloud,
                "暂无云端数据",
                "点击右上角「刷新」或上方分类重新加载",
                None,
            );
            return;
        };

        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // 清单列表模式
            if self.cloud_list_detail.is_none() && !cp.lists.is_empty() {
                lib_section_title(ui, Icon::Layers, &format!("我的云端清单（{} 个）", cp.lists.len()));
                ui.label(RichText::new("点击「打开清单」浏览清单内影片；清单内容修改会实时同步到 JavDB 账号。").size(12.0).color(p.text_dim));
                ui.add_space(8.0);
                for item in &cp.lists {
                    lib_row_frame(false).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&item.name).font(crate::theme::bold_font(15.0)).color(p.text));
                                ui.label(RichText::new(&item.meta).size(12.0).color(p.text_dim));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui_kit::draw_action_button(ui, Some(Icon::Folder), "打开清单", ui_kit::BtnKind::Primary, true).clicked() {
                                    self.cloud_list_detail = Some((item.id.clone(), item.name.clone()));
                                    self.cloud_select_mode = false;
                                    self.cloud_selected.clear();
                                    self.load_cloud_url(&item.url);
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::Sliders), "重命名", ui_kit::BtnKind::Secondary, true).clicked() {
                                    self.renaming_list = Some(item.id.clone());
                                    self.rename_input = item.name.clone();
                                }
                            });
                        });
                        if self.renaming_list.as_deref() == Some(item.id.as_str()) {
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("新名称:").size(12.0).color(p.text_dim));
                                ui.add(TextEdit::singleline(&mut self.rename_input).desired_width(260.0));
                                if ui_kit::draw_action_button(ui, Some(Icon::Check), "保存", ui_kit::BtnKind::Primary, !self.cloud_action_busy).clicked() {
                                    self.send_cloud_action(crate::client::CloudActionKind::RenameList {
                                        list_id: item.id.clone(),
                                        name: self.rename_input.clone(),
                                    });
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::X), "取消", ui_kit::BtnKind::Ghost, true).clicked() {
                                    self.renaming_list = None;
                                }
                            });
                        }
                    });
                    ui.add_space(8.0);
                }
            }

            // 影片网格 / 批量管理
            if !cp.movies.is_empty() {
                lib_row_frame(false).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        lib_badge(ui, &format!("共 {} 部影片", cp.movies.len()), p.accent_text, p.accent_soft);
                        ui.checkbox(&mut self.cloud_select_mode, "批量管理/移出");
                        if self.cloud_select_mode {
                            if ui_kit::draw_action_button(ui, None, "全选本页", ui_kit::BtnKind::Secondary, true).clicked() {
                                for m in &cp.movies {
                                    self.cloud_selected.insert(m.id.clone());
                                }
                            }
                            if ui_kit::draw_action_button(ui, None, "清空选择", ui_kit::BtnKind::Secondary, true).clicked() {
                                self.cloud_selected.clear();
                            }
                            let count = self.cloud_selected.len();
                            if ui_kit::draw_action_button(
                                ui,
                                Some(Icon::Trash),
                                &format!("从云端移除选中 ({count})"),
                                ui_kit::BtnKind::Danger,
                                count > 0 && !cp.batch_url.is_empty() && !self.cloud_action_busy,
                            )
                            .clicked()
                            {
                                let ids: Vec<String> = cp
                                    .movies
                                    .iter()
                                    .filter(|m| self.cloud_selected.contains(&m.id))
                                    .map(|m| m.id.clone())
                                    .collect();
                                let confirm = if cp.batch_confirm.is_empty() {
                                    "确定要移除选中的 __N__ 项吗？".to_string()
                                } else {
                                    cp.batch_confirm.clone()
                                };
                                self.pending_remove = Some((
                                    cp.batch_url.clone(),
                                    cp.batch_kind.clone(),
                                    cp.batch_list_id.clone(),
                                    confirm,
                                    ids,
                                ));
                            }
                        }
                    });
                });
                ui.add_space(8.0);

                if self.cloud_select_mode {
                    for m in &cp.movies {
                        let checked = self.cloud_selected.contains(&m.id);
                        lib_row_frame(checked).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let mut chk = checked;
                                if ui.checkbox(&mut chk, "").changed() {
                                    if chk {
                                        self.cloud_selected.insert(m.id.clone());
                                    } else {
                                        self.cloud_selected.remove(&m.id);
                                    }
                                }
                                ui.label(RichText::new(&m.code).font(crate::theme::bold_font(12.5)).color(p.accent_text));
                                ui.label(RichText::new(truncate_chars(&m.title, 60)).size(12.5).color(p.text));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui_kit::draw_action_button(ui, Some(Icon::ChevronRight), "查看详情", ui_kit::BtnKind::Secondary, true).clicked() {
                                        actions.push(UiAction::OpenDetail(m.path.clone(), Some(m.clone())));
                                    }
                                });
                            });
                        });
                        ui.add_space(5.0);
                    }
                } else {
                    self.draw_movie_grid_inner(ui, &cp.movies, actions);
                }

                if cp.next_href.is_some() {
                    ui.add_space(10.0);
                    if ui_kit::draw_action_button(ui, Some(Icon::ChevronRight), "下一页", ui_kit::BtnKind::Secondary, true).clicked() {
                        if let Some(n) = cp.next_href {
                            self.load_cloud_url(&n);
                        }
                    }
                }
            }

            // 实体收藏（演员 / 番号 / 系列 / 片商）
            if !cp.entities.is_empty() {
                ui.label(RichText::new(format!("共 {} 个收藏条目（点击在客户端内浏览）", cp.entities.len())).size(12.0).color(p.text_dim));
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for e in &cp.entities {
                        if ui_kit::chip(ui, &e.name, false).clicked() {
                            self.navigate(
                                PageTarget::Url {
                                    title: e.name.clone(),
                                    href: e.url.clone(),
                                },
                                true,
                            );
                        }
                    }
                });
            }

            if cp.lists.is_empty() && cp.movies.is_empty() && cp.entities.is_empty() {
                if self.cfg.cookie_plain().is_empty() {
                    let resp = ui_kit::empty_state(ui, Icon::Cloud, "该分类暂无内容或未登录", "当前分类下暂时没有内容（或 Cookie 无查看权限），登录 Cookie 后即可查看完整云端资料", Some("去填入登录 Cookie"));
                    if resp.map(|r| r.clicked()).unwrap_or(false) {
                        self.settings_draft = self.cfg.clone();
                        self.cookie_draft = self.cfg.cookie_plain();
                        self.view = View::Settings;
                    }
                } else {
                    ui_kit::empty_state(ui, Icon::Cloud, "该分类暂无内容", "该分类下暂时没有内容，可切换其他云端分类查看", None);
                }
            }
        });
    }

    pub(in crate::ui) fn draw_cloud_modals(&mut self, ctx: &Context) {
        // 存入云端清单弹窗
        if self.show_list_modal {
            let mut open = true;
            let mut close_now = false;
            Window::new("存入云端清单")
                .open(&mut open)
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(480.0)
                .show(ctx, |ui| {
                    let p = ui_kit::pal();
                    if let Some(d) = &self.detail {
                        ui_kit::soft_card_frame().show(ui, |ui| {
                            ui.label(RichText::new(format!("影片：{} · {}", d.code, truncate_chars(&d.title, 36))).font(crate::theme::bold_font(13.0)).color(p.text));
                            ui.label(RichText::new("勾选即保存到对应清单，取消勾选即从该清单移出（同步到 JavDB 账号）").size(11.5).color(p.text_dim));
                        });
                    }
                    ui.add_space(8.0);

                    if self.list_options_loading {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("正在获取云端清单状态…").color(p.text_dim));
                        });
                    }
                    if let Some(err) = self.list_options_error.clone() {
                        lib_error_banner(ui, "", &err);
                        if ui_kit::draw_action_button(ui, Some(Icon::Refresh), "重新加载清单", ui_kit::BtnKind::Secondary, true).clicked() {
                            self.request_list_options();
                        }
                    }

                    let mut toggled: Option<ListOption> = None;
                    ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                        for opt in self.list_options.iter().cloned().collect::<Vec<_>>() {
                            lib_row_frame(opt.checked).show(ui, |ui| {
                                let mut chk = opt.checked;
                                if ui.checkbox(&mut chk, RichText::new(&opt.label).size(13.0).color(p.text)).changed() {
                                    toggled = Some(ListOption {
                                        checked: chk,
                                        ..opt.clone()
                                    });
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
                    if let Some(t) = toggled {
                        // 乐观更新本地勾选，服务端结果回来后自动重刷核对
                        for o in self.list_options.iter_mut() {
                            if o.list_id == t.list_id {
                                o.checked = t.checked;
                            }
                        }
                        self.send_cloud_action(crate::client::CloudActionKind::ToggleList {
                            video_id: t.video_id,
                            list_id: t.list_id,
                            checked: t.checked,
                        });
                    }
                    if self.list_options.is_empty() && !self.list_options_loading && self.list_options_error.is_none() {
                        ui.label(RichText::new("尚未创建清单，可在下方新建一个：").size(12.0).color(p.text_dim));
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.new_list_name)
                                .desired_width(250.0)
                                .hint_text("输入新清单名称…"),
                        );
                        if ui_kit::draw_action_button(ui, Some(Icon::Plus), "创建并加入", ui_kit::BtnKind::Primary, !self.new_list_name.trim().is_empty() && !self.cloud_action_busy)
                            .clicked()
                        {
                            if let Some(d) = &self.detail {
                                self.send_cloud_action(crate::client::CloudActionKind::CreateList {
                                    name: self.new_list_name.clone(),
                                    video_id: d.id.clone(),
                                });
                            }
                        }
                        if self.cloud_action_busy {
                            ui.spinner();
                        }
                    });
                    ui.add_space(8.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui_kit::draw_action_button(ui, None, "关闭", ui_kit::BtnKind::Secondary, true).clicked() {
                            close_now = true;
                        }
                    });
                });
            if !open || close_now {
                self.show_list_modal = false;
            }
        }

        // 云端移除二次确认弹窗
        if let Some((batch_url, kind, list_id, confirm, ids)) = self.pending_remove.clone() {
            let mut open = true;
            let mut do_exec = false;
            let mut cancel = false;
            Window::new("确认云端移除")
                .open(&mut open)
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(420.0)
                .show(ctx, |ui| {
                    let p = ui_kit::pal();
                    let msg = confirm.replace("__N__", &ids.len().to_string());
                    ui_kit::soft_card_frame().show(ui, |ui| {
                        ui.label(
                            RichText::new(msg)
                                .size(14.5)
                                .font(crate::theme::bold_font(14.5))
                                .color(p.accent_text),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("此操作会直接修改 JavDB 云端账号数据，不可撤销。")
                                .size(12.0)
                                .color(p.text_dim),
                        );
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui_kit::draw_action_button(
                            ui,
                            Some(Icon::Trash),
                            "确认移除",
                            ui_kit::BtnKind::Danger,
                            true,
                        )
                        .clicked()
                        {
                            do_exec = true;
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
                            cancel = true;
                        }
                    });
                });
            if do_exec {
                self.send_cloud_action(crate::client::CloudActionKind::BatchRemove {
                    batch_url,
                    kind,
                    list_id,
                    ids,
                });
                self.pending_remove = None;
            } else if !open || cancel {
                self.pending_remove = None;
            }
        }
    }

    pub(in crate::ui) fn draw_subs(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let unread = self.subs.unread_count();
            ui_kit::page_header(ui, Icon::BellRing, "订阅追更", "订阅演员 / 系列 / 片商 / 标签 / 关键词，定时检查列表第一页的新片并提醒", |ui| {
                if unread > 0 && ui_kit::draw_action_button(ui, Some(Icon::Check), "全部标为已读", ui_kit::BtnKind::Secondary, true).clicked() {
                    self.subs.mark_all_read();
                    self.subs.save();
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Refresh), "立即检查更新", ui_kit::BtnKind::Primary, !self.subs_loading).clicked() {
                    self.request_subs_poll(true);
                }
            });

            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("添加订阅:").size(12.5).color(p.text_dim));
                    ComboBox::from_id_salt("sub_kind")
                        .width(110.0)
                        .selected_text(self.sub_input_kind.label())
                        .show_ui(ui, |ui| {
                            for k in SubKind::all() {
                                ui.selectable_value(&mut self.sub_input_kind, k.clone(), k.label());
                            }
                        });
                    let hint = match self.sub_input_kind {
                        SubKind::Keyword => "关键词，例如 ABP / 女仆 / 某演员名",
                        _ => "粘贴站内列表链接（/actors/xxx 或 https://javdb.com/actors/xxx）",
                    };
                    let resp = ui.add(TextEdit::singleline(&mut self.sub_input).desired_width(380.0).hint_text(hint));
                    if ui_kit::draw_action_button(ui, Some(Icon::Plus), "添加", ui_kit::BtnKind::Primary, true).clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        self.add_sub_from_input();
                    }
                    if self.subs_loading {
                        ui.spinner();
                        ui.label(RichText::new("检查中…").size(11.5).color(p.text_dim));
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new("提示：影片详情页的「演员 / 系列 / 片商」旁有「＋订阅」，标签旁有「通知」图标；关键词订阅检查搜索结果第一页。").size(11.0).color(p.text_dim));
            });
            ui.add_space(8.0);

            if let Some(msg) = &self.subs_last_result {
                if !msg.is_empty() {
                    ui.label(RichText::new(format!("上次检查：{msg}")).size(12.0).color(p.text_dim));
                }
            }
            if !self.subs.subs.is_empty() && !self.cfg.subs.auto_poll {
                Frame::new()
                    .fill(ui_kit::rgba_alpha(p.accent, 20))
                    .corner_radius(Rounding::same(8))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.label(RichText::new("自动检查已关闭（可在「设置与登录 → 订阅追更」开启，或手动点「立即检查更新」）").size(11.5).color(p.accent_text));
                    });
            }

            ui.add_space(12.0);
            lib_section_title(ui, Icon::Sparkles, &format!("新片提醒 ({})", self.subs.notices.len()));
            ui.add_space(6.0);
            if self.subs.notices.is_empty() {
                ui_kit::empty_state(ui, Icon::Bell, "暂无新片提醒", "首次检查只建立基线，之后出现的新片会显示在这里并弹出 Windows 通知", None);
            } else {
                let notices = self.subs.notices.clone();
                let mut toggled: Vec<String> = Vec::new();
                let mut removed_sub: Option<String> = None;
                for n in &notices {
                    lib_row_frame(!n.read).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(96.0, 64.0), Sense::click());
                            ui.painter().rect_filled(rect, Rounding::same(8), p.bg_hover_soft);
                            if let Some((tex, tw, th)) = self.images.request(
                                &self.ctx,
                                &self.cmd_tx,
                                &n.movie.cover_url,
                                &self.cfg.proxy,
                                &self.cfg.base_url,
                            ) {
                                ui_kit::paint_cover_crop(ui, rect, &tex, tw, th, 8);
                            }
                            if resp.clicked() {
                                actions.push(UiAction::OpenDetail(n.movie.path.clone(), Some(n.movie.clone())));
                            }
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(format!("[{}] {}", n.sub_label, n.movie.code)).strong().color(p.accent_text));
                                    if !n.read {
                                        lib_badge(ui, "NEW", p.on_accent, p.accent);
                                    }
                                    if !n.movie.release_date.is_empty() {
                                        ui.label(RichText::new(&n.movie.release_date).size(11.0).color(p.text_dim));
                                    }
                                    if n.movie.has_magnet {
                                        let mag_label = if n.movie.magnets_count > 0 {
                                            format!("含磁链 {}", n.movie.magnets_count)
                                        } else {
                                            "含磁链".to_string()
                                        };
                                        lib_badge(ui, &mag_label, p.green, ui_kit::rgba_alpha(p.green, 24));
                                    }
                                    if let Some(sc) = n.movie.score {
                                        ui.label(RichText::new(format!("{sc:.1} 分")).size(11.0).color(p.text_dim));
                                    }
                                });
                                ui.add_space(3.0);
                                ui.label(RichText::new(truncate_chars(&n.movie.title, 76)).size(12.5).color(p.text));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui_kit::draw_action_button(ui, Some(Icon::ChevronRight), "打开详情", ui_kit::BtnKind::Secondary, true).clicked() {
                                    actions.push(UiAction::OpenDetail(n.movie.path.clone(), Some(n.movie.clone())));
                                }
                                if ui_kit::draw_action_button(ui, None, if n.read { "标为未读" } else { "标为已读" }, ui_kit::BtnKind::Ghost, true).clicked() {
                                    toggled.push(n.id.clone());
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::X), "取消订阅", ui_kit::BtnKind::Danger, true).clicked() {
                                    removed_sub = Some(n.sub_id.clone());
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
                for id in &toggled {
                    if let Some(n) = self.subs.notices.iter().find(|n| n.id == *id) {
                        let was_read = n.read;
                        if was_read {
                            self.subs.mark_unread(id);
                        } else {
                            self.subs.mark_read(id);
                        }
                    }
                }
                let had_removed = removed_sub.is_some();
                if let Some(sid) = removed_sub {
                    self.subs.unsubscribe(&sid);
                }
                if !toggled.is_empty() || had_removed {
                    self.subs.save();
                }
            }

            ui.add_space(14.0);
            lib_section_title(ui, Icon::List, &format!("我的订阅 ({})", self.subs.subs.len()));
            ui.add_space(6.0);
            if self.subs.subs.is_empty() {
                ui_kit::empty_state(ui, Icon::List, "还没有订阅", "可在详情页点「＋订阅」，或在上方输入关键词 / 链接添加订阅", None);
            } else {
                let subs_list = self.subs.subs.clone();
                let mut unsub: Option<String> = None;
                let mut check_one: Option<(String, String)> = None; // (sub_id, href)
                let mut go_url: Option<(String, String)> = None;
                let mut rule_edits: Vec<(String, crate::subs::Subscription)> = Vec::new();
                for s in &subs_list {
                    lib_row_frame(false).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(&s.label).font(crate::theme::bold_font(13.5)).color(p.text));
                                    lib_badge(ui, s.kind.label(), p.accent_text, p.accent_soft);
                                    if s.initialized {
                                        let last = if s.last_ok_at > 0 { fmt_ts(s.last_ok_at) } else { "—".to_string() };
                                        ui.label(RichText::new(format!("已见过 {} 部 · 上次成功 {last}", s.seen.len())).size(11.0).color(p.text_dim));
                                    } else {
                                        lib_badge(ui, "等待首次检查（建立基线）", p.accent_text, p.accent_soft);
                                    }
                                });
                                ui.label(RichText::new(&s.href).size(11.0).color(p.text_faint));
                                if !s.last_error.is_empty() {
                                    ui.label(RichText::new(format!("⚠ {}", truncate_chars(&s.last_error, 90))).size(11.0).color(p.red));
                                }
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui_kit::draw_action_button(ui, Some(Icon::X), "取消订阅", ui_kit::BtnKind::Danger, true).clicked() {
                                    unsub = Some(s.id.clone());
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::External), "浏览", ui_kit::BtnKind::Secondary, true).clicked() {
                                    go_url = Some((s.label.clone(), s.href.clone()));
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::Refresh), "检查", ui_kit::BtnKind::Secondary, true).clicked() {
                                    check_one = Some((s.id.clone(), String::new()));
                                }
                            });
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        // 自动下载规则编辑（绑定该订阅自身的过滤条件）
                        let mut edited_rule: Option<(String, crate::subs::Subscription)> = None;
                        let sub_id = s.id.clone();
                        let mut draft = s.clone();
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            let mut auto_on = draft.auto_dl_enabled;
                            if ui.checkbox(&mut auto_on, "自动下载此订阅新片").on_hover_text("新片出现时自动抓详情，挑质量评分最高且符合下方条件的磁链发送到下载器").changed() {
                                draft.auto_dl_enabled = auto_on;
                            }
                            ui.checkbox(&mut draft.auto_dl_only_magnet, "仅含磁链");
                            ui.checkbox(&mut draft.auto_dl_only_cn, "仅中字");
                            ui.checkbox(&mut draft.auto_dl_only_4k, "4K 优先").on_hover_text("有 4K 时优先 4K，否则退到 1080p");
                            ui.label(RichText::new("最低质量分:").size(11.5).color(p.text_dim));
                            ui.add(egui::DragValue::new(&mut draft.auto_dl_min_score).range(0..=100));
                            ui.label(RichText::new("体积 GB:").size(11.5).color(p.text_dim));
                            ui.add(egui::DragValue::new(&mut draft.auto_dl_min_size_gb).speed(0.5).range(0.0..=100.0));
                            ui.label("~");
                            ui.add(egui::DragValue::new(&mut draft.auto_dl_max_size_gb).speed(0.5).range(0.0..=100.0));
                            ui.label(RichText::new("(0=不限)").size(10.5).color(p.text_dim));
                            edited_rule = Some((sub_id, draft));
                        });
                        if let Some((sid, draft)) = edited_rule {
                            let changed = draft.auto_dl_enabled != s.auto_dl_enabled
                                || draft.auto_dl_only_magnet != s.auto_dl_only_magnet
                                || draft.auto_dl_only_cn != s.auto_dl_only_cn
                                || draft.auto_dl_only_4k != s.auto_dl_only_4k
                                || draft.auto_dl_min_score != s.auto_dl_min_score
                                || (draft.auto_dl_min_size_gb - s.auto_dl_min_size_gb).abs() > 1e-6
                                || (draft.auto_dl_max_size_gb - s.auto_dl_max_size_gb).abs() > 1e-6;
                            if changed {
                                rule_edits.push((sid, draft));
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
                let had_rule_edits = !rule_edits.is_empty();
                for (sid, draft) in rule_edits {
                    if let Some(s) = self.subs.subs.iter_mut().find(|s| s.id == sid) {
                        *s = draft;
                    }
                }
                if had_rule_edits {
                    self.subs.save();
                }
                if let Some(id) = unsub {
                    self.subs.unsubscribe(&id);
                    self.subs.save();
                }
                if let Some(t) = check_one {
                    self.request_subs_poll_for_ids(vec![t.0], true);
                }
                if let Some((label, href)) = go_url {
                    self.navigate(PageTarget::Url { title: label, href }, true);
                }
                // 自动下载全局状态与日志
                if self.cfg.auto_download.enabled || !self.auto_dl_summary.is_empty() {
                    ui.add_space(8.0);
                    let summary = self.auto_dl_summary.clone();
                    let enabled = self.cfg.auto_download.enabled;
                    let daily_limit = self.cfg.auto_download.daily_limit;
                    let logs = self.index.as_ref().map(|idx| idx.recent_auto_downloads(15)).unwrap_or_default();
                    ui_kit::section_card(ui, Icon::Settings, "自动下载运行状态", "", |ui| {}, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            lib_badge(
                                ui,
                                if enabled { "已开启" } else { "未开启（设置 → 自动下载）" },
                                if enabled { p.green } else { p.text_dim },
                                if enabled { ui_kit::rgba_alpha(p.green, 24) } else { p.bg_hover_soft },
                            );
                            ui.label(RichText::new(format!("今日上限 {} 部 · {}", daily_limit, summary)).size(12.0).color(p.text_dim));
                        });
                        ui.add_space(6.0);
                        for l in logs {
                            let col = match l.status.as_str() {
                                "sent" => p.green,
                                "skipped" => p.accent_text,
                                _ => p.red,
                            };
                            ui.label(RichText::new(format!("{} [{}] {} · {}（{}）", fmt_ts(l.ts as u64), l.sub_label, l.code, l.detail, l.status)).size(11.0).color(col));
                        }
                    });
                }
            }
        });
    }

    pub(in crate::ui) fn draw_downloads(&mut self, ui: &mut Ui, _actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui_kit::page_header(ui, Icon::Download, "下载管理", &format!("下载器：{}", self.cfg.download.client_label()), |ui| {
                if self.download_refreshing {
                    ui.spinner();
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Refresh), "刷新进度", ui_kit::BtnKind::Primary, self.cfg.download.enabled() && !self.download_refreshing).clicked() {
                    self.refresh_downloads(true);
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Settings), "下载器设置", ui_kit::BtnKind::Secondary, true).clicked() {
                    self.open_settings_page();
                }
            });
            if !self.cfg.download.enabled() {
                let resp = ui_kit::empty_state(
                    ui,
                    Icon::Download,
                    "尚未启用下载器",
                    "请到「设置与登录 → 下载器集成」选择 qBittorrent（Web API v2）或 aria2（JSON-RPC），填入地址与密码后保存。启用后详情页每条磁链旁会出现「发送下载」按钮，完成后可自动重命名并生成 NFO / 海报。",
                    Some("去设置启用下载器"),
                );
                if resp.map(|r| r.clicked()).unwrap_or(false) {
                    self.open_settings_page();
                }
                return;
            }
            // 自动下载全局开关摘要
            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let mut auto_on = self.cfg.auto_download.enabled;
                    if ui.checkbox(&mut auto_on, "订阅自动下载（总开关）").changed() {
                        self.cfg.auto_download.enabled = auto_on;
                        self.settings_draft.auto_download.enabled = auto_on;
                        let _ = save_config(&self.cfg);
                    }
                    ui.label(RichText::new(format!("今日上限 {} 部 · 过滤规则在「订阅追更」中按订阅单独设置", self.cfg.auto_download.daily_limit)).size(11.5).color(p.text_dim));
                });
            });
            ui.add_space(6.0);
            if let Some(e) = &self.download_last_error {
                lib_error_banner(ui, "刷新失败：", e);
            }
            if let Some(m) = &self.download_last_msg {
                ui.label(RichText::new(m).size(11.5).color(p.text_dim));
            }
            ui.label(RichText::new("提示：停留在本页时每 5 秒自动刷新；后台有活跃任务时每 30 秒刷新。重命名 / NFO / 海报仅对保存目录在本机可访问的任务生效。").size(11.0).color(p.text_dim));
            ui.add_space(8.0);
            let rows = self.downloads.clone();
            if rows.is_empty() {
                ui_kit::empty_state(ui, Icon::Download, "暂无下载记录", "到影片详情页的磁力列表点击「发送下载」即可开始下载任务", None);
                return;
            }
            let mut remove_hash: Option<String> = None;
            let mut resend: Option<(String, String, String)> = None;
            let mut open_dir: Option<std::path::PathBuf> = None;
            let mut copy_url: Option<String> = None;
            let mut open_detail_for_code: Option<String> = None;
            let mut play_local: Option<String> = None;
            let mut ctrl_pause: Vec<String> = Vec::new();
            let mut ctrl_resume: Vec<String> = Vec::new();
            let mut ctrl_remove: Vec<String> = Vec::new();
            let mut ctrl_remove_data: Vec<String> = Vec::new();
            for r in &rows {
                // 合并内存中的实时任务字段（按番号或 hash 匹配）
                let live_item = self.download_last_list.iter().find(|it| it.hash == r.hash || (!r.gid.is_empty() && it.gid == r.gid)).cloned();
                let (status_col, status_txt) = if crate::sqlite_index::is_done_status(&r.status) {
                    (p.green, download::status_label(&r.status))
                } else if r.status == "error" {
                    (p.red, download::status_label(&r.status))
                } else if r.status == "paused" {
                    (p.accent_text, download::status_label(&r.status))
                } else {
                    (p.blue, download::status_label(&r.status))
                };
                lib_row_frame(false).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 20.0).max(360.0));
                            ui.horizontal_wrapped(|ui| {
                                if !r.movie_code.is_empty() {
                                    lib_badge(ui, &r.movie_code, p.accent_text, p.accent_soft);
                                }
                                ui.label(RichText::new(truncate_chars(&r.name, 64)).font(crate::theme::bold_font(13.0)).color(p.text));
                                lib_badge(ui, status_txt, status_col, ui_kit::rgba_alpha(status_col, 26));
                                if r.post_processed {
                                    lib_badge(ui, "已重命名/NFO", p.green, ui_kit::rgba_alpha(p.green, 24));
                                }
                            });
                            ui.add_space(6.0);
                            let pct = (r.progress.clamp(0.0, 1.0) * 100.0).round() as i32;
                            ui.add(
                                egui::ProgressBar::new(r.progress.clamp(0.0, 1.0) as f32)
                                    .desired_width(460.0)
                                    .desired_height(18.0)
                                    .corner_radius(Rounding::same(9))
                                    .fill(status_col)
                                    .text(RichText::new(format!("{pct}% · {}", fmt_bytes(r.size_bytes))).size(11.0)),
                            );
                            if !r.error.is_empty() {
                                ui.label(RichText::new(format!("⚠ {}", truncate_chars(&r.error, 110))).size(11.0).color(p.red));
                            }
                            if !r.content_path.is_empty() {
                                ui.label(RichText::new(&r.content_path).size(10.5).color(p.text_faint));
                            }

                            // 两行操作区：第一行常用操作，第二行管理操作
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui_kit::icon_widget(ui, Icon::Play, 13.0, p.text_dim);
                                if let Some(lp) = self.find_local_playable_for_code(&r.movie_code) {
                                    if ui_kit::draw_action_button(ui, Some(Icon::Play), "播放", ui_kit::BtnKind::Primary, true).on_hover_text(&lp).clicked() {
                                        play_local = Some(lp);
                                    }
                                }
                                let is_paused = live_item.as_ref().map(|l| l.status == "paused").unwrap_or(r.status == "paused");
                                if is_paused || crate::sqlite_index::is_done_status(&r.status) {
                                    if ui_kit::draw_action_button(ui, Some(Icon::Play), "继续", ui_kit::BtnKind::Success, true).clicked() {
                                        ctrl_resume.push(r.hash.clone());
                                    }
                                } else if ui_kit::draw_action_button(ui, Some(Icon::Clock), "暂停", ui_kit::BtnKind::Secondary, true).clicked() {
                                    ctrl_pause.push(r.hash.clone());
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::Folder), "打开目录", ui_kit::BtnKind::Secondary, true).clicked() {
                                    let path = if !r.content_path.is_empty() {
                                        std::path::PathBuf::from(&r.content_path)
                                    } else {
                                        std::path::PathBuf::from(&r.save_path)
                                    };
                                    let dir = if path.is_dir() {
                                        path.clone()
                                    } else {
                                        path.parent().map(|x| x.to_path_buf()).unwrap_or(path.clone())
                                    };
                                    open_dir = Some(dir);
                                }
                                if !r.movie_code.is_empty() {
                                    if ui_kit::draw_action_button(ui, Some(Icon::Film), "打开详情", ui_kit::BtnKind::Secondary, true).clicked() {
                                        open_detail_for_code = Some(r.movie_code.clone());
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui_kit::icon_widget(ui, Icon::Sliders, 13.0, p.text_dim);
                                if ui_kit::draw_action_button(ui, Some(Icon::Refresh), "重新发送", ui_kit::BtnKind::Ghost, !r.url.is_empty()).clicked() && !r.url.is_empty() {
                                    resend = Some((r.url.clone(), r.movie_code.clone(), r.movie_title.clone()));
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::Copy), "复制磁力", ui_kit::BtnKind::Ghost, !r.url.is_empty()).clicked() && !r.url.is_empty() {
                                    copy_url = Some(r.url.clone());
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::X), "移除记录", ui_kit::BtnKind::Ghost, true)
                                    .on_hover_text("仅移除本地记录，不会删除下载器中的任务或文件")
                                    .clicked()
                                {
                                    remove_hash = Some(r.hash.clone());
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::Trash), "移除任务", ui_kit::BtnKind::Secondary, true).on_hover_text("从下载器移除任务（保留文件）").clicked() {
                                    ctrl_remove.push(r.hash.clone());
                                }
                                if ui_kit::draw_action_button(ui, Some(Icon::Trash), "删除任务+文件", ui_kit::BtnKind::Danger, true)
                                    .on_hover_text("从下载器删除任务并删除已下载文件（有确认弹窗）")
                                    .clicked()
                                {
                                    ctrl_remove_data.push(r.hash.clone());
                                }
                            });
                        });
                    });
                });
                ui.add_space(8.0);
            }
            if let Some(h) = remove_hash {
                if let Some(idx) = &self.index {
                    idx.remove_download(&h);
                }
                self.reload_downloads();
            }
            if let Some(dir) = open_dir {
                if dir.exists() {
                    let _ = open::that(&dir);
                } else {
                    self.toast(format!("目录不存在（可能下载器不在本机）：{}", dir.display()));
                }
            }
            if let Some(u) = copy_url {
                self.copy_text(u, "已复制磁力链接");
            }
            if let Some((url, code, title)) = resend {
                self.send_to_downloader(&url, &code, &title);
            }
            if let Some(code) = open_detail_for_code {
                let url = self
                    .index
                    .as_ref()
                    .and_then(|i| i.find_movie_by_code(&code))
                    .map(|m| m.path)
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| format!("{}/search?q={}", self.cfg.base_url.trim_end_matches('/'), code));
                self.open_detail_url(url, None);
            }
            if let Some(p) = play_local {
                let _ = self.cmd_tx.send(WorkerCmd::PlayExternal {
                    target: p.clone(),
                    code: crate::scraper_lib::extract_code_from_name(&p).unwrap_or_else(|| "本地正片".into()),
                    referer: String::new(),
                    player_cfg: self.cfg.player_ext.clone(),
                });
                self.toast("正在通过外部播放器播放（设置 → 外部播放器可指定 mpv/VLC）");
            }
            if !ctrl_pause.is_empty() {
                self.send_download_action_by_hash(DownloadAction::Pause, ctrl_pause);
            } else if !ctrl_resume.is_empty() {
                self.send_download_action_by_hash(DownloadAction::Resume, ctrl_resume);
            } else if !ctrl_remove.is_empty() {
                self.send_download_action_by_hash(DownloadAction::RemoveTask, ctrl_remove);
            } else if !ctrl_remove_data.is_empty() {
                self.send_download_action_by_hash(DownloadAction::RemoveTaskAndData, ctrl_remove_data);
            }
        });
    }

    pub(in crate::ui) fn draw_index(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        let p = ui_kit::pal();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if let Some(e) = &self.index_error {
                ui_kit::page_header(ui, Icon::Database, "本地索引", "SQLite 离线全文索引", |ui| {});
                lib_error_banner(ui, "本地索引不可用：", e);
                return;
            }
            let stats = self.index.as_ref().map(|i| i.stats()).unwrap_or_default();
            let fts_on = self.index.as_ref().map(|i| i.fts_available()).unwrap_or(false);

            ui_kit::page_header(ui, Icon::Database, "本地索引", "浏览过的影片、磁力与短评自动存入 SQLite（library.db），支持离线全文搜索（FTS5）", |ui| {
                lib_badge(
                    ui,
                    if fts_on { "FTS5 已启用" } else { "FTS5 未启用（LIKE）" },
                    if fts_on { p.green } else { p.accent_text },
                    if fts_on { ui_kit::rgba_alpha(p.green, 24) } else { p.accent_soft },
                );
            });

            // 统计卡片行
            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (label, value, color, ic) in [
                        ("影片", stats.movies, p.blue, Icon::Film),
                        ("磁力", stats.magnets, p.green, Icon::Magnet),
                        ("短评", stats.reviews, p.accent_text, Icon::List),
                        ("下载记录", stats.downloads, p.purple, Icon::Download),
                    ] {
                        Frame::new()
                            .fill(p.card)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(Rounding::same(10))
                            .inner_margin(Margin::symmetric(14, 8))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui_kit::icon_widget(ui, ic, 16.0, color);
                                    ui.label(RichText::new(value.to_string()).font(crate::theme::bold_font(16.0)).color(color));
                                    ui.label(RichText::new(label).size(12.0).color(p.text_dim));
                                });
                            });
                    }
                });
            });
            ui.add_space(8.0);

            // 搜索栏
            ui_kit::soft_card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let resp = ui.add(
                        TextEdit::singleline(&mut self.index_query)
                            .desired_width(380.0)
                            .hint_text("离线搜索：番号 / 中文标题 / 标签 / 磁力名称，回车搜索…"),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.index_search();
                    }
                    if ui_kit::draw_action_button(ui, Some(Icon::Search), "搜索", ui_kit::BtnKind::Primary, true).clicked() {
                        self.index_search();
                    }
                    if ui_kit::draw_action_button(ui, None, "清空条件", ui_kit::BtnKind::Secondary, true).clicked() {
                        self.index_query.clear();
                        self.index_search();
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::draw_action_button(ui, Some(Icon::Plus), "导入收藏 / 历史", ui_kit::BtnKind::Secondary, true).on_hover_text("把 library.json 里的本地收藏与浏览历史写入 SQLite 索引").clicked() {
                        if let Some(idx) = &self.index {
                            let _ = idx.upsert_movies(&self.library.favorites, "favorites");
                            let _ = idx.upsert_movies(&self.library.history, "history");
                        }
                        self.toast(format!("已导入收藏 {} 条、历史 {} 条", self.library.favorites.len(), self.library.history.len()));
                        self.index_search();
                    }
                    if ui_kit::draw_action_button(ui, Some(Icon::Cloud), "同步云端收藏入库", ui_kit::BtnKind::Secondary, !self.index_cloud_syncing && !self.cfg.cookie_plain().is_empty())
                        .on_hover_text("把云端想看/看过/近期浏览（各前 20 页）与云端清单（前 10 个、各前 5 页）分页同步进 SQLite 离线索引")
                        .clicked()
                    {
                        self.index_cloud_syncing = true;
                        self.index_cloud_status = "正在连接云端…".into();
                        let _ = self.cmd_tx.send(WorkerCmd::SyncCloudToIndex {
                            base_url: self.cfg.base_url.clone(),
                            cookie: self.cfg.cookie_plain(),
                            proxy: self.cfg.proxy.clone(),
                            tunnel: self.cfg.tunnel.clone(),
                            max_pages: 20,
                        });
                    }
                    if ui_kit::draw_action_button(ui, Some(Icon::Trash), "清空索引", ui_kit::BtnKind::Danger, true).on_hover_text("清空影片 / 磁力 / 短评索引（保留下载记录与订阅）").clicked() {
                        if let Some(idx) = &self.index {
                            let _ = idx.clear_index();
                        }
                        self.toast("本地索引已清空（下载记录与订阅保留）");
                        self.index_search();
                    }
                    if self.index_cloud_syncing || !self.index_cloud_status.is_empty() {
                        ui.label(RichText::new(&self.index_cloud_status).size(11.5).color(p.text_dim));
                    }
                });
            });
            ui.add_space(8.0);

            // 子 Tab 胶囊切换
            ui.horizontal_wrapped(|ui| {
                let movie_n = if self.index_searched { self.index_results_movies.len() } else { stats.movies };
                let magnet_n = if self.index_searched { self.index_results_magnets.len() } else { stats.magnets };
                for (tab, label, ic) in [
                    (IndexTab::Movies, format!("影片 ({movie_n})"), Icon::Film),
                    (IndexTab::Magnets, format!("磁力 ({magnet_n})"), Icon::Magnet),
                    (IndexTab::Stats, "统计与备份".to_string(), Icon::Sliders),
                ] {
                    let sel = self.index_tab == tab;
                    if ui_kit::chip_with(ui, Some(ic), &label, sel).clicked() {
                        self.index_tab = tab;
                    }
                }
            });
            ui.add_space(10.0);

            if !self.index_searched {
                self.index_search();
            }
            match self.index_tab {
                IndexTab::Stats => {
                    self.draw_index_stats(ui);
                }
                IndexTab::Movies => {
                    let items = self.index_results_movies.clone();
                    if items.is_empty() {
                        ui_kit::empty_state(
                            ui,
                            Icon::Film,
                            if self.index_query.trim().is_empty() { "索引中还没有影片" } else { "没有匹配的影片" },
                            if self.index_query.trim().is_empty() { "浏览首页 / 搜索 / 打开详情页后会自动入库" } else { "试试更短的关键字，或点「清空条件」查看全部" },
                            None,
                        );
                    } else {
                        ui.label(RichText::new(format!("找到 {} 部影片（相关度 / 最近入库优先）", items.len())).size(12.0).color(p.text_dim));
                        ui.add_space(6.0);
                        self.draw_movie_grid_inner(ui, &items, actions);
                    }
                }
                IndexTab::Magnets => {
                    let hits = self.index_results_magnets.clone();
                    if hits.is_empty() {
                        ui_kit::empty_state(
                            ui,
                            Icon::Magnet,
                            if self.index_query.trim().is_empty() { "索引中还没有磁力" } else { "没有匹配的磁力" },
                            if self.index_query.trim().is_empty() { "打开任意影片详情页后，磁力会自动入库并评分" } else { "试试更短的关键字，或点「清空条件」查看全部" },
                            None,
                        );
                    } else {
                        ui.label(RichText::new(format!("找到 {} 条磁力（按质量评分排序）", hits.len())).size(12.0).color(p.text_dim));
                        ui.add_space(6.0);
                        let mut copy_url: Option<String> = None;
                        let mut open_detail: Option<String> = None;
                        for h in &hits {
                            let grade = quality::grade_for(h.quality_score);
                            lib_row_frame(false).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    lib_badge(ui, &format!("{grade} 分"), p.accent_text, p.accent_soft);
                                    ui.vertical(|ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(RichText::new(format!("[{}] {}", h.movie_code, h.name)).font(crate::theme::bold_font(12.5)).color(p.text));
                                            if !h.quality_summary.is_empty() {
                                                lib_badge(ui, &h.quality_summary, p.green, ui_kit::rgba_alpha(p.green, 22));
                                            }
                                        });
                                        ui.label(RichText::new(format!("{} · {}", fmt_size_mb(h.size_mb), truncate_chars(&h.movie_title, 60))).size(11.5).color(p.text_dim));
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui_kit::draw_action_button(ui, Some(Icon::Copy), "复制", ui_kit::BtnKind::Secondary, true).clicked() {
                                            copy_url = Some(h.url.clone());
                                        }
                                        if ui_kit::draw_action_button(ui, Some(Icon::ChevronRight), "打开影片", ui_kit::BtnKind::Secondary, true).clicked() {
                                            open_detail = Some(format!("{}/v/{}", self.cfg.base_url.trim_end_matches('/'), h.movie_id));
                                        }
                                    });
                                });
                            });
                            ui.add_space(5.0);
                        }
                        if let Some(u) = copy_url {
                            self.copy_text(u, "已复制磁力链接");
                        }
                        if let Some(url) = open_detail {
                            self.open_detail_url(url, None);
                        }
                    }
                }
            }
        });
    }

    pub(in crate::ui) fn draw_index_stats(&mut self, ui: &mut Ui) {
        if self.index.is_none() {
            return;
        }
        let p = ui_kit::pal();
        let ss = self.index.as_ref().unwrap().summary_stats();

        let score_buckets = ss.score_buckets.clone();
        let avg_magnets = ss.avg_magnets;
        let dl_total = ss.downloaded_total;
        let dl_done = ss.downloaded_done;
        let top_tags = ss.top_tags.clone();
        let by_year = ss.by_year.clone();

        ui_kit::section_card(
            ui,
            Icon::Sliders,
            "影片评分分布",
            "",
            |ui| {},
            |ui| {
                let max_c = score_buckets
                    .iter()
                    .map(|x| x.count)
                    .max()
                    .unwrap_or(1)
                    .max(1) as f32;
                for b in &score_buckets {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{:>10}", b.name))
                                .monospace()
                                .color(p.text),
                        );
                        ui.add(
                            egui::ProgressBar::new(b.count as f32 / max_c)
                                .desired_width(280.0)
                                .desired_height(16.0)
                                .corner_radius(Rounding::same(8))
                                .text(format!("{} 部", b.count)),
                        );
                    });
                }
                ui.add_space(6.0);
                ui.label(RichText::new(format!("有磁链影片平均磁链数：{avg_magnets:.1} · 下载记录 {dl_total} 条（已完成 {dl_done} 条）")).size(12.0).color(p.text_dim));
            },
        );
        ui.add_space(10.0);

        ui.columns(2, |cols| {
            Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(Rounding::same(10))
                .inner_margin(Margin::symmetric(14, 12))
                .show(&mut cols[0], |ui| {
                    ui.horizontal(|ui| {
                        ui_kit::icon_widget(ui, Icon::Tag, 15.0, p.accent_text);
                        ui.label(
                            RichText::new("最常出现的标签 Top 16")
                                .font(crate::theme::bold_font(14.0))
                                .color(p.text),
                        );
                    });
                    ui.add_space(8.0);
                    let tag_max = top_tags.iter().map(|x| x.count).max().unwrap_or(1).max(1) as f32;
                    for t in &top_tags {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(truncate_chars(&t.name, 8))
                                    .size(12.0)
                                    .color(p.text),
                            );
                            ui.add(
                                egui::ProgressBar::new(t.count as f32 / tag_max)
                                    .desired_width(130.0)
                                    .desired_height(14.0)
                                    .corner_radius(Rounding::same(7))
                                    .text(t.count.to_string()),
                            );
                        });
                    }
                });

            Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(Rounding::same(10))
                .inner_margin(Margin::symmetric(14, 12))
                .show(&mut cols[1], |ui| {
                    ui.horizontal(|ui| {
                        ui_kit::icon_widget(ui, Icon::Clock, 15.0, p.accent_text);
                        ui.label(
                            RichText::new("按发行年份统计（点击年份筛选）")
                                .font(crate::theme::bold_font(14.0))
                                .color(p.text),
                        );
                    });
                    ui.add_space(8.0);
                    for y in by_year.iter().take(20) {
                        ui.horizontal_wrapped(|ui| {
                            if ui_kit::chip(ui, &y.name, false)
                                .on_hover_text(format!("在本地索引中查看 {} 年的影片", y.name))
                                .clicked()
                            {
                                self.index_query = y.name.clone();
                                self.index_tab = IndexTab::Movies;
                                self.index_search();
                            }
                            ui.label(
                                RichText::new(format!("{} 部", y.count))
                                    .size(11.5)
                                    .color(p.text_dim),
                            );
                        });
                    }
                });
        });
        ui.add_space(12.0);

        ui_kit::section_card(
            ui,
            Icon::Database,
            "导出 / 备份 / 恢复",
            "导出 CSV、JSON 备份、SQLite 快照或清理过期缓存",
            |ui| {},
            |ui| {
                ui.horizontal_wrapped(|ui| {
                if ui_kit::draw_action_button(ui, Some(Icon::Download), "导出影片 CSV", ui_kit::BtnKind::Secondary, true).clicked() {
                    if let Ok(csv) = self.index.as_ref().map(|i| i.export_csv(false)).unwrap_or_else(|| Err(String::new())) {
                        if let Some(p) = rfd::FileDialog::new().set_file_name("javdb_movies.csv").save_file() {
                            match std::fs::write(&p, csv.as_bytes()) {
                                Ok(()) => self.toast(format!("已导出 CSV 到 {}", p.display())),
                                Err(e) => self.toast(format!("导出失败：{e}")),
                            }
                        }
                    }
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Download), "导出磁力 CSV", ui_kit::BtnKind::Secondary, true).clicked() {
                    if let Ok(csv) = self.index.as_ref().map(|i| i.export_csv(true)).unwrap_or_else(|| Err(String::new())) {
                        if let Some(p) = rfd::FileDialog::new().set_file_name("javdb_magnets.csv").save_file() {
                            match std::fs::write(&p, csv.as_bytes()) {
                                Ok(()) => self.toast(format!("已导出磁力 CSV 到 {}", p.display())),
                                Err(e) => self.toast(format!("导出失败：{e}")),
                            }
                        }
                    }
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Download), "导出 JSON 备份", ui_kit::BtnKind::Secondary, true).clicked() {
                    if let Ok(v) = self.index.as_ref().map(|i| i.export_json_backup()).unwrap_or_else(|| Err(String::new())) {
                        if let Some(p) = rfd::FileDialog::new().set_file_name("javdb_index_backup.json").save_file() {
                            if let Ok(s) = serde_json::to_string_pretty(&v) {
                                match std::fs::write(&p, s) {
                                    Ok(()) => self.toast(format!("已导出 JSON 备份到 {}", p.display())),
                                    Err(e) => self.toast(format!("写入备份失败：{e}")),
                                }
                            }
                        }
                    }
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Upload), "导入 JSON 备份（合并）", ui_kit::BtnKind::Primary, true).clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                        match std::fs::read_to_string(&p) {
                            Ok(txt) => match serde_json::from_str::<serde_json::Value>(&txt) {
                                Ok(v) => {
                                    let res = self.index.as_ref().map(|i| i.import_json_backup(&v)).unwrap_or_else(|| Err("索引未打开".into()));
                                    match res {
                                        Ok((m, g)) => {
                                            self.toast(format!("备份导入完成：新增/合并 {m} 部影片、{g} 条磁力"));
                                            self.index_search();
                                        }
                                        Err(e) => self.toast(format!("导入失败：{e}")),
                                    }
                                }
                                Err(e) => self.toast(format!("JSON 解析失败：{e}")),
                            },
                            Err(e) => self.toast(format!("读取文件失败：{e}")),
                        }
                    }
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Database), "数据库快照（.db）", ui_kit::BtnKind::Secondary, true).on_hover_text("使用 SQLite VACUUM INTO 生成一致性快照").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_file_name("library_backup.db").save_file() {
                        let res = self.index.as_ref().map(|i| i.backup_db_to(&p)).unwrap_or(Ok(()));
                        match res {
                            Ok(()) => self.toast(format!("数据库快照已保存到 {}", p.display())),
                            Err(e) => self.toast(e),
                        }
                    }
                }
                if ui_kit::draw_action_button(ui, Some(Icon::Trash), "清理 30 天前缓存", ui_kit::BtnKind::Ghost, true).on_hover_text("清理图片缓存与 HTML 缓存中 30 天未修改的文件").clicked() {
                    let n = self.images.clean_disk_cache(30);
                    self.toast(format!("已清理 {n} 个过期缓存文件"));
                }
            });
            },
        );
    }
}
