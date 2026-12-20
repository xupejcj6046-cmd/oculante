//! 簡單編輯「變形」分頁的拉直（任意角度，自動裁掉黑角）和梯形校正（拉四個角）。
//! 拉直用新的 `Straighten` 運算，梯形校正用官方的 `CropPerspective`。

use super::*;
use crate::adjust::{STRAIGHTEN_MAX, STRAIGHTEN_SCALE};

/// 現在拉直幾度
pub fn straighten_degrees(stack: &[ImgOpItem]) -> f32 {
    stack
        .iter()
        .filter(|item| item.active)
        .find_map(|item| match item.operation {
            ImageOperation::Straighten(a) => Some(a as f32 / STRAIGHTEN_SCALE),
            _ => None,
        })
        .unwrap_or(0.)
}

/// 設拉直的角度，0 就拿掉。排在轉向、翻轉後面，裁切前面。
pub fn set_straighten(stack: &mut Vec<ImgOpItem>, degrees: f32) {
    let value = (degrees.clamp(-STRAIGHTEN_MAX, STRAIGHTEN_MAX) * STRAIGHTEN_SCALE).round() as i32;
    match find(stack, |op| matches!(op, ImageOperation::Straighten(_))) {
        Some(i) if value == 0 => {
            stack.remove(i);
        }
        Some(i) => {
            stack[i].operation = ImageOperation::Straighten(value);
            stack[i].active = true;
        }
        None if value != 0 => insert_ordered(stack, ImageOperation::Straighten(value)),
        None => {}
    }
}

pub(super) fn straighten_section(
    ui: &mut Ui,
    state: &mut OculanteState,
    image_changed: &mut bool,
) {
    section(ui, "拉直");
    let original = state
        .current_image
        .as_ref()
        .map(|img| (img.width(), img.height()))
        .unwrap_or_default();
    let stack = &mut state.edit_state.image_op_stack;
    // 梯形校正的四個角是照拉直前的圖記的，拉直一改就對不上了
    let locked = stack
        .iter()
        .any(|item| matches!(item.operation, ImageOperation::CropPerspective { .. }));
    let mut degrees = straighten_degrees(stack);
    let mut wanted = None;
    let r = ui
        .add_enabled_ui(!locked, |ui| {
            let r = ui.add(
                Slider::new(&mut degrees, -STRAIGHTEN_MAX..=STRAIGHTEN_MAX)
                    .step_by(0.1)
                    .fixed_decimals(1)
                    .suffix("°")
                    .text("角度"),
            );
            if r.changed() {
                wanted = Some(degrees);
            }
            ui.horizontal(|ui| {
                for step in [-1., -0.1, 0.1, 1.] {
                    if ui.small_button(format!("{step:+}°")).clicked() {
                        wanted = Some(degrees + step);
                    }
                }
                if ui
                    .add_enabled(degrees != 0., Button::new("歸零").small())
                    .clicked()
                {
                    wanted = Some(0.);
                }
            });
            r
        })
        .inner;
    if let Some(degrees) = wanted {
        // 拉直會改變大小，調大小照原本的百分比
        let percent = resize_percent(stack, original);
        set_straighten(stack, degrees);
        if percent != 100 {
            set_resize_percent(stack, original, percent);
        }
        *image_changed = true;
    }
    // 拖的時候圖上畫格線，對著水平線、牆角拉
    state.edit_state.simple.show_grid = r.dragged() || r.has_focus();
    let hint = if locked {
        "已經做了梯形校正：要拉直請先按下面的「取消梯形校正」，拉直後再校正。"
    } else {
        "往右是順時針轉；轉過後四周的黑角會自動裁掉，比例不變。"
    };
    ui.label(RichText::new(hint).small());
}

