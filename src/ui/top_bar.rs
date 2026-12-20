use super::*;
use crate::appstate::OculanteState;
use crate::filebrowser::BrowserDir;
use crate::shortcuts::InputEvent::*;
use crate::utils::*;

#[cfg(not(any(target_os = "netbsd", target_os = "freebsd")))]
use egui::*;

/// 工具列上的文字按鈕，選到的用強調色
fn bar_button(ui: &mut Ui, text: impl Into<String>, selected: bool) -> Response {
    let mut text = RichText::new(text.into());
    if selected {
        text = text.color(accent_color(ui.ctx()));
    }
    ui.add(Button::new(text).min_size(vec2(0., BUTTON_HEIGHT_SMALL)))
}

/// 排序方式：下一張、上一張照這個順序走，跟開檔視窗用同一個設定
fn sort_menu(ui: &mut Ui, state: &mut OculanteState) {
    use crate::file_sort::SortBy;
    let sort = &mut state.volatile_settings.file_sort;
    let arrow = if sort.descending { "↓" } else { "↑" };
    ui.menu_button(format!("排序：{} {arrow}", sort.by.label()), |ui| {
        ui.label(RichText::new("上一張、下一張照這個順序").small());
        for by in SortBy::iter() {
            if ui.selectable_label(sort.by == by, by.label()).clicked() {
                sort.by = by;
            }
        }
        ui.separator();
        if ui
            .selectable_label(!sort.descending, "↑ 由小到大（A→Z、舊→新）")
            .clicked()
        {
            sort.descending = false;
        }
        if ui
            .selectable_label(sort.descending, "↓ 由大到小（Z→A、新→舊）")
            .clicked()
        {
            sort.descending = true;
        }
    })
    .response
    .on_hover_text("改變資料夾裡圖片的順序");
}

#[derive(Clone, Copy, PartialEq)]
enum WindowButton {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// 跟 Windows 標題列一樣的最小化、最大化／還原、關閉按鈕，用線畫，不靠圖示字型
fn window_button(ui: &mut Ui, kind: WindowButton) -> Response {
    let size = vec2(ICON_SIZE * 1.6, ICON_SIZE * 1.4);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() {
        let fill = if kind == WindowButton::Close {
            RED
        } else {
            visuals.weak_bg_fill
        };
        ui.painter().rect_filled(rect, 0., fill);
    }
    let color = if response.hovered() && kind == WindowButton::Close {
        WHITE
    } else {
        visuals.fg_stroke.color
    };
    let stroke = Stroke::new(1., color);
    let c = rect.center();
    let h = 5.;
    let painter = ui.painter();
    match kind {
        WindowButton::Minimize => {
            painter.line_segment([c + vec2(-h, 0.), c + vec2(h, 0.)], stroke);
        }
        WindowButton::Maximize => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(2. * h, 2. * h)),
                0.,
                stroke,
                StrokeKind::Inside,
            );
        }
        WindowButton::Restore => {
            let front = Rect::from_min_size(c + vec2(-h, -h + 2.), vec2(2. * h - 2., 2. * h - 2.));
            painter.rect_stroke(front, 0., stroke, StrokeKind::Inside);
            // 後面那個只露出上面和右邊
            painter.line_segment([c + vec2(-h + 2., -h + 2.), c + vec2(-h + 2., -h)], stroke);
            painter.line_segment([c + vec2(-h + 2., -h), c + vec2(h, -h)], stroke);
            painter.line_segment([c + vec2(h, -h), c + vec2(h, h - 2.)], stroke);
            painter.line_segment([c + vec2(h, h - 2.), c + vec2(h - 2., h - 2.)], stroke);
        }
        WindowButton::Close => {
            painter.line_segment([c + vec2(-h, -h), c + vec2(h, h)], stroke);
            painter.line_segment([c + vec2(-h, h), c + vec2(h, -h)], stroke);
        }
    }
    response
}

