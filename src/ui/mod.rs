const ICON_SIZE: f32 = 24. * 0.8;
pub const BUTTON_HEIGHT_LARGE: f32 = 35.;
pub const BUTTON_HEIGHT_SMALL: f32 = 24.;
pub const PANEL_WIDTH: f32 = 260.0;

mod info_ui;
pub use info_ui::info_ui;
mod settings_ui;
pub use settings_ui::settings_ui;
mod top_bar;
pub use top_bar::*;
mod edit_ui;
pub use edit_ui::edit_ui;
pub(crate) mod simple_edit;
pub use simple_edit::SimpleEdit;
pub(crate) mod annotate;
mod colors;
pub use colors::*;
mod theme;
pub use theme::*;
#[cfg_attr(feature = "file_open", allow(dead_code))]
mod thumbnail_rendering;
pub use thumbnail_rendering::*;

#[cfg(feature = "file_open")]
use crate::filebrowser::browse_for_image_path;
use crate::icons::*;
use crate::utils::*;
use egui::{self, *};
use image::DynamicImage;
use log::{debug, error, info};
#[cfg(not(any(target_os = "netbsd", target_os = "freebsd")))]
use mouse_position::mouse_position::Mouse;
use std::{f32, ops::RangeInclusive, path::Path, time::Instant};
use strum::IntoEnumIterator;
use text::{LayoutJob, TextWrapping};

#[cfg(not(feature = "file_open"))]
use crate::filebrowser;

use crate::{
    appstate::OculanteState,
    file_encoder::FileEncoder,
    image_editing::{
        ScaleFilter, process_pixels,
    },
    settings::{ColorTheme, set_system_theme},
    shortcuts::lookup,
    thumbnails::{self, THUMB_CAPTION_HEIGHT, THUMB_SIZE, Thumbnails},
};


pub trait EguiExt {
    fn label_i(&mut self, _text: impl Into<WidgetText>) -> Response {
        unimplemented!()
    }

    fn styled_slider<Num: emath::Numeric>(
        &mut self,
        _value: &mut Num,
        _range: RangeInclusive<Num>,
    ) -> Response {
        unimplemented!()
    }

    fn styled_checkbox(&mut self, _checked: &mut bool, _text: impl Into<WidgetText>) -> Response {
        unimplemented!()
    }

    fn styled_button(&mut self, _text: impl Into<WidgetText>) -> Response {
        unimplemented!()
    }

    fn styled_menu_button(
        &mut self,
        _title: impl Into<WidgetText>,
        _add_contents: impl FnOnce(&mut Ui),
    ) -> Response {
        unimplemented!()
    }

    #[cfg_attr(feature = "file_open", allow(dead_code))]
    fn styled_selectable_label(&mut self, _active: bool, _text: impl Into<WidgetText>) -> Response {
        unimplemented!()
    }

    fn _styled_label(&mut self, _text: impl Into<WidgetText>) -> Response {
        unimplemented!()
    }

    fn slider_timeline<Num: emath::Numeric>(
        &mut self,
        _value: &mut Num,
        _range: RangeInclusive<Num>,
    ) -> Response {
        unimplemented!()
    }

    fn get_rounding(&self, _height: f32) -> u8 {
        unimplemented!()
    }

}

impl EguiExt for Ui {
    fn get_rounding(&self, height: f32) -> u8 {
        if height > 25. {
            self.style().visuals.widgets.inactive.corner_radius.ne * 2
        } else {
            self.style().visuals.widgets.inactive.corner_radius.ne
        }
    }