/// 拉直時畫在圖上的格線
pub(super) fn grid_canvas(ctx: &egui::Context, geo: &ImageGeometry) {
    let dims = (geo.dimensions.0 as f32, geo.dimensions.1 as f32);
    if dims.0 <= 0. || dims.1 <= 0. || geo.scale <= 0. {
        return;
    }
    let rect = Rect::from_min_size(
        pos2(geo.offset.x, geo.offset.y),
        vec2(dims.0 * geo.scale, dims.1 * geo.scale),
    );
    let painter = ctx
        .layer_painter(egui::LayerId::new(egui::Order::Middle, Id::new("simple_grid")))
        .with_clip_rect(crate::image_editing::canvas_rect(ctx));
    let stroke = Stroke::new(1., opacity(WHITE, Opacity::Half));
    let shadow = Stroke::new(3., opacity(BLACK, Opacity::Light));
    let lines = 8;
    for i in 1..lines {
        let t = i as f32 / lines as f32;
        let x = rect.min.x + rect.width() * t;
        let y = rect.min.y + rect.height() * t;
        for s in [shadow, stroke] {
            painter.line_segment([pos2(x, rect.min.y), pos2(x, rect.max.y)], s);
            painter.line_segment([pos2(rect.min.x, y), pos2(rect.max.x, y)], s);
        }
    }
}

// ===== 梯形校正 =====

pub(super) fn perspective_section(
    ui: &mut Ui,
    state: &mut OculanteState,
    image_changed: &mut bool,
) {
    section(ui, "梯形校正");
    let active = state.edit_state.simple.perspective.is_some();
    let has = state
        .edit_state
        .image_op_stack
        .iter()
        .any(|item| item.active && matches!(item.operation, ImageOperation::CropPerspective { .. }));
    if !active {
        ui.add_enabled_ui(!state.edit_state.simple.cropping, |ui| {
            let text = if has { "重新調整四個角" } else { "拉四個角校正" };
            if ui
                .button(text)
                .on_hover_text("斜斜拍的文件、白板、招牌：把四個角拉到它的四個角，就會拉成正的")
                .clicked()
            {
                start_perspective(state);
                *image_changed = true;
            }
            if has && ui.button("取消梯形校正").clicked() {
                let original = state
                    .current_image
                    .as_ref()
                    .map(|img| (img.width(), img.height()))
                    .unwrap_or_default();
                let stack = &mut state.edit_state.image_op_stack;
                let percent = resize_percent(stack, original);
                stack.retain(|item| !matches!(item.operation, ImageOperation::CropPerspective { .. }));
                if percent != 100 {
                    set_resize_percent(stack, original, percent);
                }
                *image_changed = true;
            }
        });
    } else {
        ui.label(RichText::new("拖曳四個角的圓點，對準要拉正的東西的四個角").small());
        ui.columns(3, |col| {
            if col[0].button("套用").clicked() {
                finish_perspective(state, true);
                *image_changed = true;
            }
            if col[1].button("重設").clicked() {
                state.edit_state.simple.perspective = Some(FULL);
            }
            if col[2].button("取消").clicked() {
                finish_perspective(state, false);
                *image_changed = true;
            }
        });
    }
}

/// 整張圖的四個角：左上、右上、右下、左下，0 到 1
const FULL: [Pos2; 4] = [
    Pos2::new(0., 0.),
    Pos2::new(1., 0.),
    Pos2::new(1., 1.),
    Pos2::new(0., 1.),
];

/// 開始拉四個角：先關掉梯形校正、裁切、調大小，看得到整張圖
pub fn start_perspective(state: &mut OculanteState) {
    let edit = &mut state.edit_state;
    let mut corners = FULL;
    for item in edit.image_op_stack.iter() {
        if let ImageOperation::CropPerspective {
            points,
            original_size,
        } = &item.operation
            && item.active
            && original_size.0 > 0
            && original_size.1 > 0
        {
            let at = |p: (u32, u32)| {
                pos2(
                    p.0 as f32 / original_size.0 as f32,
                    p.1 as f32 / original_size.1 as f32,
                )
            };
            // 官方的順序是左上、右上、左下、右下
            corners = [at(points[0]), at(points[1]), at(points[3]), at(points[2])];
        }
    }
    pause(edit, |op| {
        matches!(
            op,
            ImageOperation::CropPerspective { .. }
                | ImageOperation::Crop(_)
                | ImageOperation::Resize { .. }
        )
    });
    edit.simple.perspective = Some(corners);
    edit.simple.perspective_drag = None;
    state.reset_image = true;
}

