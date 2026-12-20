use std::fs::remove_dir_all;

use super::*;
use crate::appstate::OculanteState;
use crate::thumbnails::get_disk_cache_path;
use crate::utils::*;
#[cfg(not(any(target_os = "netbsd", target_os = "freebsd")))]
use egui::*;

pub fn settings_ui(ctx: &Context, state: &mut OculanteState) {
    #[derive(Debug, PartialEq)]
    enum SettingsState {
        General,
        Visual,
        Input,
        Debug,
        Decoders,
        None,
    }

    fn configuration_item_ui<R>(
        title: &str,
        description: &str,
        add_contents: impl FnOnce(&mut Ui) -> R,
        ui: &mut Ui,
    ) {
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(title)).selectable(false));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.scope(add_contents);
            });
        });
        ui.add(
            egui::Label::new(RichText::new(description).small().color(weak_text(ui)))
                .selectable(false),
        );
        ui.add_space(14.);
    }

    let mut settings_enabled = state.settings_enabled;
    egui::Window::new("偏好設定")
            .collapsible(false)
            .open(&mut settings_enabled)
            .resizable(true)
            .default_width(600.)
            .show(ctx, |ui| {

                let mut scroll_to = SettingsState::None;

                // Take the whole height of the window. A plain horizontal layout is only as
                // high as one row, which pins the scroll area and with it the window height.
                ui.allocate_ui_with_layout(ui.available_size(), egui::Layout::left_to_right(egui::Align::Min), |ui|{
                    ui.vertical(|ui| {
                        if ui.styled_button(format!("{OPTIONS} General")).clicked() {
                            scroll_to = SettingsState::General;
                        }
                        if ui.styled_button(format!("{DISPLAY} Visual")).clicked() {
                            scroll_to = SettingsState::Visual;
                        }
                        if ui.styled_button(format!("{MOUSE} Input")).clicked() {
                            scroll_to = SettingsState::Input;
                        }
                        if ui.styled_button(format!("{DECODER} Decoders")).clicked() {
                            scroll_to = SettingsState::Decoders;
                        }
                        if ui.styled_button(format!("{DEBUG} Debug")).clicked() {
                            scroll_to = SettingsState::Debug;
                        }
                    });

                    dark_panel(ui, |ui| {
                        // ui.add_space(ui.available_width());
                        egui::ScrollArea::vertical()
                            .auto_shrink([false,false])
                            .min_scrolled_height(400.)
                            .min_scrolled_width(400.)
                            .scroll_source(egui::containers::scroll_area::ScrollSource::ALL)
                            .show(ui, |ui| {

                            ui.vertical(|ui| {

                                let general = ui.heading("一般");
                                if SettingsState::General == scroll_to {
                                    general.scroll_to_me(Some(Align::TOP));
                                }
                                light_panel(ui, |ui| {

                                    configuration_item_ui("垂直同步", "垂直同步可避免畫面撕裂、省 CPU。關掉後拖曳、縮放會更跟手。要重開程式才生效。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.vsync, "");
                                    }, ui);

                                    configuration_item_ui("顯示圖片位置滑桿", "在下方顯示捲軸，可以快速拉到資料夾裡的第幾張。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.show_scrub_bar, "")
                                        ;
                                    }, ui);

                                    configuration_item_ui("到資料夾頭尾時循環", "在最後一張按下一張會回到第一張，第一張按上一張會到最後一張。", |ui| {
                                        if ui
                                        .styled_checkbox(&mut state.persistent_settings.wrap_folder, "")
                                        .changed()
                                        {
                                            state.scrubber.wrap = state.persistent_settings.wrap_folder;
                                        }
                                    }, ui);

                                    configuration_item_ui("快取圖片數量", "最多把這麼多張圖留在記憶體裡，切換比較快（以快取記憶體放得下為限）。", |ui| {
                                        if ui
                                        .add(egui::DragValue::new(&mut state.persistent_settings.max_cache).range(0..=10000))
                                        .changed()
                                        {
                                            state.player.cache.cache_size = state.persistent_settings.max_cache;
                                            state.player.cache.clear();
                                        }
                                    }, ui);

                                    let cache_mb = (state.player.cache.byte_budget >> 20) as u32;
                                    configuration_item_ui("快取記憶體上限", &format!("預先載入的圖最多能用多少記憶體，目前 {cache_mb} MB。自動是電腦記憶體的 1/16。"), |ui| {
                                        use crate::cache::CacheMemory;
                                        let total = state.player.cache.total_memory.max(1);
                                        let total_mb = ((total >> 20) as u32).max(64);
                                        let memory = &mut state.persistent_settings.cache_memory;
                                        let before = *memory;
                                        // the other units start with the memory there is now
                                        let percent = match *memory {
                                            CacheMemory::Percent(percent) => percent,
                                            _ => (state.player.cache.byte_budget as u64 * 100 / total).clamp(1, 90) as u8,
                                        };
                                        let megabytes = match *memory {
                                            CacheMemory::Megabytes(megabytes) => megabytes,
                                            _ => cache_mb.clamp(64, total_mb),
                                        };
                                        let unit = match memory {
                                            CacheMemory::Auto => "自動",
                                            CacheMemory::Percent(_) => "百分比",
                                            CacheMemory::Megabytes(_) => "MB",
                                        };
                                        egui::ComboBox::from_id_salt("Cache memory")
                                        .selected_text(unit)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(memory, CacheMemory::Auto, "自動");
                                            ui.selectable_value(memory, CacheMemory::Percent(percent), "百分比");
                                            ui.selectable_value(memory, CacheMemory::Megabytes(megabytes), "MB");
                                        });
                                        match memory {
                                            CacheMemory::Auto => {}
                                            CacheMemory::Percent(percent) => {
                                                ui.add(egui::DragValue::new(percent).range(1..=90).suffix(" %"));
                                            }
                                            CacheMemory::Megabytes(megabytes) => {
                                                ui.add(egui::DragValue::new(megabytes).range(64..=total_mb).suffix(" MB"));
                                            }
                                        }
                                        if *memory != before {
                                            state.player.cache.set_memory(*memory);
                                        }
                                    }, ui);

                                    configuration_item_ui(
                                        "最近開啟的圖片數量",
                                        "記住最近開過的這麼多張圖。",
                                        |ui| {
                                            if ui.add(
                                                egui::DragValue::new(&mut state.persistent_settings.max_recents)
                                                    .range(0..=12),
                                            )
                                            .changed()
                                            {
                                                state
                                                    .volatile_settings
                                                    .recent_images
                                                    .truncate(state.persistent_settings.max_recents.into());
                                            }
                                        },
                                        ui,
                                    );

                                    configuration_item_ui("換圖時不重設檢視", "開新圖時保留目前的縮放和位置。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.keep_view, "");
                                    }, ui);

                                    configuration_item_ui("換圖時保留編輯", "開新圖時，把目前的編輯也套到新圖上。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.keep_edits, "");
                                    }, ui);

                                    configuration_item_ui("每一格都重新繪製", "關掉省電最佳化，每一格都重畫。比較耗 CPU，但新圖或修改會立刻顯示。要重開程式才生效。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.force_redraw, "");
                                    }, ui);

                                    configuration_item_ui("使用多層縮圖（mipmap）", "縮小看圖時比較省記憶體、比較快，但會比較糊。", |ui| {
                                        if ui.styled_checkbox(&mut state.persistent_settings.use_mipmaps, "").changed(){
                                            state.send_frame(crate::utils::Frame::UpdateTexture);
                                        }
                                    }, ui);

                                    configuration_item_ui("調整視窗時讓圖片符合視窗", "拉視窗大小時，圖跟著縮放到放得下。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.fit_image_on_window_resize, "");
                                    }, ui);

                                    configuration_item_ui("縮放速度", "用滑鼠滾輪或觸控板縮放時，圖變大變小的速度。", |ui| {
                                        ui.add(egui::DragValue::new(&mut state.persistent_settings.zoom_multiplier).range(0.05..=10.0).speed(0.01));
                                    }, ui);

                                    #[cfg(target_os = "macos")]
                                    configuration_item_ui("兩指移動圖片", "觸控板兩指移動圖片、捏合縮放。關掉的話兩指跟滾輪一樣是縮放。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.trackpad_pans, "");
                                    }, ui);

                                    configuration_item_ui(
                                        "自動放大到符合視窗",
                                        "小圖也自動放大到填滿視窗。",
                                        |ui| {
                                            ui.styled_checkbox(&mut state.persistent_settings.auto_scale, "");
                                        },
                                        ui,
                                    );

                                    #[cfg(not(any(target_os = "netbsd", target_os = "freebsd")))]
                                    configuration_item_ui("無邊框模式", "不顯示系統的視窗標題列。要重開程式才生效。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.borderless, "");
                                    }, ui);

                                    configuration_item_ui("開啟時最大化", "開程式時視窗直接放到最大（不是全螢幕，工作列還看得到）。下次開程式生效。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.start_maximized, "");
                                    }, ui);

                                    configuration_item_ui("最小視窗大小", "設定主視窗最小可以縮到多小。", |ui| {
                                        ui.horizontal(|ui| {
                                            ui.add(egui::DragValue::new(&mut state.persistent_settings.min_window_size.0).range(1..=2000).prefix("x : ").speed(0.01));
                                            ui.add(egui::DragValue::new(&mut state.persistent_settings.min_window_size.1).range(1..=2000).prefix("y : ").speed(0.01));
                                        });

                                    }, ui);


                                    configuration_item_ui("原圖備份", "簡單編輯「存檔」覆蓋前留的原圖，可以在編輯面板「復原成原圖」。清掉後就不能復原了。", |ui| {
                                        originals_ui(ui, state);
                                    }, ui);

                                    configuration_item_ui("前往 GitHub 專案頁", "看原始碼、許願新功能或回報問題（這是本機改版，問題請先確認官方版也有）。", |ui| {
                                        if ui.link("Check it out!").on_hover_text("https://github.com/woelper/oculante").clicked() {
                                            _ = open::that("https://github.com/woelper/oculante");
                                        }
                                    }, ui);

                                    configuration_item_ui("重設所有設定", "把 Oculante 恢復成預設設定。", |ui| {
                                        if ui.button("重設").clicked() {
                                            state.persistent_settings = Default::default();
                                            apply_theme(state, ctx);
                                        }
                                    }, ui);


                                });

                                let visual = ui.heading("外觀");
                                if SettingsState::Visual == scroll_to {
                                    visual.scroll_to_me(Some(Align::TOP));
                                }
                                light_panel(ui, |ui| {
                                    configuration_item_ui("色彩主題", "自訂介面外觀。", |ui| {
                                        egui::ComboBox::from_id_salt("Color theme")
                                        .selected_text(format!("{:?}", state.persistent_settings.theme))
                                        .show_ui(ui, |ui| {
                                            let mut r = ui.selectable_value(&mut state.persistent_settings.theme, ColorTheme::Dark, "深色");
                                            if ui.selectable_value(&mut state.persistent_settings.theme, ColorTheme::Light, "淺色").changed() {
                                                r.mark_changed();
                                            }
                                            if ui.selectable_value(&mut state.persistent_settings.theme, ColorTheme::System, "跟系統一樣").clicked() {
                                                r.mark_changed();
                                            }

                                            if r.changed() {
                                                apply_theme(state, ctx);
                                            }
                                        });
                                    }, ui);

                                    configuration_item_ui("介面縮放", "介面文字和按鈕放大或縮小。", |ui| {
                                        let scale = ui.add(egui::DragValue::new(&mut state.persistent_settings.ui_scale)
                                            .range(0.1..=4.0).speed(0.01));
                                        // Apply the scale once the value is final. Applying it while dragging
                                        // rescales the widget under the pointer, which feeds back into the drag.
                                        // The setting comes on top of the scale of the display, like at startup.
                                        if scale.drag_stopped() || scale.lost_focus() {
                                            ctx.set_zoom_factor(state.persistent_settings.ui_scale);
                                        }
                                    }, ui);

                                   configuration_item_ui("強調色", "介面上主要按鈕和選取的顏色。", |ui| {
                                        if ui
                                        .color_edit_button_srgb(&mut state.persistent_settings.accent_color)
                                        .changed()
                                        {
                                            state.persistent_settings.accent_color_is_custom = true;
                                            apply_theme(state, ctx);
                                        }
                                    }, ui);

                                    configuration_item_ui("背景顏色", "圖片後面的背景顏色。", |ui| {
                                        if ui.color_edit_button_srgb(&mut state.persistent_settings.background_color).changed() {
                                            state.persistent_settings.background_color_is_custom = true;
                                        }
                                    }, ui);

                                    configuration_item_ui("透明格紋", "透明的地方用灰白格子顯示。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.show_checker_background, "");
                                    }, ui);

                                    configuration_item_ui("圖片外框", "在圖片四周畫一圈框，透明區域多的圖比較看得出邊界。", |ui| {
                                        ui
                                        .styled_checkbox(&mut state.persistent_settings.show_frame, "");
                                    }, ui);

                                    configuration_item_ui("放大時平滑", "放大看圖時，要看到一格一格的像素，還是平滑處理？", |ui| {
                                        if ui.styled_checkbox(&mut state.persistent_settings.linear_mag_filter, "").changed(){
                                            state.send_frame(crate::utils::Frame::UpdateTexture);
                                        }
                                    }, ui);

                                    configuration_item_ui("縮小時平滑", "縮小看圖時，要銳利一點還是平滑一點？", |ui| {
                                        if ui.styled_checkbox(&mut state.persistent_settings.linear_min_filter, "").changed() {
                                            state.send_frame(crate::utils::Frame::UpdateTexture);
                                        }
                                    }, ui);

                                    configuration_item_ui("專注模式", "隱藏所有介面，圖片填滿視窗。", |ui| {
                                        if ui.styled_checkbox(&mut state.persistent_settings.zen_mode, "").changed(){
                                            set_title(ctx, state);
                                        }
                                    }, ui);

                                    configuration_item_ui("專注模式滑鼠隱藏秒數", "專注模式下滑鼠不動幾秒後隱藏游標，0 是不隱藏。", |ui| {
                                        ui.add(egui::DragValue::new(&mut state.persistent_settings.zen_mode_cursor_timeout).range(0.0..=15.0).speed(0.1));
                                    }, ui);

                                    configuration_item_ui("開專注模式時提示", "開啟專注模式時跳出提示。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.show_zen_mode_notification, "");
                                    }, ui);


                                    // TODO: add more options here
                                    ui.horizontal(|ui| {
                                        ui.label("視窗標題");
                                        if ui
                                        .text_edit_singleline(&mut state.persistent_settings.title_format)
                                        .on_hover_text(
                                            "視窗標題的格式，可用：{APP} 程式名、{VERSION} 版本、{FULLPATH} 完整路徑、{FILENAME} 檔名、{NUM} 第幾張、{RES} 解析度。",
                                        )
                                        .changed()
                                        {
                                            set_title(ctx, state);
                                        }
                                    });

                                });


                                let input = ui.heading("快速鍵");
                                if SettingsState::Input == scroll_to {
                                    input.scroll_to_me(Some(Align::TOP));
                                }
                                light_panel(ui, |ui| {
                                    keybinding_ui(state, ui);
                                });

                                let decoders = ui.heading("解碼器");
                                if SettingsState::Decoders == scroll_to {
                                    decoders.scroll_to_me(Some(Align::TOP));
                                }
                                light_panel(ui, |ui| {
                                    configuration_item_ui(
                                        "SVG 放大倍率",
                                        "SVG 圖要用多大的解析度顯示。",
                                        |ui| {
                                            let changed = ui
                                                .add(
                                                    egui::DragValue::new(&mut state.persistent_settings.decoders.svg_scale)
                                                        .range(0.01..=100.0)
                                                        .speed(0.01),
                                                )
                                                .changed();
                                            if changed {
                                                state.player.set_decoder_opts(state.persistent_settings.decoders);
                                                state.player.cache.clear();
                                                if state
                                                    .current_path
                                                    .as_ref()
                                                    .and_then(|p| p.extension())
                                                    .and_then(|e| e.to_str())
                                                    .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
                                                {
                                                    state.reload();
                                                }
                                            }
                                        },
                                        ui,
                                    );
                                    configuration_item_ui(
                                        "色彩管理",
                                        "有色彩描述檔的圖（例如手機拍的 Display P3 照片）會轉成 sRGB，顏色才正確。關掉就照檔案裡存的顏色顯示。",
                                        |ui| {
                                            if ui
                                                .styled_checkbox(&mut state.persistent_settings.decoders.color_management, "")
                                                .changed()
                                            {
                                                state.player.set_decoder_opts(state.persistent_settings.decoders);
                                                state.reload();
                                            }
                                        },
                                        ui,
                                    );
                                });

                                let debug = ui.heading("除錯");
                                if SettingsState::Debug == scroll_to {
                                    debug.scroll_to_me(Some(Align::TOP));
                                }
                                light_panel(ui, |ui| {
                                    #[cfg(debug_assertions)]
                                    configuration_item_ui("傳送測試訊息", "傳送幾則測試訊息。", |ui| {
                                        if ui.button("Info").clicked() {
                                            state.send_message_info("Test");
                                        }
                                        if ui.button("Warn").clicked() {
                                            state.send_message_warn("Test");
                                        }
                                        if ui.button("Err").clicked() {
                                            state.send_message_err("Test");
                                        }
                                    }, ui);

                                    configuration_item_ui("開啟實驗功能", "開啟還沒做完的功能（例如標註）。", |ui| {
                                        ui.styled_checkbox(&mut state.persistent_settings.experimental_features, "");
                                    }, ui);

                                    configuration_item_ui("縮圖", "縮圖快取的工具。", |ui| {
                                        if ui.button("刪除縮圖").clicked() {
                                            _ = get_disk_cache_path().map(remove_dir_all);
                                        }
                                        if ui.button("開啟縮圖資料夾").clicked() {
                                            std::thread::spawn(||{
                                                _ = get_disk_cache_path().map(open::that);
                                            });
                                        }

                                    }, ui);

                                    configuration_item_ui("版本", "版本和建置編號，回報問題時用得到。", |ui| {
                                        ui.label(detailed_version());
                                    }, ui);
                                });
                            });
                        });
                    });
                });




            });
    state.settings_enabled = settings_enabled;
}

