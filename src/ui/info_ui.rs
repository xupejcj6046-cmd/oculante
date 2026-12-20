use super::*;
use crate::appstate::OculanteState;
use egui::*;

/// A lightweight inspector. The preview already has these numbers, so no
/// full image clone, per-pixel sampling or histogram job is needed.
pub fn info_ui(ui: &mut Ui, state: &mut OculanteState) {
    // 空間不足時先收起資訊，保留編輯面板與畫布。
    let max_width = (ui.available_width() - 80.).min(400.);
    if max_width < 170. {
        return;
    }
    egui::Panel::left("info")
        .default_size(236.)
        .min_size(170.)
        .max_size(max_width)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            ui.horizontal(|ui| {
                ui.heading("圖片資訊");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("關閉").clicked() {
                        state.persistent_settings.info_enabled = false;
                    }
                });
            });
            ui.separator();
            let (w, h) = state.image_geometry.dimensions;
            if let Some(path) = &state.shown_path {
                if let Some(name) = path.file_name() {
                    ui.add(Label::new(RichText::new(name.to_string_lossy().as_ref()).strong()).wrap())
                        .on_hover_text(path.display().to_string());
                }
                if let Some(ext) = path.extension() {
                    ui.label(ext.to_string_lossy().to_uppercase());
                }
            }
            ui.label(format!("{w} × {h} 像素"));
            if let Some(img) = &state.current_image
                && (img.width(), img.height()) != (w, h)
            {
                ui.label(format!("原圖 {} × {} 像素", img.width(), img.height()));
            }
            if let Some((index, total)) = state.folder_position() {
                ui.label(format!("第 {index} 張，共 {total} 張"));
            }
            if let Some(seq) = state.sequence() {
                ui.separator();
                ui.strong(format!("第 {} 頁，共 {} 頁", seq.current + 1, seq.count));
                sequence_ui(ui, state);
            }
        });
}

fn sequence_ui(ui: &mut Ui, state: &mut OculanteState) {
    use crate::sequence::Thumbnail;
    const ROW: f32 = 76.;
    let Some(sequence) = state.sequence.as_mut() else {
        return;
    };
    let mut show = None;
    // the accent color
    let highlight = accent_color(ui.ctx());
    // inside the scrolling panel the list would shrink to egui's smallest height
    let row = ROW + ui.spacing().item_spacing.y;
    let height = (row * sequence.count as f32 - ui.spacing().item_spacing.y).min(row * 4.5);
    egui::ScrollArea::vertical()
        .id_salt("sequence")
        // dragged with the mouse too, like the panel around it (#824)
        .scroll_source(egui::containers::scroll_area::ScrollSource::ALL)
        // as wide as the panel, the scroll bar at its edge
        .auto_shrink([false, true])
        .min_scrolled_height(height)
        .max_height(height)
        .show_rows(ui, ROW, sequence.count, |ui, rows| {
            for item in rows {
                ui.horizontal(|ui| {
                    let (cell, response) =
                        ui.allocate_exact_size(vec2(ROW * 4. / 3., ROW - 8.), Sense::click());
                    // room for the frame of the image that is shown, the list cuts off
                    // anything drawn outside of it
                    let mut rect = cell.shrink(3.);
                    let mut size = None;
                    match sequence.thumbnail(ui.ctx(), item) {
                        Some(Thumbnail::Done(texture, image_size)) => {
                            size = Some(*image_size);
                            let fit = texture.size_vec2()
                                * (rect.size() / texture.size_vec2()).min_elem();
                            rect = Rect::from_center_size(rect.center(), fit);
                            ui.painter().image(
                                texture.id(),
                                rect,
                                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                                UNTINTED,
                            );
                        }
                        _ => {
                            ui.painter().rect_filled(rect, 4., FIELD.of(ui));
                        }
                    }
                    if item == sequence.current {
                        ui.painter().rect_stroke(
                            rect,
                            4.,
                            Stroke::new(2., highlight),
                            StrokeKind::Outside,
                        );
                    }
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        show = Some(item);
                    }
                    ui.vertical(|ui| {
                        ui.label(format!("第 {} 張", item + 1));
                        if let Some([width, height]) = size {
                            ui.label(format!("{width}x{height}"));
                        }
                    });
                });
            }
        });
    if let Some(item) = show {
        state.load_item(item);
    }
}