/// 沒有系統標題列時，工具列右上角畫最小化、最大化／還原、關閉
fn window_buttons(ui: &mut Ui, ctx: &Context) {
    let maximized = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
    if window_button(ui, WindowButton::Minimize)
        .on_hover_text("最小化")
        .clicked()
    {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
    let (kind, tip) = if maximized {
        (WindowButton::Restore, "還原")
    } else {
        (WindowButton::Maximize, "最大化")
    };
    if window_button(ui, kind).on_hover_text(tip).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    if window_button(ui, WindowButton::Close)
        .on_hover_text("關閉程式")
        .clicked()
    {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

/// 從工具列轉向：打開編輯面板，在那裡存檔
fn rotate_from_bar(state: &mut OculanteState, clockwise: bool) {
    state.persistent_settings.edit_enabled = true;
    let edit = &mut state.edit_state;
    crate::ui::simple_edit::rotate(&mut edit.image_op_stack, &mut edit.simple, clockwise);
    state.reset_image = true;
}

/// A magnification step must never jump in the opposite direction.
fn stepped_zoom(cur: f32, up: bool) -> Option<f32> {
    const STEP: f32 = 1.25;
    const MAX: f32 = 40.0;
    const MIN: f32 = 0.01;
    if !cur.is_finite() || cur <= 0. {
        return None;
    }
    match up {
        true if cur < MAX => Some((cur * STEP).min(MAX)),
        false if cur > MIN => Some((cur / STEP).max(MIN)),
        _ => None,
    }
}

fn view_tools(ui: &mut Ui, s: &mut OculanteState, wide: bool) {
    if bar_button(ui, "看整張", false)
        .on_hover_text("整張圖片置中顯示，縮放到視窗內")
        .clicked()
    {
        s.reset_image = true;
    }
    let cur = s.image_geometry.scale;
    let mut target = None;
    if wide {
        let down = stepped_zoom(cur, false);
        if ui.add_enabled_ui(down.is_some(), |ui| bar_button(ui, "−", false))
            .inner.on_hover_text("縮小").clicked()
        {
            target = down;
        }
    }
    let pct = cur * 100.;
    let label = if !cur.is_finite() || cur <= 0. { "—".to_owned() }
        else if pct >= 10. { format!("{pct:.0}%") }
        else if pct >= 0.01 { format!("{pct:.2}%") }
        else { "<0.01%".to_owned() };
    if bar_button(ui, label, false)
        .on_hover_text("點一下切回 100%　｜　滾輪以中心縮放")
        .clicked()
    {
        target = Some(1.);
    }
    if wide {
        let up = stepped_zoom(cur, true);
        if ui.add_enabled_ui(up.is_some(), |ui| bar_button(ui, "＋", false))
            .inner.on_hover_text("放大").clicked()
        {
            target = up;
        }
    }
    if let Some(z) = target {
        set_zoom(z, None, s);
        s.reset_image = false;
    }
}

#[cfg(test)]
mod toolbar_zoom_tests {
    use super::stepped_zoom;
    #[test]
    fn no_reverse_jump_on_tiny_or_oversized_fit() {
        assert_eq!(stepped_zoom(0.001, false), None);
        let next = stepped_zoom(0.001, true).unwrap();
        assert!(next > 0.001 && next < 0.002);
        assert_eq!(stepped_zoom(39.9, true), Some(40.));
        assert_eq!(stepped_zoom(41., true), None);
        assert_eq!(stepped_zoom(0.011, false), Some(0.01));
        for bad in [f32::NAN, 0., -1., f32::INFINITY] {
            assert_eq!(stepped_zoom(bad, false), None);
            assert_eq!(stepped_zoom(bad, true), None);
        }
    }
    #[test]
    fn one_zoom_step_each_way_recovers_original() {
        assert_eq!(stepped_zoom(stepped_zoom(1., true).unwrap(), false), Some(1.));
    }
}

pub fn main_menu(ui: &mut Ui, state: &mut OculanteState) {
    let ctx = ui.ctx().clone();

    ui.horizontal_centered(|ui| {
        // 右邊留給開啟、選單（和沒有標題列時的最小化、最大化、關閉）
        let own_buttons = !crate::window_config::has_decorations();
        let width = ui.available_width();
        let show_text = width >= 720.;
        let right_side = (if own_buttons { 230. } else { 94. }) + if show_text { 78. } else { 0. };
        let room = |ui: &Ui, needed: f32| ui.available_width() - right_side > needed + 38.;
        let nav = state.scrubber.len() > 1;
        if nav && room(ui, 74.) {
            let full = room(ui, 460.);
            if tooltip(
                bar_button(ui, if full { format!("{CARET_LEFT} 上一張") } else { CARET_LEFT.to_string() }, false),
                "上一張　·　Page Up 或滑鼠後退鍵", &lookup(&state.persistent_settings.shortcuts, &PreviousImage), ui,
            ).clicked() {
                prev_image(state)
            }
            if tooltip(
                bar_button(ui, if full { format!("下一張 {CARET_RIGHT}") } else { CARET_RIGHT.to_string() }, false),
                "下一張　·　空白鍵、Page Down 或滑鼠前進鍵", &lookup(&state.persistent_settings.shortcuts, &NextImage), ui,
            ).clicked() {
                next_image(state)
            }
        }
        if state.current_image.is_some() {
            if nav && room(ui, 530.) {
                ui.label(RichText::new(format!("{} / {}", state.scrubber.index + 1, state.scrubber.len())).weak())
                    .on_hover_text("目前張數 / 全部張數");
            }
            if room(ui, 162.) {
                if nav { ui.separator(); }
                let wide = room(ui, 311.);
                view_tools(ui, state, wide);
            } else if room(ui, 77.) && bar_button(ui, "看整張", false).clicked() {
                state.reset_image = true;
            }

            if room(ui, 100.) {
                ui.separator();
                let editing = state.persistent_settings.edit_enabled;
                let text = if editing { "收合編輯" } else { "編輯" };
                if tooltip(
                    bar_button(ui, format!("{PENCIL_SIMPLE_LINE} {text}"), editing),
                    "調整、濾鏡、畫圖、裁切與存檔", &lookup(&state.persistent_settings.shortcuts, &EditMode), ui,
                ).clicked() {
                    state.persistent_settings.edit_enabled = !editing;
                }
            }
            if room(ui, 62.) && !state.persistent_settings.advanced_edit
                && ui.add_enabled_ui(simple_edit::can_quick_crop(state), |ui| bar_button(ui, "裁切", false))
                    .inner.on_hover_text("直接在圖片上拉框，再按「套用裁切」").clicked()
            {
                simple_edit::quick_crop(&ctx, state);
            }
            if room(ui, 71.) && bar_button(ui, "右轉", false)
                .on_hover_text("順時針轉 90 度，存檔後才會改到檔案").clicked() {
                rotate_from_bar(state, true);
            }
            if room(ui, 71.) && bar_button(ui, "左轉", false)
                .on_hover_text("逆時針轉 90 度，存檔後才會改到檔案").clicked() {
                rotate_from_bar(state, false);
            }
            if state.current_path.is_some() && room(ui, 152.) {
                ui.separator();
                sort_menu(ui, state);
            }
        }

        if state.current_path.is_some() && !state.is_loaded {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::default());
                if room(ui, 120.) {
                    ui.label(format!(
                        "載入中 {}",
                        state
                            .current_path
                            .as_ref()
                            .map(|p| p.file_name().unwrap_or_default())
                            .map(|p| p.to_string_lossy().to_string())
                            .unwrap_or_default()
                    ));
                }
            });
            ctx.request_repaint();
        }

        // 不常用的放後面，視窗窄就不顯示
        if state.current_image.is_some() && room(ui, 40.) {
            ui.separator();
            if tooltip(
                unframed_button_colored(INFO, state.persistent_settings.info_enabled, ui),
                "圖片資訊",
                &lookup(&state.persistent_settings.shortcuts, &InfoMode),
                ui,
            )
            .clicked()
            {
                state.persistent_settings.info_enabled = !state.persistent_settings.info_enabled;
            }
        }

        // 全螢幕一直看得到（Esc 或再按一次離開）
        if tooltip(
                unframed_button(ARROWS_OUT_SIMPLE, ui),
                "全螢幕（Esc 或再按一次離開）",
                &lookup(&state.persistent_settings.shortcuts, &Fullscreen),
                ui,
            )
            .clicked()
        {
            toggle_fullscreen(&ctx, state);
        }

        if room(ui, 40.)
            && tooltip(
                unframed_button_colored(ARROW_LINE_UP, state.always_on_top, ui),
                "視窗置頂",
                &lookup(&state.persistent_settings.shortcuts, &AlwaysOnTop),
                ui,
            )
            .clicked()
        {
            state.always_on_top = !state.always_on_top;
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if state.always_on_top {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            }));
        }

        drag_area(ui, state);

        ui.add_space((ui.available_width() - right_side + ICON_SIZE / 2.).max(0.));

        if unframed_button(if show_text { format!("{FOLDER} 開啟") } else { FOLDER.to_owned() }, ui)
            .on_hover_text("開啟圖片（按住 Shift 從目前圖片的資料夾開始）")
            .clicked()
        {
            state.filebrowser_last_dir = if ctx.input(|i| i.modifiers.shift) {
                BrowserDir::CurrentImageDir
            } else {
                BrowserDir::LastOpenDir
            };

            #[cfg(feature = "file_open")]
            browse_for_image_path(state);
            #[cfg(not(feature = "file_open"))]
            {
                use crate::filebrowser::BrowserState;

                let path_override = state.filebrowser_path();
                BrowserState::check_refresh_entries(
                    ui,
                    state.filebrowser_last_dir,
                    Some(&path_override),
                );
                ui.ctx().data_mut(|w| {
                    w.insert_temp(Id::new(crate::filebrowser::START_PATH_ID), path_override)
                });

                crate::ui::open_popup(ui.ctx(), Id::new(window_id::OPEN));
            }
        }

        draw_hamburger_menu(ui, state);

        // 沒有標題列時，右上角放最小化、最大化／還原、關閉，順序跟 Windows 一樣
        if own_buttons {
            ui.add_space(ICON_SIZE / 2.);
            window_buttons(ui, &ctx);
        }

        // Display an indication in the top bar to see when/if and how many updates happen
        #[cfg(debug_assertions)]
        {
            let dt = ctx.input(|i| i.stable_dt);
            let fps = if dt > 0.0 { 1.0 / dt } else { 0.0 };
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                Id::new("debug_overlay"),
            ));
            let pos = ctx.content_rect().center_bottom() + vec2(-30., -60.);
            if ctx.has_requested_repaint() {
                painter.circle(pos, 6., RED, Stroke::NONE);
            }
            painter.text(
                pos + vec2(12., 0.),
                Align2::LEFT_CENTER,
                format!("{:.0} fps  pass {}", fps, ctx.cumulative_pass_nr()),
                FontId::proportional(11.),
                RED,
            );
        }
    });
}