    fn styled_checkbox(&mut self, checked: &mut bool, text: impl Into<WidgetText>) -> Response {
        let color = accent_color(self.ctx());
        let text = text.into();
        let spacing = &self.spacing();
        let icon_width = spacing.icon_width;
        let icon_spacing = spacing.icon_spacing;

        let (galley, mut desired_size) = if text.is_empty() {
            (None, vec2(icon_width, 0.0))
        } else {
            let total_extra = vec2(icon_width + icon_spacing, 0.0);
            let wrap_width = self.available_width() - total_extra.x;
            let galley = text.into_galley(self, None, wrap_width, TextStyle::Button);
            let mut desired_size = total_extra + galley.size();
            desired_size = desired_size.at_least(spacing.interact_size);
            (Some(galley), desired_size)
        };

        desired_size = desired_size.at_least(Vec2::splat(spacing.interact_size.y));
        desired_size.y = desired_size.y.max(icon_width);
        let (rect, mut response) = self.allocate_exact_size(desired_size, Sense::click());

        if response.clicked() {
            *checked = !*checked;
            response.mark_changed();
        }
        response.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::Checkbox,
                *checked,
                false,
                galley.as_ref().map_or("", |x| x.text()),
            )
        });

        if self.is_rect_visible(rect) {
            #[expect(
                clippy::disallowed_methods,
                reason = "a checkbox is drawn in every visual state it has"
            )]
            let visuals = self.style().interact(&response);
            let (small_icon_rect, big_icon_rect) = self.spacing().icon_rectangles(rect);
            self.painter().add(epaint::RectShape::new(
                big_icon_rect.expand(visuals.expansion),
                visuals.corner_radius,
                if *checked {
                    // a dark shade of the accent, as behind what is selected
                    selection_colors(self).0
                } else {
                    visuals.weak_bg_fill
                },
                visuals.bg_stroke,
                StrokeKind::Inside,
            ));
            if *checked {
                // Check mark:
                let mut stroke = visuals.fg_stroke;
                stroke.color = color;
                self.painter().add(Shape::line(
                    vec![
                        pos2(small_icon_rect.left(), small_icon_rect.center().y),
                        pos2(
                            small_icon_rect.center().x - 1.,
                            small_icon_rect.bottom() - 1.,
                        ),
                        pos2(small_icon_rect.right(), small_icon_rect.top() + 1.),
                    ],
                    stroke,
                ));
            }
            if let Some(galley) = galley {
                let text_pos = pos2(
                    rect.min.x + icon_width + icon_spacing,
                    rect.center().y - 0.5 * galley.size().y,
                );
                self.painter()
                    .galley(text_pos, galley, visuals.text_color());
            }
        }

        response
    }

    /// Draw a justified icon from a string containing an emoji
    fn label_i(&mut self, text: impl Into<WidgetText>) -> Response {
        let text: WidgetText = text.into();
        let text = text.text();

        let (icon, description) = parse_icon_plus_text(text);
        let icon = icon.unwrap_or_default();

        self.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(
                RichText::new(icon).color(accent_color(ui.ctx())),
            ));
            ui.label(RichText::new(description).color(TEXT.of(ui)));
        })
        .response
    }

    /// Unselectable label
    fn styled_menu_button(
        &mut self,
        title: impl Into<WidgetText>,
        add_contents: impl FnOnce(&mut Ui),
    ) -> Response {
        let text: WidgetText = title.into();
        let text = text.text();

        let (icon, description) = parse_icon_plus_text(text);
        let icon = icon.unwrap_or_default();

        let spacing = if icon.is_empty() { "" } else { "       " };
        self.spacing_mut().button_padding = Vec2::new(0., 10.);

        let r = self.menu_button(format!("{spacing}{description}"), add_contents);

        let mut icon_pos = r.response.rect.left_center();
        icon_pos.x += 16.;

        self.painter().text(
            icon_pos,
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(16.),
            accent_color(self.ctx()),
        );

        r.response
    }

    /// Draw a justified icon from a string starting with an emoji
    fn styled_button(&mut self, text: impl Into<WidgetText>) -> Response {
        let text: WidgetText = text.into();
        let text = text.text();

        let (icon, description) = parse_icon_plus_text(text);
        let icon = icon.unwrap_or_default();

        let spacing = if icon.is_empty() { "" } else { "       " };
        let r = self.add(
            egui::Button::new(format!("{spacing}{description}"))
                .corner_radius(self.get_rounding(BUTTON_HEIGHT_LARGE))
                .min_size(vec2(140., BUTTON_HEIGHT_LARGE)),
        );

        let mut icon_pos = r.rect.left_center();
        icon_pos.x += 16.;

        self.painter().text(
            icon_pos,
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(16.),
            accent_color(self.ctx()),
        );
        r
    }

    /// Draw a justified icon from a string starting with an emoji
    fn styled_selectable_label(&mut self, _active: bool, text: impl Into<WidgetText>) -> Response {
        let text: WidgetText = text.into();
        let text = text.text();

        let icon_size = 12.;

        let (icon, description) = parse_icon_plus_text(text);
        let icon = icon.unwrap_or_default();

        self.spacing_mut().button_padding = Vec2::new(8., 0.);
        let spacing = if icon.is_empty() { "" } else { "  " };
        let r = self.add(
            egui::Button::new(format!("{description}{spacing}"))
                .corner_radius(self.get_rounding(BUTTON_HEIGHT_LARGE))
                .min_size(vec2(0., BUTTON_HEIGHT_LARGE)), // .shortcut_text("sds")
        );

        let mut icon_pos = r.rect.right_center();
        icon_pos.x -= icon_size;

        self.painter().text(
            icon_pos,
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(icon_size),
            accent_color(self.ctx()),
        );
        r
    }


    fn styled_slider<Num: emath::Numeric>(
        &mut self,
        value: &mut Num,
        range: RangeInclusive<Num>,
    ) -> Response {
        self.scope(|ui| {
            let height = 7.4;
            let rounding = 6;

            ui.style_mut().spacing.interact_size.y = 18.;
            ui.style_mut().spacing.slider_rail_height = height;

            let color = accent_color(ui.ctx());
            let style = ui.style_mut();
            // the filled part of the rail, egui takes the color of what is selected
            style.visuals.selection.bg_fill = color;

            // Use fg_stroke for the rail appearance
            style.visuals.widgets.inactive.fg_stroke.width = height;
            style.visuals.widgets.inactive.fg_stroke.color = color;
            style.visuals.widgets.inactive.corner_radius = style
                .visuals
                .widgets
                .inactive
                .corner_radius
                .at_least(rounding);

            style.visuals.widgets.hovered.fg_stroke.width = height;
            style.visuals.widgets.hovered.fg_stroke.color = color;
            style.visuals.widgets.hovered.corner_radius = style
                .visuals
                .widgets
                .hovered
                .corner_radius
                .at_least(rounding);

            style.visuals.widgets.active.fg_stroke.width = height;
            style.visuals.widgets.active.fg_stroke.color = color;
            style.visuals.widgets.active.corner_radius = style
                .visuals
                .widgets
                .active
                .corner_radius
                .at_least(rounding);

            ui.horizontal(|ui| {
                let r = ui.add(
                    Slider::new(value, range)
                        .trailing_fill(true)
                        .handle_shape(style::HandleShape::Rect { aspect_ratio: 2.1 })
                        .show_value(false)
                        .integer(),
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(40.0, ui.available_height()),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.monospace(format!("{:.0}", value.to_f64()));
                    },
                );
                r
            })
            .inner
        })
        .inner
    }

    fn slider_timeline<Num: emath::Numeric>(
        &mut self,
        value: &mut Num,
        range: RangeInclusive<Num>,
    ) -> Response {
        self.scope(|ui| {
            let color = accent_color(ui.ctx());
            let available_width = ui.available_width() * 1. - 60.;
            let style = ui.style_mut();
            style.spacing.interact_size.y = 18.;

            style.visuals.widgets.hovered.bg_fill = color;
            style.visuals.widgets.hovered.fg_stroke.width = 0.;
            style.visuals.widgets.hovered.expansion = -1.5;

            style.visuals.widgets.active.bg_fill = color;
            style.visuals.widgets.active.fg_stroke.width = 0.;
            style.visuals.widgets.active.expansion = -2.5;

            style.visuals.widgets.inactive.fg_stroke.width = 5.0;
            style.visuals.widgets.inactive.fg_stroke.color = color;
            // style.visuals.widgets.inactive.rounding =
            //     style.visuals.widgets.inactive.rounding.at_least(20.);
            style.visuals.widgets.inactive.corner_radius =
                style.visuals.widgets.inactive.corner_radius.at_least(18);

            style.visuals.widgets.inactive.expansion = -5.0;

            style.spacing.slider_width = available_width;

            ui.horizontal(|ui| {
                let r = ui.add(
                    Slider::new(value, range.clone())
                        .handle_shape(style::HandleShape::Rect { aspect_ratio: 2.1 })
                        .show_value(false)
                        .integer(),
                );
                ui.monospace(format!(
                    "{:.0}/{:.0}",
                    value.to_f64() + 1.,
                    range.end().to_f64() + 1.
                ));
                r
            })
            .inner
        })
        .inner
    }
}

