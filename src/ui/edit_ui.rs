use super::Modal;
use super::*;
use crate::appstate::OculanteState;
use crate::image_editing::{start_from, with_pixels};
use crate::utils::*;
#[cfg(not(any(target_os = "netbsd", target_os = "freebsd")))]
use egui::*;
use image::{GenericImageView, RgbaImage};

/// Load an RgbaImage into egui as a texture, returning the TextureId.
/// Uses a stable URI so the texture is cached and not re-uploaded every frame.
fn load_brush_texture(ctx: &egui::Context, img: &RgbaImage, id: &str) -> TextureId {
    let uri = format!("bytes://brush/{id}");
    // Check if already loaded
    if ctx
        .try_load_texture(&uri, Default::default(), Default::default())
        .is_ok()
    {
        // Already loaded — return its ID by loading again (cheap, returns cached)
    }
    let color_image = egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    );
    ctx.load_texture(&uri, color_image, Default::default()).id()
}

/// Everything related to image editing
#[allow(unused_variables)]
pub fn edit_ui(ui: &mut egui::Ui, state: &mut OculanteState) {
    let ctx_owned = ui.ctx().clone();
    let ctx = &ctx_owned;
    // A flag to indicate that the image needs to be rebuilt
    let mut image_changed = false;
    let mut pixels_changed = false;
    // Only the stroke that is being drawn changed
    let mut stroke_changed = false;
    // A stroke was finished, the next one is drawn on top of it
    let mut stroke_finished = false;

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

    // TODO: Move these to image_editing
    let mut ops = vec![
        // General Image Adjustments
        ImgOpItem::new(ImageOperation::Brightness(0)),
        ImgOpItem::new(ImageOperation::Contrast(0)),
        ImgOpItem::new(ImageOperation::Exposure(0)),
        ImgOpItem::new(ImageOperation::Levels(Default::default())),
        ImgOpItem::new(ImageOperation::Curves(std::array::from_fn(|_| {
            crate::tone::straight_curve()
        }))),
        ImgOpItem::new(ImageOperation::Desaturate(0)),
        ImgOpItem::new(ImageOperation::Invert),
        // Colour and Hue
        ImgOpItem::new(ImageOperation::ChannelSwap((Channel::Red, Channel::Red))),
        ImgOpItem::new(ImageOperation::Equalize((0, 255))),
        ImgOpItem::new(ImageOperation::HSV((0, 100, 100))),
        ImgOpItem::new(ImageOperation::Add([0, 0, 0])),
        ImgOpItem::new(ImageOperation::Mult([255, 255, 255])),
        ImgOpItem::new(ImageOperation::Fill([255, 255, 255, 255])),
        ImgOpItem::new(ImageOperation::Slice(128, 20, false)),
        // Colour Mapping and Conversion
        ImgOpItem::new(ImageOperation::LUT("Lomography Redscale 100".into())),
        ImgOpItem::new(ImageOperation::GradientMap(vec![
            GradientStop::new(0, [155, 33, 180]),
            GradientStop::new(128, [255, 83, 0]),
            GradientStop::new(255, [224, 255, 0]),
        ])),
        ImgOpItem::new(ImageOperation::Posterize(8)),
        ImgOpItem::new(ImageOperation::Filter3x3([
            0, -100, 0, -100, 500, -100, 0, -100, 0,
        ])),
        ImgOpItem::new(ImageOperation::ColorConverter(
            crate::image_editing::ColorTypeExt::Rgba8,
        )),
        // Mathematical
        ImgOpItem::new(ImageOperation::MMult),
        ImgOpItem::new(ImageOperation::MDiv),
        ImgOpItem::new(ImageOperation::Expression("r = 1.0".into())),
        ImgOpItem::new(ImageOperation::ScaleImageMinMax),
        // Effects
        ImgOpItem::new(ImageOperation::Blur(0)),
        ImgOpItem::new(ImageOperation::Noise {
            amt: 50,
            mono: false,
            seed: 0,
        }),
        ImgOpItem::new(ImageOperation::ChromaticAberration(15)),
        // Geometry and Transformations
        ImgOpItem::new(ImageOperation::Flip(false)),
        ImgOpItem::new(ImageOperation::Rotate(90)),
        ImgOpItem::new(ImageOperation::Resize {
            dimensions: state.image_geometry.dimensions,
            aspect: true,
            filter: ScaleFilter::Hamming,
        }),
        ImgOpItem::new(ImageOperation::Crop([0, 0, 0, 0])),
        ImgOpItem::new(ImageOperation::CropPerspective {
            points: [
                (0, 0),
                (state.image_geometry.dimensions.0, 0),
                (0, state.image_geometry.dimensions.1),
                (
                    state.image_geometry.dimensions.0,
                    state.image_geometry.dimensions.1,
                ),
            ],
            original_size: state.image_geometry.dimensions,
        }),
    ];
    let original = state
        .current_image
        .as_ref()
        .map(|img| img.dimensions())
        .unwrap_or_default();
    state.edit_state.annotate.prepare(original);

    egui::Panel::right("editing")
        .default_size(PANEL_WIDTH)
        .min_size(100.)
        .max_size(500.)
        .show_separator_line(true)
        .show(ui, |ui| {
            // 工具列的轉向改了編輯
            if std::mem::take(&mut state.edit_state.simple.changed) {
                image_changed = true;
            }
            let advanced = state.persistent_settings.advanced_edit;
            if !advanced {
                crate::ui::simple_edit::simple_edit_ui(ui, state, &mut image_changed, &mut pixels_changed);
            }
            if advanced {
            ui.horizontal(|ui| {
                ui.heading("進階編輯");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("◂ 簡單編輯").on_hover_text("回到常用功能，目前的編輯會保留").clicked() {
                        state.persistent_settings.advanced_edit = false;
                        state.edit_state.painting = false;
                    }
                });
            });

            let open = ui.ctx().data(|r|r.get_temp::<bool>("filter_open".into()));

            let mut filter_search_term = ui
                .ctx()
                .data(|r| r.get_temp::<String>(Id::new("filter_search_term")))
                .unwrap_or_default();

            ui.scope(|ui| {
                ui.style_mut().visuals.collapsing_header_frame = true;
                ui.style_mut().visuals.indent_has_left_vline = false;
                CollapsingHeader::new("加入濾鏡")
                    .icon(caret_icon)
                    .open(open)
                    .show_unindented(ui, |ui| {
                        dark_panel(ui, |ui| {

                            ui.add(
                                TextEdit::singleline(&mut filter_search_term)
                                    .hint_text(format!("{SEARCH} 搜尋濾鏡"))
                                    .min_size(vec2(0., BUTTON_HEIGHT_SMALL))
                                    .desired_width(ui.available_width())
                                    .vertical_align(Align::Center),
                            );
                            ui.add_space(4.);

                            egui::ScrollArea::vertical()
                                .max_height(300.)
                                .scroll_source(egui::containers::scroll_area::ScrollSource::ALL)
                                .show(ui, |ui| {

                                ui.vertical_centered_justified(|ui|{
                                    for op in &mut ops {
                                        let name = format!("{op}");
                                        if !name
                                            .to_lowercase()
                                            .contains(&filter_search_term.to_lowercase())
                                        {
                                            continue;
                                        }
                                        if ui.button(name).clicked() {
                                            if op.operation.is_per_pixel() {
                                                state.edit_state.pixel_op_stack.push(op.clone());
                                            } else {
                                                state.edit_state.image_op_stack.push(op.clone());
                                            }
                                            image_changed = true;
                                            ui.ctx().data_mut(|w|w.insert_temp("filter_open".into(), false));
                                        }
                                    }
                                });
                            });
                        });
                    });
            });

            ui.ctx().data_mut(|w| w.insert_temp(Id::new("filter_search_term"), filter_search_term));

            if open.is_some() {
                ui.ctx().data_mut(|w|w.remove_temp::<bool>("filter_open".into()));
            }


            egui::ScrollArea::vertical()
                .scroll_source(egui::containers::scroll_area::ScrollSource::ALL)
                .show(ui, |ui| {

                ui.vertical_centered_justified(|ui| {
                    modifier_stack_ui(&mut state.edit_state.image_op_stack, &mut image_changed, ui, &state.image_geometry, &mut state.edit_state.block_panning, &mut state.volatile_settings);

                    // draw a line between different operator types
                    if !state.edit_state.image_op_stack.is_empty() && !state.edit_state.pixel_op_stack.is_empty() {
                        ui.separator();
                    }
                    modifier_stack_ui(
                        &mut state.edit_state.pixel_op_stack,
                        &mut pixels_changed,
                        ui, &state.image_geometry, &mut state.edit_state.block_panning, &mut state.volatile_settings
                    );
                });

            // the annotations have their own part, also when saved edits brought some
            if state.persistent_settings.experimental_features
                || state
                    .edit_state
                    .image_op_stack
                    .iter()
                    .any(|op| matches!(op.operation, ImageOperation::Annotate(_)))
            {
                ui.add_space(4.);
                if crate::ui::annotate::panel_ui(ui, &mut state.edit_state.image_op_stack, &mut state.edit_state.annotate, &mut state.persistent_settings.stamps) {
                    image_changed = true;
                }
                ui.add_space(4.);
            }


            ui.vertical_centered_justified(|ui| {
                if state.edit_state.painting {

                    if ctx.input(|i|i.pointer.secondary_down())
                        && let Some(stroke) = state.edit_state.paint_strokes.last_mut()
                            && let Some(p) = get_pixel_checked(&state.edit_state.result_pixel_op, state.cursor_relative.x as u32, state.cursor_relative.y as u32) {
                                stroke.color = [
                                    p[0] as f32 / 255.,
                                    p[1] as f32 / 255.,
                                    p[2] as f32 / 255.,
                                    p[3] as f32 / 255.,
                                ];
                                // state.sampled_color = [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32];
                            }

                    let (fill, text) = selection_colors(ui);
                    let stop = RichText::new("停止繪圖").color(text);
                    if ui.add(egui::Button::new(stop).fill(fill)).clicked() {
                        state.edit_state.painting = false;
                    }
                } else if ui.button("繪圖模式").clicked() {
                    state.edit_state.painting = true;
                    // the mouse is for one of them
                    state.edit_state.annotate.tool = None;
                }
            });

            if state.edit_state.painting {
                egui::Grid::new("paint").show(ui, |ui| {
                    ui.label("保留每一筆");
                    ui.styled_checkbox(&mut state.edit_state.non_destructive_painting, "")
                        .on_hover_text("Keeps all strokes in the list, to change or delete them later.");
                    ui.end_row();

                    if let Some(stroke) = state.edit_state.paint_strokes.last_mut()
                        && stroke.is_empty() {
                            ui.label("顏色");
                            ui.label("淡出");
                            ui.label("翻轉");
                            ui.label("粗細");
                            ui.label("筆刷");
                            ui.end_row();

                            stroke_ui(stroke, &state.edit_state.brushes, ui);
                        }
                });

                if state
                    .edit_state
                    .paint_strokes
                    .iter()
                    .filter(|s| !s.is_empty())
                    .count()
                    != 0
                {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("筆畫");
                        if ui.button("↩").clicked() {
                            let _ = state.edit_state.paint_strokes.pop();
                            let _ = state.edit_state.paint_strokes.pop();
                            pixels_changed = true;
                        }
                        if ui.button("全部清除").clicked() {
                            state.edit_state.paint_strokes.clear();
                            pixels_changed = true;
                        }
                    });

                    let mut delete_stroke: Option<usize> = None;

                    egui::ScrollArea::vertical()
                        .min_scrolled_height(64.)
                        .scroll_source(egui::containers::scroll_area::ScrollSource::ALL)
                        .show(ui, |ui| {
                            let mut stroke_lost_highlight = false;
                            if ui
                                .vertical(|ui| {
                                    egui::Grid::new("stroke").show(ui, |ui| {
                                        ui.label("顏色");
                                        ui.label("淡出");
                                        ui.label("翻轉");
                                        ui.label("粗細");
                                        ui.label("筆刷");
                                        ui.label("刪");
                                        ui.end_row();

                                        for (i, stroke) in
                                            state.edit_state.paint_strokes.iter_mut().enumerate()
                                        {
                                            if stroke.is_empty() || stroke.committed {
                                                continue;
                                            }

                                            let r = stroke_ui(
                                                stroke,
                                                &state.edit_state.brushes,
                                                ui,
                                            );
                                            if r.changed() {
                                                pixels_changed = true;
                                            }

                                            if r.hovered() {
                                                pixels_changed = true;
                                                stroke.highlight = true;
                                            } else {
                                                stroke.highlight = false;
                                                stroke_lost_highlight = true;
                                            }

                                            // safety catch to update brush highlights
                                            if r.clicked_elsewhere() {
                                                pixels_changed = true;
                                            }

                                            if ui.button("⊗").clicked() {
                                                delete_stroke = Some(i);
                                            }
                                            ui.end_row();
                                        }
                                    });
                                })
                                .response
                                .hovered()
                            {
                                // only update if this outer response is triggered, so we don't trigger it all the time
                                if stroke_lost_highlight {
                                    pixels_changed = true;
                                }
                            }
                        });
                    if let Some(stroke_to_delete) = delete_stroke {
                        state.edit_state.paint_strokes.remove(stroke_to_delete);
                        pixels_changed = true;
                    }
                }


                // If we have no lines, create an empty one
                if state.edit_state.paint_strokes.is_empty() {
                    state.edit_state.paint_strokes.push(PaintStroke::new());
                }

                if let Some(current_stroke) = state.edit_state.paint_strokes.last_mut() {
                    // if state.mouse_delta.x > 0.0 {
                    if ctx.input(|i|i.pointer.primary_down()) && !state.pointer_over_ui {
                        debug!("PAINT");
                        // get pos in image
                        // let p = state.cursor_relative;
                        let uv = (
                            state.cursor_relative.x / state.image_geometry.dimensions.0 as f32,
                            (state.cursor_relative.y / state.image_geometry.dimensions.1 as f32),
                        );
                        // holding still adds nothing
                        if current_stroke.points.last() != Some(&uv) {
                            current_stroke.points.push(uv);
                            stroke_changed = true;
                        }
                    } else if !current_stroke.is_empty() {
                        // clone last stroke to inherit settings
                        if let Some(last_stroke) = state.edit_state.paint_strokes.clone().last() {
                            state
                                .edit_state
                                .paint_strokes
                                .push(last_stroke.without_points());
                        }
                        stroke_finished = true;
                    }
                }
            }

            if ui.styled_checkbox(&mut state.edit_state.skip_processing, "暫時關掉所有編輯").changed() {
                if state.edit_state.skip_processing {
                    state.edit_state.result_pixel_op = Default::default();
                        state.send_frame(crate::utils::Frame::UpdateTexture);
                }
                pixels_changed = true;
            }

            ui.vertical_centered_justified(|ui| {
                if ui
                    .button("套用所有編輯")
                    .on_hover_text("把所有編輯套進圖裡並清空編輯清單（還沒存檔）")
                    .clicked()
                    && let Some(img) = &mut state.current_image {
                        *img = state.edit_state.result_pixel_op.clone().into();
                        // the info panel counts the new pixels
                        state.image_version += 1;
                        state.edit_state = Default::default();
                        // state.dimensions = img.dimensions();
                        pixels_changed = true;
                        image_changed = true;
                    }

                if ui.button("移除所有編輯").clicked() {
                    state.edit_state = Default::default();
                    pixels_changed = true
                }
            });


            ui.vertical_centered_justified(|ui| {
                if state.current_path.is_some()
                    && ui
                        .button("重新載入原檔")
                        .on_hover_text("重新讀取檔案，所有編輯都會不見。")
                        .clicked()
                    {
                        state.reload();
                    }


                #[cfg(feature = "turbo")]
                jpg_lossless_ui(state, ui);


                if state.current_path.is_none() && state.current_image.is_some() {
                    #[cfg(not(feature = "file_open"))]
                    {
                        if ui.button("建立輸出檔").on_hover_text("這張圖沒有對應的檔案，按這裡用預設檔名建立一個。").clicked() {
                            let dest = state.volatile_settings.last_open_directory.clone().join("untitled").with_extension(&state.edit_state.export_extension);
                            state.current_path = Some(dest);
                            set_title(ctx, state);
                        }
                    }
                }

                #[cfg(feature = "file_open")]
                if state.current_image.is_some()
                    && ui.button("另存新檔…").clicked() {
                        let formats = state
                            .volatile_settings
                            .encoding_options
                            .iter()
                            .map(|e| e.ext())
                            .collect::<Vec<_>>();
                        let formats = formats.iter().map(|e| e.as_str()).collect::<Vec<_>>();
                        let (start_directory, file_name) = crate::filebrowser::save_as_start(
                            crate::ui::simple_edit::image_file(state).as_deref(),
                            &state.volatile_settings.last_open_directory,
                            &formats,
                        );

                        let image_to_save = state.edit_state.result_pixel_op.clone();
                        let msg_sender = state.message_channel.0.clone();
                        let err_sender = state.message_channel.0.clone();
                        let source = state.current_path.clone();

                        std::thread::spawn(move || {
                            let file_dialog_result = rfd::FileDialog::new()
                                .set_directory(start_directory)
                                .set_file_name(file_name)
                                .save_file();

                                if let Some(file_path) = file_dialog_result {
                                    debug!("Selected File Path = {:?}", file_path);
                                    // read before saving, the file may be the one that is overwritten
                                    let exif = source.as_deref().and_then(crate::utils::raw_exif);
                                    match image_to_save
                                        .save(&file_path) {
                                            Ok(_) => {
                                                _ = msg_sender.send(crate::appstate::Message::Saved(file_path.clone()));
                                                debug!("Saved to {}", file_path.display());
                                                // Re-apply exif
                                                if exif.is_some() {
                                                    if let Err(e) = fix_exif(&file_path, exif) {
                                                        error!("{e}");
                                                    } else {
                                                        info!("Saved EXIF.")
                                                    }
                                                } else {
                                                    debug!("No raw exif");
                                                }
                                            }
                                            Err(e) => {
                                                _ = err_sender.send(crate::appstate::Message::err(&format!("存檔失敗：{e}")));
                                            }
                                        }
                                        crate::utils::request_repaint();
                                        // state.toast_cooldown = 0.0;
                                }

                        });
                        ui.ctx().request_repaint();
                    }


                #[cfg(not(feature = "file_open"))]
                if state.current_image.is_some() {
                    if ui.button("另存新檔…").clicked() {
                        let formats = state
                            .volatile_settings
                            .encoding_options
                            .iter()
                            .map(|e| e.ext())
                            .collect::<Vec<_>>();
                        let formats = formats.iter().map(|e| e.as_str()).collect::<Vec<_>>();
                        filebrowser::prepare_save_as(
                            ui.ctx(),
                            crate::ui::simple_edit::image_file(state).as_deref(),
                            &state.volatile_settings.last_open_directory,
                            &formats,
                        );
                        crate::ui::open_popup(ui.ctx(), Id::new(window_id::SAVE));
                    }

                    let encoding_options = state.volatile_settings.encoding_options.clone();

                    if crate::ui::is_popup_open(ctx, Id::new(window_id::SAVE)) {
                        let msg_sender = state.message_channel.0.clone();
                        let keys = &state.volatile_settings.encoding_options.iter().map(|e|e.ext()).collect::<Vec<_>>();
                        let key_slice = keys.iter().map(|k|k.as_str()).collect::<Vec<_>>();
                        let encoders = state.volatile_settings.encoding_options.clone();
                        filebrowser::browse_modal(
                            true,
                            key_slice.as_slice(),
                            &mut state.volatile_settings,
                            |p| {
                                _ = save_with_encoding(&state.edit_state.result_pixel_op, p, state.current_path.as_deref(), &encoders);
                            },
                            ctx,
                            Id::new(window_id::SAVE),
                        );
                    }
                }

                if let Some(p) = &state.current_path {
                    let text = if p.exists() { "存檔（覆蓋原檔）" } else { "存檔"};

                    let modal = Modal::new(window_id::OVERWRITE, ui.ctx());
                    modal.show(overwrite_question(state.animated), |_|{
                        _ = save_with_encoding(&state.edit_state.result_pixel_op, p, Some(p), &state.volatile_settings.encoding_options).map(|w| state.send_message_info(&w.map_or("已存檔".to_string(), |w| format!("已存檔，但{w}")))).map_err(|e| state.send_message_err(&format!("存檔失敗：{e}")));
                    });

                    // Any other format became a PNG under the old name: a GIF, a TIFF, a camera RAW file (#821)
                    let writable = FileEncoder::for_path(p, &state.volatile_settings.encoding_options).is_some();
                    let format = p.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
                    if ui.add_enabled(writable, Button::new(text))
                        .on_hover_text("存檔：沒有檔案就新建，有的話覆蓋。拍攝日期等 EXIF 和修改時間會保留。")
                        .on_disabled_hover_text(format!("沒辦法寫入 {format} 檔（會變成 PNG），請用「另存新檔」。"))
                        .clicked() {
                        if p.exists() {
                            modal.open();
                        } else {
                            _ = save_with_encoding(&state.edit_state.result_pixel_op, p, Some(p), &state.volatile_settings.encoding_options).map(|w| state.send_message_info(&w.map_or("已存檔".to_string(), |w| format!("已存檔，但{w}")))).map_err(|e| state.send_message_err(&format!("存檔失敗：{e}")));
                        }
                    }

                    if ui.button("儲存編輯步驟").on_hover_text("在圖片旁邊存一個 .oculante 檔記下所有編輯，下次開這張圖會自動套用。原圖不會被改。").clicked()
                        && let Ok(f) = std::fs::File::create(p.with_extension("oculante")) {
                            _ = serde_json::to_writer_pretty(&f, &state.edit_state);
                        }
                    if ui.button("儲存資料夾編輯步驟").on_hover_text("在資料夾裡存一個 .oculante 檔，這個資料夾的圖開啟時都會自動套用這些編輯。原圖不會被改。").clicked()
                        && let Some(parent) = p.parent()
                            && let Ok(f) = std::fs::File::create(parent.join(".oculante")) {
                                _ = serde_json::to_writer_pretty(&f, &state.edit_state);
                            }
                }
            });
        });
            } // 進階

        #[cfg(debug_assertions)]
        {
            ui.colored_label(BLUE, "Debug info");
            ui.label(format!("image op: {:?}", state.edit_state.result_image_op.color()));
            ui.label(format!("pixel op: {:?}", state.edit_state.result_pixel_op.color()));

        }


            // Annotations: the mouse and the keys while one of their tools is picked
            if state.edit_state.annotate.tool.is_some() {
                state.edit_state.painting = false;
            }
            let mapping = crate::annotate::Mapping::new(&state.edit_state.image_op_stack, original);
            // Escape to close the file manager does not deselect what is selected
            let window_open = state.window_was_open || crate::ui::window_open(ctx, state);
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

            // Do the processing
            //
            if state.edit_state.skip_processing {

                return;
            }

            // If expensive operations happened (modifying image geometry), process them here
            let message: Option<String> = None;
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

            // The histogram behind Levels and Curves: of the image the pixel
            // operations start from, made again for a new image or other image operations
            let has_tone = state.edit_state.pixel_op_stack.iter().any(|op| {
                matches!(op.operation, ImageOperation::Levels(_) | ImageOperation::Curves(_))
            });
            let histogram_is_old = state.edit_state.histogram.as_ref().map(|h| h.0) != Some(state.image_version);
            if has_tone && (image_changed || histogram_is_old) {
                let start = if keep_image_op_result {
                    Some(&state.edit_state.result_image_op)
                } else {
                    state.current_image.as_deref()
                };
                if let Some(image) = start.filter(|image| image.width() > 0) {
                    let histogram = std::sync::Arc::new(crate::tone::Histogram::of(image));
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(crate::tone::HISTOGRAM), histogram.clone()));
                    state.edit_state.histogram = Some((state.image_version, histogram));
                }
            }

            // The next stroke starts anew
            if stroke_finished || !state.edit_state.painting {
                state.edit_state.stroke_drawing = Default::default();
            }

            // a stroke goes below the annotations, all is drawn again
            if stroke_changed && !state.edit_state.annotate.layer.is_empty() {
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
            } else if stroke_changed
                && let Some(current) = state.edit_state.paint_strokes.last()
                // only what is new of the stroke that is being drawn
                && let Some(area) = with_pixels!(&mut state.edit_state.result_pixel_op, |buffer| {
                    state.edit_state.stroke_drawing.draw(current, buffer, &state.edit_state.brushes)
                }).flatten()
            {
                state.send_frame(crate::utils::Frame::UpdateTextureArea(area));
            }

            // only what changed of the annotations
            if !pixels_changed
                && let Some(area) = state.edit_state.annotate.layer.update_image(&mut state.edit_state.result_pixel_op, &annotations, &mapping)
            {
                state.send_frame(crate::utils::Frame::UpdateTextureArea(area));
            }

            // without history, finished strokes leave the list
            if state.edit_state.painting
                && state
                    .edit_state
                    .paint_strokes
                    .iter()
                    .filter(|l| !l.points.is_empty())
                    .count()
                    > 1
                && !state.edit_state.non_destructive_painting
            {
                let stroke_count = state.edit_state.paint_strokes.len();

                for (i, stroke) in state.edit_state.paint_strokes.iter_mut().enumerate() {
                    if i < stroke_count - 1 && !stroke.committed && !stroke.is_empty() {
                        stroke.committed = true;
                        debug!("Committed stroke {}", i);
                    }
                }
            }

            state.image_geometry.dimensions = state.edit_state.result_pixel_op.dimensions();


        });
}