pub fn draw_hamburger_menu(ui: &mut Ui, state: &mut OculanteState) {
    let ctx = ui.ctx().clone();

    ui.scope(|ui| {
        // maybe override font size?
        ui.style_mut().visuals.button_frame = false;
        ui.style_mut().visuals.widgets.inactive.expansion = 20.;
        ui.style_mut().override_text_style = Some(egui::TextStyle::Heading);

        let menu = if ctx.content_rect().width() >= 720. { format!("{LIST} 更多") } else { LIST.to_owned() };
        ui.menu_button(RichText::new(menu).size(ICON_SIZE), |ui| {
            if state.current_image.is_some() {
                let editing = state.persistent_settings.edit_enabled;
                if ui.styled_button(if editing { "收合編輯面板" } else { "編輯圖片" }).clicked() {
                    state.persistent_settings.edit_enabled = !editing;
                    ui.close();
                }
                if simple_edit::can_quick_crop(state) && ui.styled_button("拉框裁切").clicked() {
                    simple_edit::quick_crop(&ctx, state);
                    ui.close();
                }
                if state.current_path.is_some() {
                    sort_menu(ui, state);
                }
                ui.separator();
            }
            if ui.styled_button(format!("{MOVE} 看整張（固定置中）")).clicked() {
                state.reset_image = true;
                ui.close();
            }

            if ui.styled_button(format!("{FRAME} 原始大小 100%")).clicked() {
                set_zoom(
                    1.0,
                    Some(nalgebra::Vector2::new(
                        state.window_size.x / 2.,
                        state.window_size.y / 2.,
                    )),
                    state,
                );
                ui.close();
            }

            let shift_held = ui.input(|i| i.modifiers.shift);

            if shift_held {
                if let Some(path) = &state.current_path
                    && ui
                        .styled_button(format!("{FILE} 複製檔案路徑"))
                        .on_hover_text("把檔案路徑複製到剪貼簿")
                        .clicked()
                {
                    clipboard_copy_path(path);
                    state.send_message_info("已複製路徑");
                    ui.close();
                }
            // The keys for copy and paste are handled with the other shortcuts, also
            // while the menu is open. Handled here as well, they did everything twice.
            } else if let Some(img) = effective_image(state)
                && ui
                    .styled_button(format!("{COPY} 複製圖片"))
                    .on_hover_text("把圖片複製到剪貼簿（按住 Shift 改成複製路徑）")
                    .clicked()
            {
                clipboard_copy(img);
                ui.close();
            }

            if ui
                .styled_button(format!("{CLIPBOARD} 貼上圖片"))
                .on_hover_text("從剪貼簿貼上圖片")
                .clicked()
            {
                match clipboard_to_image() {
                    Ok(img) => {
                        state.current_path = None;
                        // Stop in the event that an animation is running
                        state.player.stop();
                        _ = state
                            .player
                            .image_sender
                            .send(crate::utils::Frame::new_still(img));
                        ctx.request_repaint();
                        // Since pasted data has no path, make sure it's not set
                        state.send_message_info("已貼上圖片");
                    }
                    Err(e) => state.send_message_err(&e.to_string()),
                }
                ui.close();
            }

            if state.current_path.is_some()
                && ui
                    .styled_button(format!("{PLACEHOLDER} 從清單移除這張"))
                    .on_hover_text("跳到下一張，這張先不看。不會刪除檔案。")
                    .clicked()
            {
                clear_image(state);
                ui.close();
            }

            if state.current_image.is_some() {
                ui.separator();
                if ui.styled_button("關閉圖片").on_hover_text("保留原檔，回到開啟畫面").clicked() {
                    close_image(state);
                    ui.close();
                }
                if state.current_path.is_some() {
                    let action = if DELETE_TO_TRASH { "移到資源回收筒…" } else { "刪除檔案…" };
                    if ui.styled_button(format!("{TRASH} {action}")).clicked() {
                        request_delete_current_file(ui.ctx(), state);
                        ui.close();
                    }
                }
                ui.separator();
            }
            if ui.styled_button(format!("{GEAR} 偏好設定")).clicked() {
                state.settings_enabled = !state.settings_enabled;
                ui.close();
            }

            if ui.styled_button(format!("{EXIT} 結束程式")).clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }

            ui.styled_menu_button(format!("{CLOCK} 最近開啟"), |ui| {
                ui.set_max_width(300.0);
                if state.volatile_settings.recent_images.is_empty() {
                    ui.label("還沒有開過圖片");
                } else {
                    for r in &state.volatile_settings.recent_images.clone() {
                        let ext = r
                            .extension()
                            .map(|e| e.to_string_lossy().to_uppercase())
                            .unwrap_or_default();
                        let filename = r
                            .file_stem()
                            .map(|f| f.to_string_lossy().to_string())
                            .unwrap_or_default();

                        let res = ui.horizontal(|ui| {
                            let (background, text) = selection_colors(ui);
                            let (_, icon_rect) = ui.allocate_space(Vec2::splat(24.));
                            ui.painter().rect(
                                icon_rect,
                                4.0,
                                background,
                                Stroke::NONE,
                                StrokeKind::Inside,
                            );
                            ui.painter().text(
                                icon_rect.center(),
                                Align2::CENTER_CENTER,
                                &ext,
                                FontId::proportional(9.),
                                text,
                            );
                            ui.add(
                                egui::Button::new(RichText::new(&filename))
                                    .min_size(vec2(300.0, 0.0))
                                    .truncate(),
                            )
                            .clicked()
                        });

                        if res.inner {
                            state.load(r);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui
                        .add(
                            egui::Button::new(RichText::new("清除紀錄"))
                                .min_size(vec2(300.0, 0.0))
                                .truncate(),
                        )
                        .clicked()
                    {
                        state.volatile_settings.recent_images.clear();
                        ui.close();
                    }
                }
            });
        });
    });
}
