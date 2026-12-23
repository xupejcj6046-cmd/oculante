use super::*;
use crate::appstate::OculanteState;
use crate::settings::ColorTheme;
use egui::*;

pub fn settings_ui(ctx: &Context, state: &mut OculanteState) {
    if !state.settings_enabled {
        return;
    }
    let mut open = true;
    Window::new("偏好設定")
        .collapsible(false)
        .default_width(388.)
        .resizable(true)
        .open(&mut open)
        .show(ctx, |ui| {
            ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 9.;
                ui.heading("看圖");
                let p = &mut state.persistent_settings;
                if ui.checkbox(&mut p.auto_scale, "小圖也放大到符合視窗").changed() {
                    state.reset_image = true;
                }
                ui.checkbox(&mut p.fit_image_on_window_resize, "視窗大小改變時，重新顯示整張圖");
                ui.checkbox(&mut p.keep_view, "換圖時保留目前倍率");
                ui.checkbox(&mut p.show_checker_background, "透明部分顯示棋盤格");
                ui.checkbox(&mut p.start_maximized, "開啟時最大化");
                ui.checkbox(&mut p.pin_controls, "釘選控制列（一直顯示，不自動淡出）");
                ui.separator();
                ui.heading("外觀");
                let old = p.theme.clone();
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut p.theme, ColorTheme::Dark, "深色");
                    ui.selectable_value(&mut p.theme, ColorTheme::Light, "淺色");
                    ui.selectable_value(&mut p.theme, ColorTheme::System, "跟隨系統");
                });
                let theme_changed = old != p.theme;
                ui.horizontal(|ui| {
                    ui.label("介面大小");
                    if ui.add(DragValue::new(&mut p.ui_scale).speed(0.01).range(0.75..=2.5)
                        .fixed_decimals(2).suffix(" 倍")).changed()
                    {
                        ctx.set_zoom_factor(p.ui_scale);
                    }
                    if ui.button("還原").clicked() {
                        p.ui_scale = 1.;
                        ctx.set_zoom_factor(1.);
                    }
                });
                if theme_changed {
                    apply_theme(state, ctx);
                }
                ui.separator();
                ui.heading("編輯與原圖");
                ui.checkbox(&mut state.persistent_settings.keep_edits, "換圖時沿用目前的編輯");
                ui.collapsing("管理原圖備份", |ui| originals_ui(ui, state));
                ui.separator();
                #[cfg(windows)]
                crate::windows_associations::settings(ui);
                update_ui(ui, state);
                ui.separator();
                ui.strong("常用操作");
                let keys = &state.persistent_settings.shortcuts;
                use crate::shortcuts::InputEvent::{NextImage, PreviousImage};
                ui.label(format!("{} {} 換圖　·　滾輪縮放　·　雙擊全螢幕",
                    lookup(keys, &PreviousImage), lookup(keys, &NextImage)));
                ui.label("點工具列的百分比，切回原始大小。");
                ui.label("在「編輯」中可調整、畫記、裁切與另存新檔。");
            });
        });
    state.settings_enabled = open;
}

/// 查新版：開關、目前版本、查到的新版
fn update_ui(ui: &mut Ui, state: &mut OculanteState) {
    ui.heading("新版");
    if ui
        .checkbox(
            &mut state.persistent_settings.check_updates,
            "開啟時查有沒有新版（每天最多一次，會連 GitHub）",
        )
        .changed()
        && !state.persistent_settings.check_updates
    {
        // 開程式後還在等的那次就不送了
        state
            .update_cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
    ui.label(format!(
        "{} {}",
        crate::utils::APP_NAME,
        crate::update_check::current().label()
    ));
    ui.label("從 Oculante 改來（MIT 授權，原作者 Johann Woelper）");
    if let Some(release) = state.available_update() {
        ui.horizontal(|ui| {
            ui.label(format!("有新版 {}", release.version.label()));
            if ui.link("開啟下載頁").clicked() {
                super::top_bar::open_release_page(release.url());
            }
        });
    }
    let checking = state.update_check.is_some();
    let enabled = state.persistent_settings.check_updates && !checking;
    if ui
        .add_enabled(enabled, Button::new(if checking { "查詢中…" } else { "現在檢查" }))
        .clicked()
    {
        state.start_update_check(ui.ctx(), true);
    }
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