fn parse_icon_plus_text(line: &str) -> (Option<String>, String) {
    use unicode_segmentation::UnicodeSegmentation;

    let trimmed = line.trim();

    // Helper to check if a grapheme is an "icon" (e.g., Private Use Area: U+E000 to U+F8FF)
    fn is_icon(grapheme: &str) -> bool {
        grapheme.chars().next().is_some_and(|c| {
            let code = c as u32;
            (0xE000..=0xF8FF).contains(&code) // Adjust range based on your icons
        })
    }

    // 1) Check for icon at the front
    if let Some((candidate, remainder)) = trimmed.split_once(' ')
        && candidate.graphemes(true).count() == 1
        && is_icon(candidate)
    {
        return (Some(candidate.to_owned()), remainder.to_owned());
    }

    // 2) Check for icon at the end
    if let Some((remainder, candidate)) = trimmed.rsplit_once(' ')
        && candidate.graphemes(true).count() == 1
        && is_icon(candidate)
    {
        return (Some(candidate.to_owned()), remainder.to_owned());
    }

    // 3) No icon found
    (None, trimmed.to_owned())
}

// TODO redo as impl UI
pub fn tooltip(r: Response, tooltip: &str, hotkey: &str, _ui: &mut Ui) -> Response {
    r.on_hover_ui(|ui| {
        let (background, text) = selection_colors(ui);
        ui.horizontal(|ui| {
            ui.label(tooltip);
            ui.label(
                RichText::new(hotkey)
                    .monospace()
                    .color(text)
                    .background_color(background),
            );
        });
    })
}

