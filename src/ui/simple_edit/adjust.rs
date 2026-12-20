//! 簡單編輯的「調整」和「濾鏡」分頁：亮度、對比、飽和度、色溫、銳利度、暗角、
//! 一鍵自動調整，和 8 種一鍵濾鏡。運算在 [`crate::adjust`]。

use super::*;
use crate::adjust::{Look, sharpen_amount, sharpen_kernel};

/// 標籤和數值各自對齊，滑桿使用中間剩下的寬度。
fn slider(ui: &mut Ui, value: &mut i32, range: std::ops::RangeInclusive<i32>, name: &str) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        ui.add_sized([52., 32.], Label::new(name));
        ui.spacing_mut().slider_width = (ui.available_width() - 58.).max(36.);
        let rail = ui.add(Slider::new(value, range.clone()).show_value(false));
        let number = ui.add_sized([46., 32.], DragValue::new(value).range(range));
        rail.union(number)
    }).inner
}

pub(super) fn adjust_section(
    ui: &mut Ui,
    state: &mut OculanteState,
    image_changed: &mut bool,
    pixels_changed: &mut bool,
) {
    section(ui, "光線與顏色");
    let stack = &mut state.edit_state.pixel_op_stack;

    let mut b = (pixel_value(
        stack,
        |op| match op {
            ImageOperation::Brightness(v) => Some(*v),
            _ => None,
        },
        0,
    ) as f32
        / BRIGHTNESS_SCALE)
        .round() as i32;
    if slider(ui, &mut b, -100..=100, "亮度").changed() {
        set_pixel_value(
            stack,
            |op| matches!(op, ImageOperation::Brightness(_)),
            (b as f32 * BRIGHTNESS_SCALE).round() as i32,
            0,
            ImageOperation::Brightness,
        );
        *pixels_changed = true;
    }

    let mut c = (pixel_value(
        stack,
        |op| match op {
            ImageOperation::Contrast(v) => Some(*v),
            _ => None,
        },
        0,
    ) as f32
        / CONTRAST_SCALE)
        .round() as i32;
    if slider(ui, &mut c, -100..=100, "對比").changed() {
        set_pixel_value(
            stack,
            |op| matches!(op, ImageOperation::Contrast(_)),
            (c as f32 * CONTRAST_SCALE).round() as i32,
            0,
            ImageOperation::Contrast,
        );
        *pixels_changed = true;
    }

    let mut s = pixel_value(
        stack,
        |op| match op {
            ImageOperation::HSV((0, s, 100)) => Some(*s - 100),
            _ => None,
        },
        0,
    );
    if slider(ui, &mut s, -100..=100, "飽和度").changed() {
        set_pixel_value(
            stack,
            |op| matches!(op, ImageOperation::HSV((0, _, 100))),
            s,
            0,
            |s| ImageOperation::HSV((0, s + 100, 100)),
        );
        *pixels_changed = true;
    }

    let mut t = pixel_value(
        stack,
        |op| match op {
            ImageOperation::Temperature(v) => Some(*v),
            _ => None,
        },
        0,
    );
    if slider(ui, &mut t, -100..=100, "色溫")
        .on_hover_text("往左偏冷（藍），往右偏暖（黃）")
        .changed()
    {
        set_pixel_value(
            stack,
            |op| matches!(op, ImageOperation::Temperature(_)),
            t,
            0,
            ImageOperation::Temperature,
        );
        *pixels_changed = true;
    }

    // 銳利度和暗角要看到旁邊或位置，放在圖的運算裡（調大小之後）
    let images = &mut state.edit_state.image_op_stack;
    let mut sharp = pixel_value(
        images,
        |op| match op {
            ImageOperation::Filter3x3(k) => sharpen_amount(k),
            _ => None,
        },
        0,
    );
    if slider(ui, &mut sharp, 0..=100, "銳利度")
        .on_hover_text("邊緣更清楚；拉太多會有白邊和雜點")
        .changed()
    {
        set_pixel_value(
            images,
            |op| matches!(op, ImageOperation::Filter3x3(k) if sharpen_amount(k).is_some()),
            sharp,
            0,
            |v| ImageOperation::Filter3x3(sharpen_kernel(v)),
        );
        *image_changed = true;
    }

    let mut v = pixel_value(
        images,
        |op| match op {
            ImageOperation::Vignette(v) => Some(*v),
            _ => None,
        },
        0,
    );
    if slider(ui, &mut v, -100..=100, "暗角")
        .on_hover_text("往右四周變暗，往左四周變亮")
        .changed()
    {
        set_pixel_value(
            images,
            |op| matches!(op, ImageOperation::Vignette(_)),
            v,
            0,
            ImageOperation::Vignette,
        );
        *image_changed = true;
    }

    ui.add_space(4.);
    let stack = &mut state.edit_state.pixel_op_stack;
    let auto = find(stack, |op| matches!(op, ImageOperation::Levels(_)));
    let text = if auto.is_some() {
        "取消自動調整"
    } else {
        "一鍵自動調整"
    };
    if ui
        .button(text)
        .on_hover_text("把最暗的地方調成黑、最亮的調成白，灰濛濛的照片會清楚一點")
        .clicked()
    {
        match auto {
            Some(i) => {
                stack.remove(i);
                *pixels_changed = true;
            }
            None => {
                let levels = state
                    .current_image
                    .as_deref()
                    .map(crate::tone::Histogram::of)
                    .and_then(|h| auto_levels(&h));
                match levels {
                    Some(levels) => {
                        let default = crate::tone::Levels::default();
                        state
                            .edit_state
                            .pixel_op_stack
                            .push(ImgOpItem::new(ImageOperation::Levels([
                                levels, default, default, default,
                            ])));
                        *pixels_changed = true;
                    }
                    None => state.send_message_info("這張的亮暗已經很完整，不用自動調整"),
                }
            }
        }
    }
}

