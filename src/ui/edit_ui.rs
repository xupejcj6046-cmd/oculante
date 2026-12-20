use super::*;
use crate::appstate::OculanteState;
use crate::image_editing::{start_from, with_pixels};
use image::GenericImageView;

pub fn edit_ui(ui: &mut egui::Ui, state: &mut OculanteState, popup_was_open: bool) {
    let ctx_owned = ui.ctx().clone();
    let ctx = &ctx_owned;
    // A flag to indicate that the image needs to be rebuilt
    let mut image_changed = false;
    let mut pixels_changed = false;

    if state.current_image.is_some() {
        // Ensure that the edit results are filled, by the processing below
        if state.edit_state.result_pixel_op.width() == 0 {
            debug!("Edit state pixel comp buffer is default");
            pixels_changed = true;
        }
        if state.edit_state.keeps_image_op_result() && state.edit_state.result_image_op.width() == 0
        {
            debug!("Edit state image comp buffer is default");
            image_changed = true;
        }
    }

    let original = state
        .current_image
        .as_ref()
        .map(|img| img.dimensions())
        .unwrap_or_default();
    state.edit_state.annotate.prepare(original);

    let max_width = (ui.available_width() - 80.).clamp(0., 500.);
    egui::Panel::right("editing")
        .default_size(PANEL_WIDTH)
        .min_size(212.)
        .max_size(max_width)
        .show_separator_line(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6., 6.);
            // 工具列的轉向改了編輯
            if std::mem::take(&mut state.edit_state.simple.changed) {
                image_changed = true;
            }
            if state.edit_state.skip_processing {
                ui.label("這張圖片的舊編輯已暫停。");
                if ui.button("繼續編輯").clicked() {
                    state.edit_state.skip_processing = false;
                    image_changed = true;
                } else {
                    return;
                }
            }
            crate::ui::simple_edit::simple_edit_ui(
                ui, state, &mut image_changed, &mut pixels_changed,
            );

            // Annotations: the mouse and the keys while one of their tools is picked
            if state.edit_state.annotate.tool.is_some() {
                state.edit_state.painting = false;
            }
            let mapping = crate::annotate::Mapping::new(&state.edit_state.image_op_stack, original);
            // Escape to close the file manager does not deselect what is selected
            let window_open = popup_was_open || state.window_was_open || crate::ui::window_open(ctx, state)
                || egui::Popup::is_any_open(ctx);
            match crate::annotate::annotations_mut(&mut state.edit_state.image_op_stack) {
                // the keys the annotations use are taken, the others go to the shortcuts
                Some(annotations) => crate::ui::annotate::canvas_ui(
                    ctx,
                    annotations,
                    &mut state.edit_state.annotate,
                    &mapping,
                    &state.image_geometry,
                    state.pointer_over_ui,
                    window_open,
                ),
                None => state.edit_state.annotate.stop(),
            }
            let annotations = crate::ui::annotate::visible(&state.edit_state.image_op_stack);


            // If expensive operations happened (modifying image geometry), process them here
            let keep_image_op_result = state.edit_state.keeps_image_op_result();
            // RGB or RGBA, the kept result is made again when an edit needs alpha now, or no longer
            let layout = state.current_image.as_ref().map(|img| state.edit_state.layout(img));
            if keep_image_op_result && layout != state.edit_state.result_image_op_layout {
                image_changed = true;
            }
            if image_changed {
                if let Some(img) = &state.current_image
                    && let Some(layout) = layout
                {
                    let stamp = Instant::now();
                    if keep_image_op_result {
                        // start with a fresh copy of the unmodified image, in the buffer of the last one
                        start_from(&mut state.edit_state.result_image_op, img, layout);
                        state.edit_state.result_image_op_layout = Some(layout);
                        for operation in &state.edit_state.image_op_stack {
                            if !operation.active {
                                continue;
                            }
                            if let Err(e) = operation.operation.process_image(&mut state.edit_state.result_image_op) {
                                error!("{e}");
                                state.send_message_warn(&format!("{e}"));
                            }
                        }
                    } else {
                        // nothing worth keeping, the conversion is done with the pixel operations
                        state.edit_state.result_image_op = DynamicImage::default();
                        state.edit_state.result_image_op_layout = None;
                    }
                    debug!(
                        "Image changed. Finished evaluating in {}s",
                        stamp.elapsed().as_secs_f32()
                    );
                }
                pixels_changed = true;
            }

            if pixels_changed {
                // init result as a clean copy of image operation result
                let stamp = Instant::now();

                // start from the result of the image operations, in the buffer of the last result
                if keep_image_op_result {
                    state.edit_state.result_pixel_op.clone_from(&state.edit_state.result_image_op);
                } else if let Some(img) = &state.current_image
                    && let Some(layout) = layout
                {
                    start_from(&mut state.edit_state.result_pixel_op, img, layout);
                    // only the conversion of the color type, if there is one
                    for operation in state.edit_state.image_op_stack.iter().filter(|op| op.active) {
                        if let Err(e) = operation.operation.process_image(&mut state.edit_state.result_pixel_op) {
                            error!("{e}");
                        }
                    }
                }

                // only process pixel stack if it is empty so we don't run through pixels without need
                if !state.edit_state.pixel_op_stack.is_empty() {
                    let ops = &state.edit_state.pixel_op_stack.iter().filter(|op|op.active).map(|op| op.operation.clone()).collect();
                    if let Err(e) = process_pixels(&mut state.edit_state.result_pixel_op, ops) {
                        state.send_message_warn(&format!("{e}"));
                    }
                }

                    debug!(
                    "Finished Pixel op stack in {} s",
                    stamp.elapsed().as_secs_f32()
                );

                // draw paint lines, all of them, the one that is being drawn last
                if let Some((current, finished)) = state.edit_state.paint_strokes.split_last() {
                    with_pixels!(&mut state.edit_state.result_pixel_op, |buffer| {
                        for stroke in finished.iter().filter(|s| !s.is_empty()) {
                            stroke.render(buffer, &state.edit_state.brushes);
                        }
                        state.edit_state.stroke_drawing = Default::default();
                        if !current.is_empty() {
                            state.edit_state.stroke_drawing.draw(current, buffer, &state.edit_state.brushes);
                        }
                    });
                }

                // the annotations on top of everything, in every layout
                state.edit_state.annotate.layer.reset();
                state.edit_state.annotate.layer.update_image(&mut state.edit_state.result_pixel_op, &annotations, &mapping);

                state.send_frame(crate::utils::Frame::UpdateTexture);
                debug!(
                    "Done updating tex after pixel; ops in {} s",
                    stamp.elapsed().as_secs_f32()
                );
            }

            // only what changed of the annotations
            if !pixels_changed
                && let Some(area) = state.edit_state.annotate.layer.update_image(&mut state.edit_state.result_pixel_op, &annotations, &mapping)
            {
                state.send_frame(crate::utils::Frame::UpdateTextureArea(area));
            }

            state.image_geometry.dimensions = state.edit_state.result_pixel_op.dimensions();


        });
}

#[test]
fn legacy_strokes_keep_full_independent_brushes_after_round_trip() {
    let mut edit = crate::image_editing::EditState::default();
    assert_eq!(edit.brushes.len(), 6);
    let mut stroke = crate::paint::PaintStroke::new();
    stroke.points.push((0.25, 0.5));
    edit.paint_strokes.push(stroke);
    let bytes = serde_json::to_vec(&edit).unwrap();
    let saved: crate::image_editing::EditState = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved.brushes, edit.brushes);
    assert_eq!(saved.paint_strokes.last().unwrap().points, [(0.25, 0.5)]);
    edit.brushes[0].as_mut()[0] ^= 255;
    assert_ne!(edit.brushes[0], saved.brushes[0]);
    assert_eq!(crate::image_editing::EditState::default().brushes, saved.brushes);
}