// TODO redo as impl UI
pub fn unframed_button(text: impl Into<String>, ui: &mut Ui) -> Response {
    ui.add(egui::Button::new(RichText::new(text).size(ICON_SIZE)).frame(false))
}

pub fn unframed_button_colored(text: impl Into<String>, is_colored: bool, ui: &mut Ui) -> Response {
    if is_colored {
        ui.add(
            egui::Button::new(
                RichText::new(text)
                    .size(ICON_SIZE)
                    .color(accent_color(ui.ctx())),
            )
            .frame(false),
        )
    } else {
        ui.add(egui::Button::new(RichText::new(text).size(ICON_SIZE)).frame(false))
    }
}

pub fn scrubber_ui(state: &mut OculanteState, ui: &mut Ui) {
    let len = state.scrubber.len().saturating_sub(1);
    if ui
        .slider_timeline(&mut state.scrubber.index, 0..=len)
        .changed()
    {
        let p = state.scrubber.set(state.scrubber.index);
        state.current_path = Some(p.clone());
        state.player.load(&p);
    }
}

/// An area that can be dragged by a user to move the window
pub fn drag_area(ui: &mut Ui, state: &mut OculanteState) {
    // There is no mouse position to move the window with
    #[cfg(any(target_os = "netbsd", target_os = "freebsd"))]
    let _ = &state;
    let r = ui.interact(
        ui.available_rect_before_wrap(),
        Id::new("drag"),
        Sense::click_and_drag(),
    );
    // 雙擊工具列空白處：最大化／還原，跟一般 Windows 視窗一樣
    if r.double_clicked() {
        let maximized = ui.ctx().input(|i| i.viewport().maximized).unwrap_or(false);
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
    #[cfg(not(any(target_os = "netbsd", target_os = "freebsd")))]
    if state.persistent_settings.borderless {

        if r.dragged() {
            ui.ctx().request_repaint();
            let position = Mouse::get_mouse_position();
            match position {
                Mouse::Position { mut x, mut y } => {
                    let dpi = ui.ctx().pixels_per_point() as f64;
                    x = (x as f64 * dpi) as i32;
                    y = (y as f64 * dpi) as i32;

                    let offset = match ui
                        .ctx()
                        .memory(|r| r.data.get_temp::<(i32, i32)>("offset".into()))
                    {
                        Some(o) => o,
                        None => {
                            // Get window position from viewport info
                            let window_pos = ui
                                .ctx()
                                .input(|i| {
                                    i.viewport()
                                        .outer_rect
                                        .map(|r| (r.left() as i32, r.top() as i32))
                                })
                                .unwrap_or((0, 0));
                            let offset = (window_pos.0 - x, window_pos.1 - y);
                            ui.ctx()
                                .memory_mut(|w| w.data.insert_temp(Id::new("offset"), offset));
                            offset
                        }
                    };
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                            (x + offset.0) as f32,
                            (y + offset.1) as f32,
                        )));
                }
                Mouse::Error => error!("Error getting mouse position"),
            }
        }
        if r.drag_stopped() {
            ui.ctx()
                .memory_mut(|w| w.data.remove::<(i32, i32)>("offset".into()))
        }
    }
}

