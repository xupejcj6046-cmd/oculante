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

pub fn main_menu(ui: &mut Ui, state: &mut OculanteState) {
    let ctx = ui.ctx().clone();

    ui.horizontal_centered(|ui| {
        let mut changed_channels = false;

        if key_pressed(&ctx, state, RedChannel) {
            state.persistent_settings.current_channel = ColorChannel::Red;
            changed_channels = true;
        }
        if key_pressed(&ctx, state, GreenChannel) {
            state.persistent_settings.current_channel = ColorChannel::Green;
            changed_channels = true;
        }
        if key_pressed(&ctx, state, BlueChannel) {
            state.persistent_settings.current_channel = ColorChannel::Blue;
            changed_channels = true;
        }
        if key_pressed(&ctx, state, AlphaChannel) {
            state.persistent_settings.current_channel = ColorChannel::Alpha;
            changed_channels = true;
        }
        if key_pressed(&ctx, state, RGBChannel) {
            state.persistent_settings.current_channel = ColorChannel::Rgb;
            changed_channels = true;
        }
        if key_pressed(&ctx, state, RGBAChannel) {
            state.persistent_settings.current_channel = ColorChannel::Rgba;
            changed_channels = true;
        }

        // Force rgba while edit mode is open.
        // TODO: display of channels should be done through a shader
        if state.persistent_settings.edit_enabled
            && state.persistent_settings.current_channel != ColorChannel::Rgba
        {
            state.persistent_settings.current_channel = ColorChannel::Rgba;
            changed_channels = true;
        }

        // 右邊留給開啟、選單（和沒有標題列時的最小化、最大化、關閉）
        let own_buttons = !crate::window_config::has_decorations();
        let right_side = if own_buttons {
            ICON_SIZE * 10.8
        } else {
            ICON_SIZE * 3.5
        };
        let room = |ui: &Ui, needed: f32| ui.available_width() - right_side > needed;

        // 常用的放前面：上一張、下一張、排序、轉向、編輯、刪除、關閉圖片
        if state.scrubber.len() > 1 {
            if tooltip(
                bar_button(ui, format!("{CARET_LEFT} 上一張"), false),
                "上一張",
                &lookup(&state.persistent_settings.shortcuts, &PreviousImage),
                ui,
            )
            .clicked()
            {
                prev_image(state)
            }
            if tooltip(
                bar_button(ui, format!("下一張 {CARET_RIGHT}"), false),
                "下一張",
                &lookup(&state.persistent_settings.shortcuts, &NextImage),
                ui,
            )
            .clicked()
            {
                next_image(state)
            }
        }

        if state.current_path.is_some() && room(ui, 120.) {
            sort_menu(ui, state);
        }

        if state.current_image.is_some() {
            ui.separator();
            if room(ui, 70.)
                && bar_button(ui, "向左轉", false)
                    .on_hover_text("逆時針轉 90 度（在編輯面板按「存檔」才會寫進檔案）")
                    .clicked()
            {
                rotate_from_bar(state, false);
            }
            if room(ui, 70.)
                && bar_button(ui, "向右轉", false)
                    .on_hover_text("順時針轉 90 度（在編輯面板按「存檔」才會寫進檔案）")
                    .clicked()
            {
                rotate_from_bar(state, true);
            }
            if room(ui, 60.)
                && tooltip(
                    bar_button(
                        ui,
                        format!("{PENCIL_SIMPLE_LINE} 編輯"),
                        state.persistent_settings.edit_enabled,
                    ),
                    "裁切、轉向、調亮度、存檔",
                    &lookup(&state.persistent_settings.shortcuts, &EditMode),
                    ui,
                )
                .clicked()
            {
                state.persistent_settings.edit_enabled = !state.persistent_settings.edit_enabled;
            }
        }

        if state.current_path.is_some()
            && room(ui, 70.)
            && tooltip(
                bar_button(ui, format!("{TRASH} 刪除"), false),
                if DELETE_TO_TRASH {
                    "移到資源回收筒（之後可以從資源回收筒還原）"
                } else {
                    "刪除檔案"
                },
                &lookup(&state.persistent_settings.shortcuts, &DeleteFile),
                ui,
            )
            .clicked()
        {
            request_delete_current_file(ui.ctx(), state);
        }

        if state.current_image.is_some()
            && room(ui, 90.)
            && bar_button(ui, "關閉圖片", false)
                .on_hover_text("不看這張圖了，畫面清空。不會刪除檔案，也不會關掉程式。")
                .clicked()
        {
            close_image(state);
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

        // 色版（專業用）：只看紅、綠、藍或透明度
        if room(ui, 80.) {
            ui.add_enabled_ui(!state.persistent_settings.edit_enabled, |ui| {
                ui.spacing_mut().button_padding = Vec2::new(10., 0.);
                ui.spacing_mut().interact_size.y = BUTTON_HEIGHT_SMALL;
                ui.spacing_mut().combo_width = 1.;
                ui.spacing_mut().icon_width = 0.;

                let color = if ui.style().visuals.dark_mode {
                    WHITE
                } else {
                    BLACK
                };
                ui.style_mut().visuals.widgets.inactive.fg_stroke = Stroke::new(1., color);

                if !ui.style().visuals.dark_mode {
                    ui.style_mut().visuals.override_text_color = Some(WHITE);
                    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = BLACK;
                    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = BLACK;
                }

                egui::ComboBox::from_id_salt("channels")
                    .icon(blank_icon)
                    .selected_text(RichText::new(
                        state
                            .persistent_settings
                            .current_channel
                            .to_string()
                            .to_uppercase(),
                    ))
                    .show_ui(ui, |ui| {
                        for channel in ColorChannel::iter() {
                            let r = ui.selectable_value(
                                &mut state.persistent_settings.current_channel,
                                channel,
                                RichText::new(channel.to_string().to_uppercase()),
                            );

                            if tooltip(
                                r,
                                &channel.to_string(),
                                &channel.hotkey(&state.persistent_settings.shortcuts),
                                ui,
                            )
                            .clicked()
                            {
                                changed_channels = true;
                            }
                        }
                    })
                    .response
                    .on_hover_text("色版：只看紅、綠、藍或透明度");
            });
        }

        // Channel changes are picked up by the renderer each frame via
        // persistent_settings.current_channel — no GPU state update needed here.
        _ = changed_channels;

        drag_area(ui, state);

        ui.add_space((ui.available_width() - right_side + ICON_SIZE / 2.).max(0.));

        if unframed_button(FOLDER, ui)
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

/// While one channel is shown, a note at the bottom of the image area says which
/// and how to get back, in the middle of what the panels leave. The top bar drew it
/// before and cut it off, also in 0.9.6 (#816).
pub fn channel_notice(ui: &Ui, state: &OculanteState) {
    if state.persistent_settings.current_channel == ColorChannel::Rgba {
        return;
    }
    let mut job = LayoutJob::simple(
        format!(
            "正在看 {} 色版，按「{}」回到全彩。",
            state.persistent_settings.current_channel,
            ColorChannel::Rgba.hotkey(&state.persistent_settings.shortcuts)
        ),
        FontId::proportional(13.),
        TEXT.of(ui),
        1000.,
    );
    job.halign = Align::Center;
    let galley = ui.painter().layout_job(job);
    let pos = ui.max_rect().shrink(50.).center_bottom();
    ui.painter().rect_filled(
        galley.rect.translate(pos.to_vec2()).expand(8.),
        ui.get_rounding(BUTTON_HEIGHT_SMALL),
        opacity(FIELD.of(ui), Opacity::Strong),
    );
    ui.painter().galley(pos, galley, TEXT.of(ui));
}

pub fn draw_hamburger_menu(ui: &mut Ui, state: &mut OculanteState) {
    let ctx = ui.ctx().clone();

    ui.scope(|ui| {
        // maybe override font size?
        ui.style_mut().visuals.button_frame = false;
        ui.style_mut().visuals.widgets.inactive.expansion = 20.;
        ui.style_mut().override_text_style = Some(egui::TextStyle::Heading);

        ui.menu_button(RichText::new(LIST).size(ICON_SIZE), |ui| {
            if ui.styled_button(format!("{MOVE} 重設檢視（整張放進視窗）")).clicked() {
                state.reset_image = true;
                ui.close();
            }

            if ui.styled_button(format!("{FRAME} 原始大小 1:1")).clicked() {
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