/// 原圖備份占多少空間、開資料夾、全部清掉（按兩次才清）
fn originals_ui(ui: &mut Ui, state: &mut OculanteState) {
    let Some(dir) = crate::originals::store_dir() else {
        ui.label("找不到放原圖的資料夾");
        return;
    };
    // 每兩秒重算一次，不用每一格都去讀資料夾
    let usage_id = egui::Id::new("originals_usage");
    let now = ui.input(|i| i.time);
    let usage = match ui.data(|d| d.get_temp::<(f64, usize, u64)>(usage_id)) {
        Some((at, n, size)) if now - at < 2. => (n, size),
        _ => {
            let (n, size) = crate::originals::usage(&dir);
            ui.data_mut(|d| d.insert_temp(usage_id, (now, n, size)));
            (n, size)
        }
    };
    let confirm_id = egui::Id::new("originals_confirm_clear");
    let confirming = ui.data(|d| d.get_temp::<bool>(confirm_id)).unwrap_or(false);
    ui.vertical(|ui| {
        ui.label(format!(
            "{} 張，共 {}",
            usage.0,
            crate::originals::human_size(usage.1)
        ));
        ui.horizontal(|ui| {
            if ui.button("開啟資料夾").clicked() {
                _ = std::fs::create_dir_all(&dir);
                let dir = dir.clone();
                std::thread::spawn(move || {
                    _ = open::that(dir);
                });
            }
            let text = if confirming { "確定清掉？再按一次" } else { "全部清掉" };
            if ui.add_enabled(usage.0 > 0, egui::Button::new(text)).clicked() {
                if confirming {
                    match crate::originals::clear(&dir) {
                        Ok(n) => state.send_message_info(&format!("清掉 {n} 張原圖備份")),
                        Err(e) => state.send_message_err(&format!("原圖備份沒清乾淨：{e:#}")),
                    }
                    // 編輯面板記著的「有沒有備份」要重查
                    state.edit_state.simple.forget_backup();
                    ui.data_mut(|d| {
                        d.remove_temp::<(f64, usize, u64)>(usage_id);
                        d.insert_temp(confirm_id, false);
                    });
                } else {
                    ui.data_mut(|d| d.insert_temp(confirm_id, true));
                }
            }
        });
    });
}