/// Save an image to a path using encoding options and generate a thumbnail
/// The EXIF data of the source file, the image was loaded from, goes into the saved file.
/// 存檔。先寫到旁邊的暫存檔，EXIF 和修改時間弄好才換掉原檔，中途失敗原檔不動。
/// EXIF 沒寫成時圖還是存了，回傳一句提醒，不算存檔失敗。
fn save_with_encoding(
    image: &DynamicImage,
    path: &Path,
    source: Option<&Path>,
    encoders: &Vec<FileEncoder>,
) -> anyhow::Result<Option<String>> {
    if image.width() == 0 || image.height() == 0 {
        anyhow::bail!("沒有可以存的圖");
    }
    // 要蓋掉已經有的檔案（存檔、另存新檔選到已有的檔）：先留原圖，留不了就不存
    crate::originals::keep_before_overwrite(path)?;
    let encoding_options = FileEncoder::matching_variant(path, encoders);
    // read before saving, the source may be the file that is overwritten
    let exif = source.and_then(raw_exif);
    // 修改時間沿用原檔的，相簿和排序才不會因為編輯而亂掉
    let modified = source
        .and_then(simple_edit::modified_time)
        .or_else(|| simple_edit::modified_time(path));
    let mut warning = None;
    simple_edit::replace_file(path, |temp| {
        encoding_options.save(image, temp)?;
        warning = add_exif(temp, exif)?;
        simple_edit::restore_modified_time(temp, modified);
        Ok(())
    })?;
    debug!("Saved to {}", path.display());
    if let Err(e) = thumbnails::generate(path) {
        debug!("No thumbnail for {}: {e}", path.display());
    }
    Ok(warning)
}

/// 把 EXIF 寫進剛存好的暫存檔。EXIF 準備不起來（格式不支援、資料壞掉）就不帶，
/// 回傳一句提醒；檔案已經準備好卻寫不進去（磁碟滿）是錯誤，整個存檔中止，原檔不動。
pub(crate) fn add_exif(temp: &Path, exif: Option<img_parts::Bytes>) -> anyhow::Result<Option<String>> {
    add_exif_with(temp, exif, |path, data| std::fs::write(path, data))
}

/// `add_exif`，寫檔的方法可以換（測試用一定失敗的寫法）
pub(crate) fn add_exif_with(
    temp: &Path,
    exif: Option<img_parts::Bytes>,
    write: impl FnOnce(&Path, Vec<u8>) -> std::io::Result<()>,
) -> anyhow::Result<Option<String>> {
    if exif.is_none() {
        debug!("No raw exif");
        return Ok(None);
    }
    match with_exif(temp, exif) {
        Ok(Some(output)) => {
            write(temp, output)?;
            Ok(None)
        }
        Ok(None) => Ok(None),
        Err(e) => {
            error!("EXIF 沒寫進 {}：{e}", temp.display());
            Ok(Some(format!("拍攝日期等 EXIF 沒寫進去：{e}")))
        }
    }
}

pub fn open_popup(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| d.insert_temp(id, true));
}

pub fn close_popup(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| d.insert_temp(id, false));
}

pub fn is_popup_open(ctx: &egui::Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false))
}