/// 結束拉四個角。`apply` 存成官方的梯形校正，四個角都在圖的角就拿掉。
pub fn finish_perspective(state: &mut OculanteState, apply: bool) {
    // 拉的時候畫面上就是要校正的那張圖
    let dims = state.image_geometry.dimensions;
    let original = state
        .current_image
        .as_ref()
        .map(|img| (img.width(), img.height()))
        .unwrap_or_default();
    let edit = &mut state.edit_state;
    resume(edit);
    let corners = edit.simple.perspective.take();
    edit.simple.perspective_drag = None;
    edit.block_panning = false;
    state.reset_image = true;
    if !apply {
        return;
    }
    let Some(corners) = corners else {
        return;
    };
    let stack = &mut edit.image_op_stack;
    // 調大小照原本的百分比
    let percent = resize_percent(stack, original);
    stack.retain(|item| !matches!(item.operation, ImageOperation::CropPerspective { .. }));
    if let Some(op) = perspective_op(corners, dims) {
        insert_ordered(stack, op);
    }
    if percent != 100 {
        set_resize_percent(stack, original, percent);
    }
}

/// 四個角換成官方的梯形校正，像素座標。角都在圖的角或擠成一條線就沒有。
pub fn perspective_op(corners: [Pos2; 4], dims: (u32, u32)) -> Option<ImageOperation> {
    let px = |p: Pos2| {
        (
            (p.x.clamp(0., 1.) * dims.0 as f32).round() as u32,
            (p.y.clamp(0., 1.) * dims.1 as f32).round() as u32,
        )
    };
    // 左上、右上、左下、右下
    let points = [px(corners[0]), px(corners[1]), px(corners[3]), px(corners[2])];
    let full = [(0, 0), (dims.0, 0), (0, dims.1), dims];
    if points == full || crate::image_editing::perspective(&points).is_none() {
        return None;
    }
    Some(ImageOperation::CropPerspective {
        points,
        original_size: dims,
    })
}

/// 圖轉向、翻轉時，梯形校正的四個角跟著走。`turn` 是順時針轉幾次 90 度，
/// `mirror` 是先左右翻。
pub(super) fn map_perspective(stack: &mut [ImgOpItem], mirror: bool, turn: u8) {
    for item in stack.iter_mut() {
        if let ImageOperation::CropPerspective {
            points,
            original_size,
        } = &mut item.operation
        {
            let (mut w, mut h) = *original_size;
            let mut pts = points.map(|p| (p.0 as i64, p.1 as i64));
            if mirror {
                pts = pts.map(|(x, y)| (w as i64 - x, y));
            }
            for _ in 0..turn % 4 {
                pts = pts.map(|(x, y)| (h as i64 - y, x));
                (w, h) = (h, w);
            }
            // 重新排成左上、右上、左下、右下
            let mut sorted = pts.map(|(x, y)| (x.max(0) as u32, y.max(0) as u32));
            sorted.sort_by_key(|p| p.1);
            let (top, bottom) = sorted.split_at_mut(2);
            top.sort_by_key(|p| p.0);
            bottom.sort_by_key(|p| p.0);
            *points = [top[0], top[1], bottom[0], bottom[1]];
            *original_size = (w, h);
        }
    }
}