/// 目前套的一鍵濾鏡
pub fn look(stack: &[ImgOpItem]) -> Option<Look> {
    stack
        .iter()
        .filter(|item| item.active)
        .find_map(|item| match item.operation {
            ImageOperation::Look(look) => Some(look),
            _ => None,
        })
}

/// 換一鍵濾鏡，`None` 是拿掉。放在像素運算最前面，後面的滑桿才能再微調。
pub fn set_look(stack: &mut Vec<ImgOpItem>, look: Option<Look>) {
    stack.retain(|item| !matches!(item.operation, ImageOperation::Look(_)));
    if let Some(look) = look {
        stack.insert(0, ImgOpItem::new(ImageOperation::Look(look)));
    }
}

/// 濾鏡按鈕上的小圖多高
const PREVIEW_HEIGHT: u32 = 64;

/// 每種濾鏡的小圖，用目前這張圖縮小後套上去，一張圖只做一次
fn previews(ui: &Ui, state: &mut OculanteState) -> Option<Vec<egui::TextureHandle>> {
    let version = state.image_version;
    if let Some((v, textures)) = &state.edit_state.simple.look_previews
        && *v == version
    {
        return Some(textures.0.clone());
    }
    let image = state.current_image.as_deref()?;
    if image.width() == 0 || image.height() == 0 {
        return None;
    }
    let width = (image.width() as u64 * PREVIEW_HEIGHT as u64 / image.height() as u64)
        .clamp(16, PREVIEW_HEIGHT as u64 * 2) as u32;
    let small = DynamicImage::ImageRgb8(image.thumbnail_exact(width, PREVIEW_HEIGHT).to_rgb8());
    let mut textures = vec![];
    for look in std::iter::once(None).chain(Look::ALL.map(Some)) {
        let mut preview = small.clone();
        if let Some(look) = look {
            _ = crate::image_editing::process_pixels(
                &mut preview,
                &vec![ImageOperation::Look(look)],
            );
        }
        let rgba = preview.to_rgba8();
        let color = egui::ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        );
        let name = look.map_or("原圖", |l| l.name());
        textures.push(ui.ctx().load_texture(
            format!("look_preview_{name}"),
            color,
            egui::TextureOptions::LINEAR,
        ));
    }
    state.edit_state.simple.look_previews = Some((version, Previews(textures.clone())));
    Some(textures)
}