/// Ids of the windows and questions that open over the image, besides the preferences. Opened,
/// shown and closed by these names only, so `window_open` knows of each of them.
pub mod window_id {
    /// The file manager to open an image
    pub const OPEN: &str = "OPEN";
    /// The file manager to save the edited image
    pub const SAVE: &str = "SAVE";
    /// The file manager to save a palette as an ASE file
    pub const SAVE_PALETTE: &str = "SAVEASE";
    /// The file manager to pick a LUT
    pub const LUT: &str = "LUT";
    /// The question before a file is deleted
    pub const DELETE: &str = "delete";
    /// The question before a file is overwritten
    pub const OVERWRITE: &str = "overwrite";
    /// 復原成原圖前的提問
    pub const RESTORE: &str = "restore_original";
}

/// All of `window_id`
const WINDOWS: [&str; 7] = [
    window_id::OPEN,
    window_id::SAVE,
    window_id::SAVE_PALETTE,
    window_id::LUT,
    window_id::DELETE,
    window_id::OVERWRITE,
    window_id::RESTORE,
];

/// Whether a window or a question is open over the image: keys meant for the image are left to
/// it then
pub fn window_open(ctx: &egui::Context, state: &OculanteState) -> bool {
    state.settings_enabled || WINDOWS.iter().any(|id| is_popup_open(ctx, Id::new(*id)))
}

pub struct Modal {
    id: String,
    ctx: egui::Context,
}

const MODAL_WIDTH: f32 = 320.0;
const MODAL_MIN_HEIGHT: f32 = 200.0;

impl Modal {
    pub fn new(id: &str, ctx: &egui::Context) -> Self {
        Self {
            id: id.to_string(),
            ctx: ctx.clone(),
        }
    }

    pub fn show<R>(
        &self,
        warning_text: impl Into<WidgetText>,
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) {
        if !is_popup_open(&self.ctx, self.id.clone().into()) {
            return;
        }
        egui::Modal::new(self.id.clone().into()).show(&self.ctx, |ui| {
            // Enter accepts and Escape cancels. The keys are consumed so they
            // don't reach the shortcuts. A focused button keeps Enter for itself.
            let button_focused = ui.memory(|m| m.focused().is_some());
            let (accept, cancel) = ui.input_mut(|i| {
                (
                    !button_focused && i.consume_key(Modifiers::NONE, Key::Enter),
                    i.consume_key(Modifiers::NONE, Key::Escape),
                )
            });
            if accept {
                ui.scope(add_contents);
                self.close();
                return;
            }
            if cancel {
                self.close();
                return;
            }
            ui.set_width(MODAL_WIDTH);
            ui.set_min_height(MODAL_MIN_HEIGHT);
            ui.vertical_centered_justified(|ui| {
                ui.add_space(10.);
                ui.label(RichText::new(WARNING_CIRCLE).size(100.).color(YELLOW));
                ui.add_space(20.);
                ui.vertical_centered(|ui| {
                    ui.add(Label::new(warning_text).wrap().halign(Align::Center));
                });
                ui.add_space(20.);
                ui.scope(|ui| {
                    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = RED;
                    ui.style_mut().visuals.widgets.inactive.fg_stroke = Stroke::new(1., WHITE);
                    ui.style_mut().visuals.widgets.hovered.weak_bg_fill =
                        opacity(RED, Opacity::Strong);
                    if ui.styled_button("確定").clicked() {
                        ui.scope(add_contents);
                        self.close();
                    }
                });
                if ui.styled_button("取消").clicked() {
                    self.close();
                }
            });
        });
    }
    pub fn open(&self) {
        open_popup(&self.ctx, self.id.clone().into());
    }

    pub fn close(&self) {
        close_popup(&self.ctx, self.id.clone().into());
    }
}

pub fn show_delete_confirmation_modal(ctx: &egui::Context, state: &mut OculanteState) {
    let Some(name) = state
        .current_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
    else {
        return;
    };

    Modal::new(window_id::DELETE, ctx).show(delete_question(&name, DELETE_TO_TRASH), |_| {
        delete_file(state);
    });
}

pub fn request_delete_current_file(ctx: &egui::Context, state: &mut OculanteState) {
    if state.current_path.is_some() {
        Modal::new(window_id::DELETE, ctx).open();
    } else {
        delete_file(state);
    }
}