/// 拉四個角到一半時圖轉向、翻轉，正在拉的四個角也跟著走，再排回左上、右上、右下、左下
pub(super) fn map_corners(simple: &mut SimpleEdit, mirror: bool, turn: u8) {
    let Some(corners) = &mut simple.perspective else {
        return;
    };
    let mut pts = *corners;
    if mirror {
        pts = pts.map(|p| pos2(1. - p.x, p.y));
    }
    for _ in 0..turn % 4 {
        pts = pts.map(|p| pos2(1. - p.y, p.x));
    }
    let mut sorted = pts;
    sorted.sort_by(|a, b| a.y.total_cmp(&b.y));
    let (top, bottom) = sorted.split_at_mut(2);
    top.sort_by(|a, b| a.x.total_cmp(&b.x));
    bottom.sort_by(|a, b| a.x.total_cmp(&b.x));
    *corners = [top[0], top[1], bottom[1], bottom[0]];
    simple.perspective_drag = None;
}

/// 圖上的四個角：拖圓點移動，框外變暗
pub(super) fn perspective_canvas(
    ctx: &egui::Context,
    simple: &mut SimpleEdit,
    geo: &ImageGeometry,
    pointer_over_ui: bool,
    block_panning: &mut bool,
) {
    let dims = (geo.dimensions.0 as f32, geo.dimensions.1 as f32);
    let Some(corners) = simple.perspective.as_mut() else {
        return;
    };
    if dims.0 <= 0. || dims.1 <= 0. || geo.scale <= 0. {
        return;
    }
    let origin = pos2(geo.offset.x, geo.offset.y);
    let size = vec2(dims.0 * geo.scale, dims.1 * geo.scale);
    let to_screen = |p: Pos2| origin + vec2(p.x * size.x, p.y * size.y);
    let to_image = |p: Pos2| pos2((p.x - origin.x) / size.x, (p.y - origin.y) / size.y);
    let (hover, pressed, down, middle) = ctx.input(|i| {
        (
            i.pointer.hover_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.button_down(egui::PointerButton::Middle),
        )
    });
    *block_panning = !middle;
    // 在視窗外放開也算放開
    if !down {
        simple.perspective_drag = None;
    }
    if let Some(pos) = hover {
        let near = corners
            .iter()
            .enumerate()
            .map(|(i, c)| (i, to_screen(*c).distance(pos)))
            .filter(|(_, d)| *d < 16.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        if pressed && !pointer_over_ui {
            simple.perspective_drag = near;
        }
        if let Some(i) = simple.perspective_drag {
            let p = to_image(pos);
            corners[i] = pos2(p.x.clamp(0., 1.), p.y.clamp(0., 1.));
            ctx.request_repaint();
        }
        if !pointer_over_ui {
            ctx.set_cursor_icon(if simple.perspective_drag.is_some() {
                CursorIcon::Grabbing
            } else if near.is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Default
            });
        }
    }

    let painter = ctx
        .layer_painter(egui::LayerId::new(egui::Order::Middle, Id::new("simple_perspective")))
        .with_clip_rect(crate::image_editing::canvas_rect(ctx));
    let screen: Vec<Pos2> = corners.iter().map(|c| to_screen(*c)).collect();
    painter.rect_filled(
        Rect::from_min_size(origin, size),
        0.,
        opacity(BLACK, Opacity::Light),
    );
    // 框裡的格線，看得出拉正後的樣子
    let thin = Stroke::new(1., opacity(WHITE, Opacity::Half));
    for t in [1. / 3., 2. / 3.] {
        let lerp = |a: Pos2, b: Pos2| a + (b - a) * t;
        painter.line_segment([lerp(screen[0], screen[1]), lerp(screen[3], screen[2])], thin);
        painter.line_segment([lerp(screen[0], screen[3]), lerp(screen[1], screen[2])], thin);
    }
    let mut outline = screen.clone();
    outline.push(screen[0]);
    painter.add(egui::Shape::line(
        outline.clone(),
        Stroke::new(3., opacity(BLACK, Opacity::Half)),
    ));
    painter.add(egui::Shape::line(outline, Stroke::new(1.5, YELLOW)));
    for (i, c) in screen.iter().enumerate() {
        let on = simple.perspective_drag == Some(i);
        painter.circle_filled(*c, if on { 9. } else { 7. }, WHITE);
        painter.circle_stroke(*c, if on { 9. } else { 7. }, Stroke::new(1.5, BLACK));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 拉直排在轉向、翻轉後面，裁切、調大小前面；歸零就拿掉
    #[test]
    fn straighten_goes_between_the_turn_and_the_crop() {
        let mut stack: Vec<ImgOpItem> = [
            ImageOperation::Rotate(90),
            ImageOperation::Crop([100, 0, 0, 0]),
            ImageOperation::Resize {
                dimensions: (10, 10),
                aspect: true,
                filter: ScaleFilter::Lanczos3,
            },
        ]
        .into_iter()
        .map(ImgOpItem::new)
        .collect();
        set_straighten(&mut stack, 7.9);
        assert_eq!(stack[1].operation, ImageOperation::Straighten(790));
        assert_eq!(straighten_degrees(&stack), 7.9);
        // 最多 45 度
        set_straighten(&mut stack, 80.);
        assert_eq!(straighten_degrees(&stack), 45.);
        set_straighten(&mut stack, 0.);
        assert_eq!(stack.len(), 3);
    }

    /// 拉直後存檔大小算得對：跟真的跑一次一樣
    #[test]
    fn the_size_after_straightening_is_known_before() {
        let original = DynamicImage::new_rgb8(400, 300);
        let mut stack = vec![];
        set_straighten(&mut stack, 7.9);
        let mut result = original.clone();
        for item in &stack {
            item.operation.process_image(&mut result).unwrap();
        }
        assert_eq!(
            size_before_resize(&stack, (400, 300)),
            (result.width(), result.height())
        );
    }

    /// 四個角換成官方梯形校正的順序（左上、右上、左下、右下）；都在角落就不算
    #[test]
    fn four_corners_become_a_perspective_crop() {
        let dims = (200, 100);
        assert_eq!(perspective_op(FULL, dims), None);
        let corners = [
            pos2(0.1, 0.2),
            pos2(0.9, 0.1),
            pos2(1.0, 1.0),
            pos2(0.0, 0.9),
        ];
        let Some(ImageOperation::CropPerspective {
            points,
            original_size,
        }) = perspective_op(corners, dims)
        else {
            panic!("沒有梯形校正");
        };
        assert_eq!(points, [(20, 20), (180, 10), (0, 90), (200, 100)]);
        assert_eq!(original_size, dims);
        // 擠成一條線的不算
        let flat = [pos2(0., 0.5), pos2(1., 0.5), pos2(1., 0.5), pos2(0., 0.5)];
        assert_eq!(perspective_op(flat, dims), None);
    }

    /// 拉成正的：斜斜的四邊形拉正後，裡面的白色填滿整張
    #[test]
    fn a_skewed_sheet_comes_out_straight() {
        use image::{Rgb, RgbImage};
        // 黑底上一張白紙，四個角
        let corners_px = [(40., 30.), (170., 20.), (190., 90.), (20., 80.)];
        let inside = |x: f32, y: f32| {
            // 點在四邊形裡面（四條邊都在同一邊）
            (0..4).all(|i| {
                let (a, b) = (corners_px[i], corners_px[(i + 1) % 4]);
                (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0) >= 0.
            })
        };
        let img = RgbImage::from_fn(200, 100, |x, y| {
            if inside(x as f32 + 0.5, y as f32 + 0.5) {
                Rgb([255, 255, 255])
            } else {
                Rgb([0, 0, 0])
            }
        });
        let corners = corners_px.map(|(x, y)| pos2(x / 200., y / 100.));
        let op = perspective_op(corners, (200, 100)).unwrap();
        let mut out = DynamicImage::ImageRgb8(img);
        op.process_image(&mut out).unwrap();
        let out = out.to_rgb8();
        let (w, h) = out.dimensions();
        // 邊緣一兩個像素會混到黑色，裡面全白
        let white = (2..h - 2)
            .flat_map(|y| (2..w - 2).map(move |x| (x, y)))
            .filter(|(x, y)| out.get_pixel(*x, *y)[0] > 200)
            .count();
        let total = ((w - 4) * (h - 4)) as usize;
        assert!(white * 100 >= total * 98, "{white} / {total}");
    }

    /// 轉 90 度後再拉四個角：角跟著圖轉，四次回到原樣
    #[test]
    fn the_corners_turn_with_the_image() {
        let op = ImageOperation::CropPerspective {
            points: [(20, 20), (180, 10), (0, 90), (200, 100)],
            original_size: (200, 100),
        };
        let mut stack = vec![ImgOpItem::new(op.clone())];
        map_perspective(&mut stack, false, 1);
        let ImageOperation::CropPerspective {
            points,
            original_size,
        } = stack[0].operation.clone()
        else {
            unreachable!()
        };
        assert_eq!(original_size, (100, 200));
        // 原本左下 (0, 90) 轉到左上 (10, 0)
        assert_eq!(points[0], (10, 0));
        for _ in 0..3 {
            map_perspective(&mut stack, false, 1);
        }
        assert_eq!(stack[0].operation, op);
        // 左右翻兩次也回到原樣
        map_perspective(&mut stack, true, 0);
        map_perspective(&mut stack, true, 0);
        assert_eq!(stack[0].operation, op);
    }

    /// 拉四個角到一半時轉向、翻轉，畫面上的四個角跟著圖走，最後套用的跟先套用再轉一樣
    #[test]
    fn corners_being_dragged_turn_with_the_image() {
        let corners = [
            pos2(0.1, 0.2),
            pos2(0.9, 0.1),
            pos2(1.0, 1.0),
            pos2(0.0, 0.9),
        ];
        let dims = (200, 100);
        let mut simple = SimpleEdit {
            perspective: Some(corners),
            perspective_drag: Some(2),
            ..Default::default()
        };
        map_corners(&mut simple, false, 1);
        assert_eq!(simple.perspective_drag, None);
        // 拉好再轉，跟轉了再拉好，得到同一個梯形校正
        let mut applied = vec![ImgOpItem::new(perspective_op(corners, dims).unwrap())];
        map_perspective(&mut applied, false, 1);
        let turned = perspective_op(simple.perspective.unwrap(), (100, 200)).unwrap();
        assert_eq!(applied[0].operation, turned);
        // 左右翻也一樣
        let mut simple = SimpleEdit {
            perspective: Some(corners),
            ..Default::default()
        };
        map_corners(&mut simple, true, 0);
        let mut applied = vec![ImgOpItem::new(perspective_op(corners, dims).unwrap())];
        map_perspective(&mut applied, true, 0);
        assert_eq!(
            applied[0].operation,
            perspective_op(simple.perspective.unwrap(), dims).unwrap()
        );
    }

    /// 先拉暗角再裁切、拉直：裁切和拉直排到暗角前面，暗角才以裁好的圖為中心
    #[test]
    fn effects_stay_after_the_geometry() {
        let mut stack = vec![ImgOpItem::new(ImageOperation::Vignette(60))];
        set_straighten(&mut stack, 5.);
        super::super::insert_ordered(&mut stack, ImageOperation::Crop([100, 0, 0, 0]));
        let ops: Vec<_> = stack.iter().map(|i| i.operation.clone()).collect();
        assert_eq!(
            ops,
            [
                ImageOperation::Straighten(500),
                ImageOperation::Crop([100, 0, 0, 0]),
                ImageOperation::Vignette(60),
            ]
        );
    }
}