fn stroke_ui(stroke: &mut PaintStroke, brushes: &[RgbaImage], ui: &mut Ui) -> Response {
    let mut combined_response = ui.color_edit_button_rgba_unmultiplied(&mut stroke.color);

    let r = ui
        .styled_checkbox(&mut stroke.fade, "")
        .on_hover_text("Fade out the stroke over its path");
    if r.changed() {
        combined_response.mark_changed();
    }
    if r.hovered() {
        // combined_response.chacha
        // combined_response.flags.insert(egui::response::Flags::CLICKED);
        combined_response
            .flags
            .set(egui::response::Flags::CLICKED, true);

        // combined_response
        //     .flags
        //     .set(egui::Response::Flags::HOVERED, true);
    }

    let r = ui
        .styled_checkbox(&mut stroke.flip_random, "")
        .on_hover_text("Flip brush X and Y randomly to make stroke less uniform");
    if r.changed() {
        combined_response.mark_changed();
    }
    if r.hovered() {
        combined_response.mark_changed();
    }

    let r = ui.add(
        egui::DragValue::new(&mut stroke.width)
            .range(0.0..=0.3)
            .speed(0.001),
    );
    if r.changed() {
        combined_response.mark_changed();
    }
    if r.hovered() {
        combined_response.mark_changed();
    }

    ui.horizontal(|ui| {
        let tex_id = load_brush_texture(
            ui.ctx(),
            &brushes[stroke.brush_index],
            &format!("cur_{}", stroke.brush_index),
        );
        ui.add(
            egui::Image::new(egui::load::SizedTexture::new(
                tex_id,
                egui::Vec2::splat(ui.available_height()),
            ))
            .fit_to_exact_size(egui::Vec2::splat(ui.available_height())),
        );

        let r = egui::ComboBox::from_id_salt(format!("s {:?}", stroke.points))
            .selected_text(format!("Brush {}", stroke.brush_index))
            .show_ui(ui, |ui| {
                for (b_i, b) in brushes.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let tex_id = load_brush_texture(ui.ctx(), b, &format!("brush_{b_i}"));
                        ui.add(
                            egui::Image::new(egui::load::SizedTexture::new(
                                tex_id,
                                egui::Vec2::splat(ui.available_height()),
                            ))
                            .fit_to_exact_size(egui::Vec2::splat(ui.available_height())),
                        );

                        if ui
                            .selectable_value(&mut stroke.brush_index, b_i, format!("Brush {b_i}"))
                            .clicked()
                        {
                            combined_response.mark_changed();
                        }
                    });
                }
            })
            .response;

        if r.hovered() {
            combined_response
                .flags
                .insert(egui::response::Flags::HOVERED);
        }
    });

    stroke.highlight = combined_response.hovered();

    if combined_response.changed() {
        stroke.highlight = false;
    }
    combined_response
}