pub(super) fn looks_section(ui: &mut Ui, state: &mut OculanteState, pixels_changed: &mut bool) {
    section(ui, "一鍵濾鏡");
    ui.label(
        RichText::new("點一下套用，再點「原圖」拿掉。套上後「調整」的滑桿還能再微調。").small(),
    );
    ui.add_space(4.);
    let current = look(&state.edit_state.pixel_op_stack);
    let textures = previews(ui, state);
    let choices: Vec<Option<Look>> = std::iter::once(None).chain(Look::ALL.map(Some)).collect();
    let spacing = ui.spacing().item_spacing.x;
    let width = ((ui.available_width() - spacing * 2.) / 3.).floor().max(40.);
    let mut picked = None;
    for (row, chunk) in choices.chunks(3).enumerate() {
        ui.horizontal(|ui| {
            for (i, choice) in chunk.iter().enumerate() {
                let name = choice.map_or("原圖", |l| l.name());
                let on = current == *choice;
                let (fill, text) = selection_colors(ui);
                let mut label = RichText::new(name);
                if on {
                    label = label.color(text);
                }
                let index = row * 3 + i;
                let button = match textures.as_ref().and_then(|t| t.get(index)) {
                    Some(texture) => {
                        let size = texture.size_vec2();
                        let scale = ((width - 8.) / size.x).min(1.);
                        Button::image_and_text(
                            egui::Image::new((texture.id(), size * scale)),
                            label,
                        )
                        .min_size(vec2(width, 0.))
                    }
                    None => Button::new(label).min_size(vec2(width, 32.)),
                };
                let button = if on { button.fill(fill) } else { button };
                if ui.add(button).clicked() {
                    picked = Some(*choice);
                }
            }
        });
    }
    if let Some(choice) = picked
        && choice != current
    {
        set_look(&mut state.edit_state.pixel_op_stack, choice);
        *pixels_changed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 濾鏡只有一個，放最前面；換一個是換掉，不是疊上去；拿掉就沒了
    #[test]
    fn one_look_at_a_time_in_front() {
        let mut stack = vec![ImgOpItem::new(ImageOperation::Brightness(20))];
        set_look(&mut stack, Some(Look::Mono));
        set_look(&mut stack, Some(Look::Warm));
        assert_eq!(look(&stack), Some(Look::Warm));
        assert_eq!(stack.len(), 2);
        assert_eq!(stack[0].operation, ImageOperation::Look(Look::Warm));
        set_look(&mut stack, None);
        assert_eq!(look(&stack), None);
        assert_eq!(stack.len(), 1);
    }

    /// 色溫、銳利度、暗角回到 0 就拿掉，JPEG 才能再無損存
    #[test]
    fn sliders_back_at_zero_leave_nothing() {
        let mut stack = vec![];
        set_pixel_value(
            &mut stack,
            |op| matches!(op, ImageOperation::Vignette(_)),
            40,
            0,
            ImageOperation::Vignette,
        );
        assert_eq!(stack.len(), 1);
        set_pixel_value(
            &mut stack,
            |op| matches!(op, ImageOperation::Vignette(_)),
            0,
            0,
            ImageOperation::Vignette,
        );
        assert!(stack.is_empty());
        let mut state = OculanteState::default();
        state.edit_state.image_op_stack =
            vec![ImgOpItem::new(ImageOperation::Filter3x3(sharpen_kernel(30)))];
        assert_eq!(lossless_plan(&state), None);
        state.edit_state.image_op_stack.clear();
        state.edit_state.pixel_op_stack = vec![ImgOpItem::new(ImageOperation::Temperature(10))];
        assert_eq!(lossless_plan(&state), None);
    }
}