fn keybinding_ui(state: &mut OculanteState, ui: &mut Ui) {
    use crate::shortcuts::{Shortcut, is_modifier_key, keypresses_as_string};

    state.key_grab = true;

    // Build the shortcut from the keys and modifiers that are held down right now
    let ctx = ui.ctx();
    let current = ctx.input(|i| Shortcut {
        keys: i
            .keys_down
            .iter()
            .copied()
            .filter(|key| !is_modifier_key(key))
            .collect(),
        // Outside of macOS ctrl is reported as the command key as well. Only keep
        // the key itself, like the default shortcuts do.
        modifiers: egui::Modifiers {
            command: false,
            ..i.modifiers
        },
    });
    // Ctrl with C, X or V never shows up as a held key, egui turns those into clipboard
    // events. Remember the key from the event until it or the modifier is released.
    // Pasting is only reported while the clipboard holds text.
    let clipboard_keys_id = egui::Id::new("held_clipboard_keys");
    let mut clipboard_keys: Vec<egui::Key> = ctx
        .data(|d| d.get_temp(clipboard_keys_id))
        .unwrap_or_default();
    ctx.input(|i| {
        for event in &i.events {
            match event {
                egui::Event::Copy => clipboard_keys.push(egui::Key::C),
                egui::Event::Cut => clipboard_keys.push(egui::Key::X),
                egui::Event::Paste(_) => clipboard_keys.push(egui::Key::V),
                egui::Event::Key {
                    key,
                    pressed: false,
                    ..
                } => clipboard_keys.retain(|held| held != key),
                _ => {}
            }
        }
        if !(i.modifiers.ctrl || i.modifiers.command || i.modifiers.mac_cmd) {
            clipboard_keys.clear();
        }
    });
    clipboard_keys.sort();
    clipboard_keys.dedup();
    ctx.data_mut(|d| d.insert_temp(clipboard_keys_id, clipboard_keys.clone()));
    let mut current = current;
    current.keys.extend(clipboard_keys);
    let has_keys = !current.keys.is_empty();

    ui.horizontal(|ui| {
        ui.label_unselectable("這個視窗開著時，一般快速鍵不會作用。");
        if !has_keys {
            ui.label_unselectable(
                egui::RichText::new("請按住一個按鍵").color(accent_color(ui.ctx())),
            );
        }
    });

    let s = state.persistent_settings.shortcuts.clone();
    let mut ordered_shortcuts = state
        .persistent_settings
        .shortcuts
        .iter_mut()
        .collect::<Vec<_>>();
    ordered_shortcuts.sort_by(|a, b| a.0.partial_cmp(b.0).unwrap_or(std::cmp::Ordering::Equal));

    egui::Grid::new("info")
        .num_columns(4)
        .spacing([100.0, 10.0])
        .show(ui, |ui| {
            for (event, shortcut) in ordered_shortcuts {
                ui.label_unselectable(format!("{event:?}"));
                ui.label_unselectable(lookup(&s, event));
                if has_keys {
                    if ui
                        .button(format!("設為 {}", keypresses_as_string(&current)))
                        .clicked()
                    {
                        *shortcut = current.clone();
                    }
                } else {
                    ui.add_enabled(false, egui::Button::new("請按鍵…"));
                }
                ui.end_row();
            }
        });
}