fn modifier_stack_ui(
    stack: &mut Vec<ImgOpItem>,
    image_changed: &mut bool,
    ui: &mut Ui,
    geo: &ImageGeometry,
    mouse_grab: &mut bool,
    settings: &mut VolatileSettings,
) {
    let mut delete: Option<usize> = None;
    let mut swap: Option<(usize, usize)> = None;

    // the annotations have their own part of the panel
    let shown: Vec<usize> = (0..stack.len())
        .filter(|i| !matches!(stack[*i].operation, ImageOperation::Annotate(_)))
        .collect();

    for (n, &i) in shown.iter().enumerate() {
        let operation = &mut stack[i];
        let frame_color = CARD.of(ui);
        egui::Frame::new()
            .fill(frame_color)
            .corner_radius(ui.style().visuals.widgets.active.corner_radius)
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.allocate_space(vec2(ui.available_width(), 0.0));
                ui.horizontal(|ui| {
                    let up = n != 0;
                    let down = n + 1 != shown.len();
                    let caret_size = 10.;

                    ui.add_enabled_ui(up, |ui| {
                        let ur = ui.add(
                            egui::Button::new(RichText::new("").size(caret_size)).frame(false),
                        );
                        if ur.on_hover_text("往上移").clicked() {
                            swap = Some((shown[n - 1], i));
                            *image_changed = true;
                        }
                    });

                    ui.add_enabled_ui(down, |ui| {
                        let dr = ui.add(
                            egui::Button::new(RichText::new("").size(caret_size)).frame(false),
                        );
                        if dr.on_hover_text("往下移").clicked() {
                            swap = Some((i, shown[n + 1]));
                            *image_changed = true;
                        }
                    });

                    let icon = if operation.active { EYE } else { EYEOFF };
                    if egui::Button::new(RichText::new(icon).size(caret_size))
                        .frame(false)
                        .ui(ui)
                        .on_hover_text("暫時關閉／打開")
                        .clicked()
                    {
                        operation.active = !operation.active;
                        *image_changed = true;
                    }

                    if egui::Button::new(RichText::new("").size(caret_size * 1.5))
                        .frame(false)
                        .ui(ui)
                        .on_hover_text("移除")
                        .clicked()
                    {
                        // If the deleted op was a resize, we have to clear the stored aspect ratio
                        if let ImageOperation::Resize { .. } = operation.operation {
                            let id = Id::new("resize_aspect_ratio").with(operation.id);
                            ui.ctx().memory_mut(|m| m.data.remove::<f64>(id));
                        }
                        delete = Some(i);
                        *image_changed = true;
                    }
                    ui.add_space(caret_size / 2.);
                    ui.add_enabled_ui(operation.active, |ui| {
                        ui.label(format!("{operation}"));
                    });
                });

                ui.push_id(i, |ui| {
                    // draw the image operator
                    ui.style_mut().spacing.slider_width = ui.available_width() * 0.8;

                    ui.add_enabled_ui(operation.active, |ui| {
                        if operation
                            .operation
                            .ui(ui, geo, mouse_grab, settings, operation.id)
                            .changed()
                        {
                            *image_changed = true;
                        }
                    });

                    ui.style_mut().spacing.icon_spacing = 0.;
                    ui.style_mut().spacing.button_padding = Vec2::ZERO;
                    ui.style_mut().spacing.interact_size = Vec2::ZERO;
                    ui.style_mut().spacing.indent = 0.0;
                    ui.style_mut().spacing.item_spacing = Vec2::ZERO;

                    // ui.add_space(80.);
                });
            });
    }

    if let Some(delete) = delete {
        stack.remove(delete);
    }

    if let Some(swap) = swap
        && swap.1 < stack.len()
    {
        stack.swap(swap.0, swap.1);
    }
}

/// A ui for lossless JPEG editing
#[cfg(feature = "turbo")]
fn jpg_lossless_ui(state: &mut OculanteState, ui: &mut Ui) {
    if let Some(p) = &state.current_path.clone() {
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_string().to_lowercase());
        if ext != Some("jpg".to_string()) && ext != Some("jpeg".to_string()) {
            return;
        }

        ui.styled_collapsing("JPEG 無損編輯", |ui| {
            ui.label(format!(
                "{WARNING_CIRCLE} 這些按鈕會直接改寫檔案（修改時間會保留）。"
            ));
            let mut reload = false;

            ui.columns(3, |col| {
                if col[0].button("向右轉 90°").clicked()
                    && lossless_tx(p, turbojpeg::Transform::op(turbojpeg::TransformOp::Rot90)).is_ok()
                {
                    reload = true;
                }

                //◑
                if col[1].button("向左轉 90°").clicked()
                    && lossless_tx(p, turbojpeg::Transform::op(turbojpeg::TransformOp::Rot270)).is_ok()
                {
                    reload = true;
                }

                if col[2].button("轉 180°").clicked()
                    && lossless_tx(p, turbojpeg::Transform::op(turbojpeg::TransformOp::Rot180)).is_ok()
                {
                    reload = true;
                }
            });

            ui.columns(2, |col| {
                if col[0].button("左右翻轉").clicked()
                    && lossless_tx(p, turbojpeg::Transform::op(turbojpeg::TransformOp::Hflip)).is_ok()
                {
                    reload = true;
                }

                if col[1].button("上下翻轉").clicked()
                    && lossless_tx(p, turbojpeg::Transform::op(turbojpeg::TransformOp::Vflip)).is_ok()
                {
                    reload = true;
                }
            });

            ui.vertical_centered_justified(|ui| {
                let crop_ops = state
                    .edit_state
                    .image_op_stack
                    .iter()
                    .filter(|op|op.active)
                    .filter(|op| matches!(op.operation, ImageOperation::Crop(_)))
                    .map(|op|&op.operation)
                    .collect::<Vec<_>>();

                let crop = crop_ops
                    .first()
                    .cloned()
                    .cloned()
                    .unwrap_or(ImageOperation::Crop([0, 0, 0, 0]));

                if crop_ops.is_empty() {
                    info!("A missing crop operator was added.");
                    state
                        .edit_state
                        .image_op_stack
                        .push(ImgOpItem::new(ImageOperation::Crop([0, 0, 0, 0])))
                }

                ui.add_enabled_ui(crop != ImageOperation::Crop([0, 0, 0, 0]), |ui| {

                    if ui
                        .button("無損裁切")
                        .on_hover_text("照上面清單裡的裁切範圍裁")
                        .on_disabled_hover_text("先設定裁切範圍（簡單編輯可以拉框）。")
                        .clicked()
                        && let ImageOperation::Crop(amt) = crop {
                                debug!("CROP {:?}", amt);

                                let dim = state
                                    .current_image
                                    .as_ref()
                                    .map(|i| i.dimensions())
                                    .unwrap_or_default();

                                let crop_range = cropped_range(&amt, &dim);

                                let mut crop = turbojpeg::Transform::default();
                                crop.crop = Some(turbojpeg::TransformCrop {
                                    x: crop_range[0] as usize,
                                    y: crop_range[1] as usize,
                                    width: Some(crop_range[2] as usize),
                                    height: Some(crop_range[3] as usize),
                                });

                                match lossless_tx(
                                    p,
                                    crop
                                ) {
                                    Ok(_) => reload = true,
                                    Err(e) => log::warn!("{e}"),
                                };
                            };
                    });
                });

            if reload {
                state.reload();
            }
        });
    }
}
