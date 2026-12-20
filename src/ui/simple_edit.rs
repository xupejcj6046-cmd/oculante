//! 簡單編輯：分成調整／濾鏡／畫圖／變形四頁，下面是還原和存檔。
//! 拉框裁切、轉向、翻轉、調大小、存檔在這個檔；調整和濾鏡在 `adjust`，
//! 拉直和梯形校正在 `geometry`，畫圖用官方的標註（`crate::ui::annotate`）。
//!
//! 用的是原本的編輯堆疊（`image_op_stack`、`pixel_op_stack`），所以切到「進階」
//! 看得到同一批編輯，存檔也走原本的流程。這裡只管把常用的幾項放在一起，
//! 並讓它們在堆疊裡保持固定的順序：轉向 → 左右翻轉 → 拉直 → 梯形校正 → 裁切 → 調大小。

mod adjust;
mod geometry;

use geometry::{set_straighten, straighten_degrees};

use super::*;
use crate::appstate::{ImageGeometry, Message, OculanteState};
use crate::image_editing::{ImageOperation, ImgOpItem, cropped_range};
use std::path::PathBuf;

/// 裁切框的比例
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CropAspect {
    #[default]
    Free,
    Square,
    FourThree,
    SixteenNine,
    Original,
}

impl CropAspect {
    pub const ALL: [Self; 5] = [
        Self::Free,
        Self::Square,
        Self::FourThree,
        Self::SixteenNine,
        Self::Original,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "自由",
            Self::Square => "1:1",
            Self::FourThree => "4:3",
            Self::SixteenNine => "16:9",
            Self::Original => "原比例",
        }
    }

    /// 寬除以高。自由比例沒有。`portrait` 把 4:3、16:9 轉成直的 3:4、9:16。
    pub fn ratio(self, image: (f32, f32), portrait: bool) -> Option<f32> {
        let r = match self {
            Self::Free => return None,
            Self::Square => return Some(1.),
            Self::FourThree => 4. / 3.,
            Self::SixteenNine => 16. / 9.,
            Self::Original => return (image.1 > 0.).then(|| image.0 / image.1),
        };
        Some(if portrait { 1. / r } else { r })
    }
}

/// 正在拖的是裁切框的哪裡
#[derive(Debug, Clone, Copy, PartialEq)]
enum CropDrag {
    /// 拉一個新框，從這一點（0 到 1）開始
    New(Pos2),
    /// 搬整個框，滑鼠抓在框左上角往右下這麼遠的地方
    Move(Vec2),
    /// 角：0 左上、1 右上、2 右下、3 左下
    Corner(usize),
    /// 邊：0 上、1 右、2 下、3 左
    Edge(usize),
}

/// 簡單編輯面板自己的狀態，換圖就重來，不存檔
#[derive(Debug, Clone, Default)]
pub struct SimpleEdit {
    /// 正在圖上拉裁切框
    pub cropping: bool,
    /// 裁切框：左、上、右、下各留掉多少，0 到 1，以裁切前的圖為準
    pub crop: Option<[f32; 4]>,
    drag: Option<CropDrag>,
    pub aspect: CropAspect,
    /// 4:3、16:9 用直的
    pub portrait: bool,
    /// 拉框時先關掉的裁切和調大小，結束時照原樣打開
    paused: Vec<(u64, bool)>,
    /// 工具列改了編輯，面板要重算一次圖
    pub changed: bool,
    /// 正在拉梯形校正的四個角：左上、右上、右下、左下，0 到 1
    pub perspective: Option<[Pos2; 4]>,
    perspective_drag: Option<usize>,
    /// 拉直的滑桿正在拖，圖上畫格線
    show_grid: bool,
    /// 濾鏡按鈕上的小圖，是哪個 image_version 的
    look_previews: Option<(u64, Previews)>,
    /// 這個檔案有沒有原圖備份（每格都去看檔案太浪費，存檔、復原後重看）
    backup: Option<(PathBuf, bool)>,
}

/// 濾鏡小圖的材質（egui 的材質沒有 Debug）
#[derive(Clone)]
struct Previews(Vec<egui::TextureHandle>);

impl std::fmt::Debug for Previews {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} 張濾鏡小圖", self.0.len())
    }
}

impl SimpleEdit {
    /// 原圖備份被清掉了，下次畫面重查有沒有備份
    pub fn forget_backup(&mut self) {
        self.backup = None;
    }

    /// 拉框或拉四個角到一半：有運算暫時關著，不能存檔、不能換頁
    pub fn busy(&self) -> bool {
        self.cropping || self.perspective.is_some()
    }
}

/// 簡單編輯的分頁
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Adjust,
    Looks,
    Draw,
    Transform,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Adjust, Tab::Looks, Tab::Draw, Tab::Transform];

    fn label(self) -> &'static str {
        match self {
            Tab::Adjust => "調整",
            Tab::Looks => "濾鏡",
            Tab::Draw => "畫圖",
            Tab::Transform => "變形",
        }
    }
}

/// 拉框或拉四個角到一半就收掉（換圖、關面板、換頁時），暫停的運算放回去
pub fn cancel_modes(state: &mut OculanteState) {
    if state.edit_state.simple.cropping {
        finish_crop(state, false);
    }
    if state.edit_state.simple.perspective.is_some() {
        geometry::finish_perspective(state, false);
    }
}

// ===== 堆疊裡的固定位置 =====

/// 簡單編輯管的幾種運算在堆疊裡的順序，其他運算沒有
fn order_key(op: &ImageOperation) -> Option<u8> {
    match op {
        ImageOperation::Rotate(_) => Some(0),
        // 進階面板做的上下翻（Flip(true)）也排在這裡
        ImageOperation::Flip(_) => Some(1),
        ImageOperation::Straighten(_) => Some(2),
        ImageOperation::CropPerspective { .. } => Some(3),
        ImageOperation::Crop(_) => Some(4),
        ImageOperation::Resize { .. } => Some(5),
        _ => None,
    }
}

/// 放進堆疊，排在順序比它後面的第一個運算前面。暗角、銳利度這些效果沒有順序，
/// 一律排在轉向、拉直、裁切後面，暗角才會以裁好的圖為中心。
fn insert_ordered(stack: &mut Vec<ImgOpItem>, op: ImageOperation) {
    let key = order_key(&op);
    let index = key
        .and_then(|k| {
            stack
                .iter()
                .position(|item| order_key(&item.operation).is_none_or(|other| other > k))
        })
        .unwrap_or(stack.len());
    stack.insert(index, ImgOpItem::new(op));
}

fn find(stack: &[ImgOpItem], matches: impl Fn(&ImageOperation) -> bool) -> Option<usize> {
    stack.iter().position(|item| matches(&item.operation))
}

/// 目前轉了幾度，順時針，0、90、180、270
pub fn rotation(stack: &[ImgOpItem]) -> i16 {
    stack
        .iter()
        .filter(|item| item.active)
        .find_map(|item| match item.operation {
            ImageOperation::Rotate(angle) => Some(angle.rem_euclid(360)),
            _ => None,
        })
        .unwrap_or(0)
}

fn set_rotation(stack: &mut Vec<ImgOpItem>, angle: i16) {
    let angle = angle.rem_euclid(360);
    match find(stack, |op| matches!(op, ImageOperation::Rotate(_))) {
        Some(i) if angle == 0 => {
            stack.remove(i);
        }
        Some(i) => {
            stack[i].operation = ImageOperation::Rotate(angle);
            stack[i].active = true;
        }
        None if angle != 0 => insert_ordered(stack, ImageOperation::Rotate(angle)),
        None => {}
    }
}

/// 有沒有左右翻轉
pub fn flipped(stack: &[ImgOpItem]) -> bool {
    stack
        .iter()
        .any(|item| item.active && item.operation == ImageOperation::Flip(false))
}

fn toggle_flip(stack: &mut Vec<ImgOpItem>) {
    match find(stack, |op| *op == ImageOperation::Flip(false)) {
        Some(i) => {
            stack.remove(i);
        }
        None => insert_ordered(stack, ImageOperation::Flip(false)),
    }
}

/// 裁切框跟著圖順時針轉 90 度：左邊變上面
pub fn margins_cw<T: Copy>(m: [T; 4]) -> [T; 4] {
    [m[3], m[0], m[1], m[2]]
}

/// 裁切框跟著圖逆時針轉 90 度：上面變左邊
pub fn margins_ccw<T: Copy>(m: [T; 4]) -> [T; 4] {
    [m[1], m[2], m[3], m[0]]
}

/// 裁切框跟著圖左右翻
pub fn margins_flip_h<T: Copy>(m: [T; 4]) -> [T; 4] {
    [m[2], m[1], m[0], m[3]]
}

/// 裁切框跟著圖上下翻
pub fn margins_flip_v<T: Copy>(m: [T; 4]) -> [T; 4] {
    [m[0], m[3], m[2], m[1]]
}

fn map_crop(stack: &mut [ImgOpItem], simple: &mut SimpleEdit, f: fn([u32; 4]) -> [u32; 4]) {
    for item in stack.iter_mut() {
        if let ImageOperation::Crop(m) = &mut item.operation {
            *m = f(*m);
        }
    }
    // 正在拉的框也一起轉
    if let Some(c) = &mut simple.crop {
        let as_int = c.map(|v| (v * 1_000_000.).round() as u32);
        *c = f(as_int).map(|v| v as f32 / 1_000_000.);
    }
}

fn swap_resize(stack: &mut [ImgOpItem]) {
    for item in stack.iter_mut() {
        if let ImageOperation::Resize { dimensions, .. } = &mut item.operation {
            *dimensions = (dimensions.1, dimensions.0);
        }
    }
}

/// 把看到的圖轉 90 度。翻過的圖，轉的方向在翻轉之前要反過來。
pub fn rotate(stack: &mut Vec<ImgOpItem>, simple: &mut SimpleEdit, clockwise: bool) {
    let mut delta = if clockwise { 90 } else { 270 };
    if flipped(stack) {
        delta = 360 - delta;
    }
    set_rotation(stack, rotation(stack) + delta);
    map_crop(stack, simple, if clockwise { margins_cw } else { margins_ccw });
    geometry::map_perspective(stack, false, if clockwise { 1 } else { 3 });
    geometry::map_corners(simple, false, if clockwise { 1 } else { 3 });
    swap_resize(stack);
    simple.changed = true;
}

/// 把看到的圖左右翻（`horizontal`）或上下翻。上下翻等於左右翻再轉 180 度。
pub fn flip(stack: &mut Vec<ImgOpItem>, simple: &mut SimpleEdit, horizontal: bool) {
    toggle_flip(stack);
    // 鏡像過來，拉直的方向也反過來
    let degrees = straighten_degrees(stack);
    if degrees != 0. {
        set_straighten(stack, -degrees);
    }
    if horizontal {
        map_crop(stack, simple, margins_flip_h);
        geometry::map_perspective(stack, true, 0);
        geometry::map_corners(simple, true, 0);
    } else {
        set_rotation(stack, rotation(stack) + 180);
        map_crop(stack, simple, margins_flip_v);
        geometry::map_perspective(stack, true, 2);
        geometry::map_corners(simple, true, 2);
    }
    simple.changed = true;
}

/// 裁切後、調大小前的圖有多大：照堆疊一步一步算轉向、拉直、梯形校正、裁切
pub fn size_before_resize(stack: &[ImgOpItem], original: (u32, u32)) -> (u32, u32) {
    let mut dims = original;
    for item in stack.iter().filter(|item| item.active) {
        match &item.operation {
            ImageOperation::Rotate(a) if matches!(a.rem_euclid(360), 90 | 270) => {
                dims = (dims.1, dims.0)
            }
            ImageOperation::Straighten(a) => {
                dims = crate::adjust::straighten_size(
                    dims,
                    *a as f32 / crate::adjust::STRAIGHTEN_SCALE,
                )
            }
            ImageOperation::CropPerspective { points, .. } => {
                if let Some((_, size)) = crate::image_editing::perspective(points) {
                    dims = size;
                }
            }
            ImageOperation::Crop(m) if *m != [0, 0, 0, 0] => {
                let window = cropped_range(m, &dims);
                dims = (window[2].max(1), window[3].max(1));
            }
            ImageOperation::Resize { .. } => break,
            _ => {}
        }
    }
    dims
}

/// 調大小的百分比，沒調是 100
pub fn resize_percent(stack: &[ImgOpItem], original: (u32, u32)) -> u32 {
    let base = size_before_resize(stack, original);
    stack
        .iter()
        .find_map(|item| match item.operation {
            ImageOperation::Resize { dimensions, .. } if item.active && base.0 > 0 => {
                Some((dimensions.0 as f32 * 100. / base.0 as f32).round() as u32)
            }
            _ => None,
        })
        .unwrap_or(100)
}

pub fn set_resize_percent(stack: &mut Vec<ImgOpItem>, original: (u32, u32), percent: u32) {
    let index = find(stack, |op| matches!(op, ImageOperation::Resize { .. }));
    if percent == 100 {
        if let Some(i) = index {
            stack.remove(i);
        }
        return;
    }
    let base = size_before_resize(stack, original);
    let scale = percent as f32 / 100.;
    let dimensions = (
        ((base.0 as f32 * scale).round() as u32).max(1),
        ((base.1 as f32 * scale).round() as u32).max(1),
    );
    match index {
        Some(i) => {
            if let ImageOperation::Resize { dimensions: d, .. } = &mut stack[i].operation {
                *d = dimensions;
            }
            stack[i].active = true;
        }
        None => insert_ordered(
            stack,
            ImageOperation::Resize {
                dimensions,
                aspect: true,
                filter: ScaleFilter::Lanczos3,
            },
        ),
    }
}

/// 一個像素運算的數值，沒有就是 `none`
fn pixel_value(
    stack: &[ImgOpItem],
    get: impl Fn(&ImageOperation) -> Option<i32>,
    none: i32,
) -> i32 {
    stack
        .iter()
        .filter(|item| item.active)
        .find_map(|item| get(&item.operation))
        .unwrap_or(none)
}

/// 設一個像素運算，回到 `none` 就拿掉，堆疊才乾淨（JPEG 才能無損存）
fn set_pixel_value(
    stack: &mut Vec<ImgOpItem>,
    is: impl Fn(&ImageOperation) -> bool,
    value: i32,
    none: i32,
    make: impl Fn(i32) -> ImageOperation,
) {
    let index = find(stack, &is);
    match index {
        Some(i) if value == none => {
            stack.remove(i);
        }
        Some(i) => {
            stack[i].operation = make(value);
            stack[i].active = true;
        }
        None if value != none => stack.push(ImgOpItem::new(make(value))),
        None => {}
    }
}

/// 面板上 -100 到 100，換成運算裡的數值
const BRIGHTNESS_SCALE: f32 = 1.28;
const CONTRAST_SCALE: f32 = 1.28;

/// 自動調整：最暗、最亮各 0.5% 的地方當成黑和白，把中間拉開。
/// 已經夠開就回傳 None。
pub fn auto_levels(histogram: &crate::tone::Histogram) -> Option<crate::tone::Levels> {
    let luma = &histogram.0[0];
    let total: u64 = luma.iter().map(|&c| c as u64).sum();
    if total == 0 {
        return None;
    }
    let clip = (total as f64 * 0.005) as u64;
    let mut sum = 0;
    let mut black = 0u8;
    for (v, &c) in luma.iter().enumerate() {
        sum += c as u64;
        if sum > clip {
            black = v as u8;
            break;
        }
    }
    let mut sum = 0;
    let mut white = 255u8;
    for (v, &c) in luma.iter().enumerate().rev() {
        sum += c as u64;
        if sum > clip {
            white = v as u8;
            break;
        }
    }
    if white <= black.saturating_add(16) || (black <= 3 && white >= 252) {
        return None;
    }
    Some(crate::tone::Levels {
        black,
        white,
        ..Default::default()
    })
}

// ===== 存檔 =====

/// JPEG 只轉向、翻轉、裁切時，可以不重新壓縮直接存
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LosslessPlan {
    pub rotation: i16,
    pub flip: bool,
    pub crop: Option<[u32; 4]>,
}

pub fn is_jpeg(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| e == "jpg" || e == "jpeg")
}

/// 這些編輯能不能不重新壓縮存成 JPEG
pub fn lossless_plan(state: &OculanteState) -> Option<LosslessPlan> {
    if !cfg!(feature = "turbo") || state.animated {
        return None;
    }
    let edit = &state.edit_state;
    if edit.pixel_op_stack.iter().any(|item| item.active)
        || edit.paint_strokes.iter().any(|s| !s.is_empty())
    {
        return None;
    }
    let mut plan = LosslessPlan::default();
    for item in edit.image_op_stack.iter().filter(|item| item.active) {
        match &item.operation {
            ImageOperation::Rotate(a) => plan.rotation = a.rem_euclid(360),
            ImageOperation::Flip(false) => plan.flip = !plan.flip,
            ImageOperation::Crop(m) if *m == [0, 0, 0, 0] => {}
            ImageOperation::Crop(m) => plan.crop = Some(*m),
            _ => return None,
        }
    }
    // 順序要跟預覽一樣：轉向、翻轉、裁切，每種最多一個。進階面板可以放兩個
    // 轉向或兩個裁切（第二個裁的是裁過的圖），計畫裝不下，就改走重新壓縮。
    let order: Vec<u8> = edit
        .image_op_stack
        .iter()
        .filter(|item| item.active)
        .filter(|item| !matches!(item.operation, ImageOperation::Crop([0, 0, 0, 0])))
        .filter_map(|item| order_key(&item.operation))
        .collect();
    if !order.windows(2).all(|w| w[0] < w[1]) {
        return None;
    }
    Some(plan)
}

/// 檔案的修改時間，存完放回去
pub fn modified_time(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// 把修改時間放回去。做不到就算了，圖已經存好了。
pub fn restore_modified_time(path: &Path, time: Option<std::time::SystemTime>) {
    let Some(time) = time else {
        return;
    };
    let result = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(time));
    if let Err(e) = result {
        log::warn!("{} 的修改時間沒能放回去：{e}", path.display());
    }
}

/// 在原檔旁邊建一個新的暫存檔，副檔名不變。用 create_new：名字撞到別人的檔案
/// （或連結）就換一個，不會截斷它；同時存兩次也各拿各的。
fn create_temp(dest: &Path) -> std::io::Result<std::path::PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = dest
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or_default();
    let mut last = None;
    for _ in 0..100 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp = dest.with_file_name(format!(
            ".{stem}.oculante-{}-{nanos:x}-{n}{ext}",
            std::process::id()
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        // 寫的時候只有自己讀得到，換掉原檔前才套原檔的權限
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&temp) {
            Ok(_) => return Ok(temp),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no temporary file")))
}

/// 要換掉的實際檔案：是連結就換連結指到的檔案，不是把連結換成一般檔。
/// 連結解析不了（斷掉、繞圈、沒權限）就不存，免得把連結換成一般檔。
fn real_target(dest: &Path) -> anyhow::Result<std::path::PathBuf> {
    match std::fs::symlink_metadata(dest) {
        Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(dest).map_err(|e| {
            anyhow::anyhow!("{} 是連結，但找不到它指到的檔案：{e}", dest.display())
        }),
        _ => Ok(dest.to_path_buf()),
    }
}

/// 檔案的建立時間，換掉檔案後放回去（Windows 的「建立日期」排序才不會跳）
fn created_time(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.created()).ok()
}

#[cfg(windows)]
fn restore_created_time(path: &Path, time: Option<std::time::SystemTime>) {
    use std::os::windows::fs::FileTimesExt;
    let Some(time) = time else {
        return;
    };
    let result = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| f.set_times(std::fs::FileTimes::new().set_created(time)));
    if let Err(e) = result {
        log::warn!("{} 的建立時間沒能放回去：{e}", path.display());
    }
}

#[cfg(not(windows))]
fn restore_created_time(_path: &Path, _time: Option<std::time::SystemTime>) {}

/// 先寫到同一個資料夾的暫存檔，`write` 全部做完（EXIF、修改時間）才換掉 `dest`。
/// 中途出錯時原檔不動，暫存檔刪掉。
pub fn replace_file(
    dest: &Path,
    write: impl FnOnce(&Path) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let dest = real_target(dest)?;
    let dest = dest.as_path();
    let temp = create_temp(dest)?;
    let original = std::fs::metadata(dest).ok();
    let created = created_time(dest);
    let result = write(&temp).and_then(|_| {
        restore_created_time(&temp, created);
        // 權限跟原檔一樣（Unix 的 0600 不會變成 0644）
        // （Windows 只有唯讀一個旗標：唯讀的原檔本來就換不掉，不用搬）
        #[cfg(unix)]
        if let Some(original) = &original {
            std::fs::set_permissions(&temp, original.permissions())?;
        }
        #[cfg(not(unix))]
        let _ = &original;
        std::fs::rename(&temp, dest)?;
        Ok(())
    });
    if result.is_err() {
        // 只刪自己建的暫存檔
        _ = std::fs::remove_file(&temp);
    }
    result
}

/// 把整個檔案內容寫到 `dest`，經過暫存檔
pub fn write_replacing(dest: &Path, data: &[u8]) -> anyhow::Result<()> {
    replace_file(dest, |temp| Ok(std::fs::write(temp, data)?))
}

/// 存一張編輯過的圖到 `dest`。能無損就無損，否則重新壓縮並帶上原檔的 EXIF。
/// 修改時間沿用原檔的。回傳給使用者看的訊息。
pub fn save_edited(
    image: &DynamicImage,
    source: Option<&Path>,
    dest: &Path,
    plan: Option<&LosslessPlan>,
    encoders: &Vec<FileEncoder>,
) -> anyhow::Result<String> {
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    #[cfg(feature = "turbo")]
    if let (Some(plan), Some(source)) = (plan, source)
        && is_jpeg(source)
        && is_jpeg(dest)
    {
        let time = modified_time(source);
        crate::originals::keep_before_overwrite(dest)?;
        crate::image_editing::lossless_jpeg_save(source, dest, plan)?;
        restore_modified_time(dest, time);
        _ = thumbnails::generate(dest);
        return Ok(format!("已存成 {name}（JPEG 沒有重新壓縮）"));
    }
    #[cfg(not(feature = "turbo"))]
    let _ = plan;
    // 進階面板「暫時關掉所有編輯」時結果是空的，存下去檔案就毀了
    if image.width() == 0 || image.height() == 0 {
        anyhow::bail!("預覽尚未完成，請稍後再試。");
    }
    // 修改時間也在這裡面放回去
    let warning = super::save_with_encoding(image, dest, source, encoders)?;
    Ok(match warning {
        Some(w) => format!("已存成 {name}，但{w}"),
        None => format!("已存成 {name}"),
    })
}

// ===== 面板 =====

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.);
    ui.label(RichText::new(title).strong().size(15.));
    ui.add_space(2.);
}

/// 簡單編輯面板，畫在編輯面板裡。改到圖的話把對應的旗標設起來，
/// 由 `edit_ui` 重新算圖。
pub fn simple_edit_ui(
    ui: &mut Ui,
    state: &mut OculanteState,
    image_changed: &mut bool,
    pixels_changed: &mut bool,
) {
    let ctx = ui.ctx().clone();
    let original = state
        .current_image
        .as_ref()
        .map(|img| (img.width(), img.height()))
        .unwrap_or_default();

    // 簡單編輯不畫筆刷
    state.edit_state.painting = false;

    let mut jump_save = false;
    ui.horizontal(|ui| {
        ui.heading("編輯圖片");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("存檔選項").on_hover_text("跳到存檔區，不會直接覆蓋圖片").clicked() {
                jump_save = true;
            }
        });
    });

    // 分頁，換圖也記得在哪一頁
    let tab_id = Id::new("simple_edit_tab");
    let mut tab: Tab = ctx.data(|d| d.get_temp(tab_id)).unwrap_or_default();
    let before = tab;
    ui.columns(Tab::ALL.len(), |col| {
        for (i, t) in Tab::ALL.into_iter().enumerate() {
            col[i].vertical_centered_justified(|ui| {
                let (fill, text) = selection_colors(ui);
                let on = tab == t;
                let mut label = RichText::new(t.label()).strong();
                if on {
                    label = label.color(text);
                }
                let mut button = Button::new(label).min_size(vec2(0., 32.));
                if on {
                    button = button.fill(fill);
                }
                if ui.add(button).clicked() {
                    tab = t;
                }
            });
        }
    });
    if tab != before {
        // 拉框、拉四個角到一半換頁就取消
        if state.edit_state.simple.busy() {
            cancel_modes(state);
            *image_changed = true;
        }
        ctx.data_mut(|d| d.insert_temp(tab_id, tab));
    }
    // 只在畫圖頁啟用畫筆。所有頁面都保持底圖置中。
    // （沒有工具時標註那邊會收掉打到一半的字和選取）
    if tab != Tab::Draw {
        state.edit_state.annotate.tool = None;
    }
    state.edit_state.simple.show_grid = false;

    let scroll = egui::ScrollArea::vertical();
    let from_top = ctx.data_mut(|data| data.remove_temp::<bool>(Id::new("quick_crop_top"))).unwrap_or(false);
    let scroll = if from_top || tab != before { scroll.vertical_scroll_offset(0.) } else { scroll };
    scroll.scroll_source(egui::containers::scroll_area::ScrollSource::ALL)
        .show(ui, |ui| {
            ui.vertical_centered_justified(|ui| {
                match tab {
                    Tab::Adjust => adjust::adjust_section(ui, state, image_changed, pixels_changed),
                    Tab::Looks => adjust::looks_section(ui, state, pixels_changed),
                    Tab::Draw => {
                        section(ui, "畫圖");
                        if crate::ui::annotate::simple_panel_ui(
                            ui,
                            &mut state.edit_state.image_op_stack,
                            &mut state.edit_state.annotate,
                        ) {
                            *image_changed = true;
                        }
                    }
                    Tab::Transform => {
                        crop_section(ui, state, image_changed);
                        transform_section(ui, state, image_changed);
                        geometry::straighten_section(ui, state, image_changed);
                        geometry::perspective_section(ui, state, image_changed);
                        resize_section(ui, state, original, image_changed);
                    }
                }
                ui.add_space(8.);
                ui.separator();
                if ui
                    .button("全部還原")
                    .on_hover_text("拿掉所有編輯，回到原本的圖（檔案沒有存過就不會變）")
                    .clicked()
                {
                    state.edit_state = Default::default();
                    state.reset_image = true;
                    *image_changed = true;
                    *pixels_changed = true;
                }
                if jump_save {
                    ui.scroll_to_cursor(Some(Align::TOP));
                }
                save_section(ui, state, &ctx);
            });
        });

    if state.edit_state.simple.perspective.is_some() {
        geometry::perspective_canvas(
            &ctx,
            &mut state.edit_state.simple,
            &state.image_geometry,
            state.pointer_over_ui || state.window_was_open,
            &mut state.edit_state.block_panning,
        );
    }
    if state.edit_state.simple.show_grid {
        geometry::grid_canvas(&ctx, &state.image_geometry);
    }
}

fn crop_section(ui: &mut Ui, state: &mut OculanteState, image_changed: &mut bool) {
    section(ui, "裁切");
    let cropping = state.edit_state.simple.cropping;
    let has_crop = state
        .edit_state
        .image_op_stack
        .iter()
        .any(|item| matches!(item.operation, ImageOperation::Crop(m) if m != [0, 0, 0, 0]));

    ui.horizontal(|ui| {
        ui.label("比例");
        let simple = &mut state.edit_state.simple;
        let before = (simple.aspect, simple.portrait);
        egui::ComboBox::from_id_salt("simple_crop_aspect")
            .selected_text(simple.aspect.label())
            .show_ui(ui, |ui| {
                for aspect in CropAspect::ALL {
                    ui.selectable_value(&mut simple.aspect, aspect, aspect.label());
                }
            });
        if matches!(simple.aspect, CropAspect::FourThree | CropAspect::SixteenNine) {
            ui.selectable_value(&mut simple.portrait, false, "橫");
            ui.selectable_value(&mut simple.portrait, true, "直");
        }
        if before != (simple.aspect, simple.portrait) && simple.cropping {
            let dims = state.image_geometry.dimensions;
            fit_to_aspect(simple, (dims.0 as f32, dims.1 as f32));
        }
    });

    if !cropping {
        let text = if has_crop { "重新調整裁切框" } else { "拉框裁切" };
        if ui
            .add_enabled(
                state.edit_state.simple.perspective.is_none(),
                Button::new(text),
            )
            .on_hover_text("在圖上按住滑鼠拖曳，框出要留下的範圍")
            .on_disabled_hover_text("先套用或取消梯形校正")
            .clicked()
        {
            start_crop(state);
            *image_changed = true;
        }
        if has_crop && ui.button("取消裁切").clicked() {
            state
                .edit_state
                .image_op_stack
                .retain(|item| !matches!(item.operation, ImageOperation::Crop(_)));
            state.reset_image = true;
            *image_changed = true;
        }
    } else {
        let text = if state.edit_state.simple.crop.is_some() {
            "拖曳框的角或邊調整，拖框內移動，框外重拉"
        } else {
            "在圖上按住滑鼠拖曳，框出要留下的範圍"
        };
        ui.label(RichText::new(text).small());
        ui.columns(2, |col| {
            let ready = state.edit_state.simple.crop.is_some();
            if col[0]
                .add_enabled(ready, Button::new("套用裁切"))
                .clicked()
            {
                finish_crop(state, true);
                *image_changed = true;
            }
            if col[1].button("取消").clicked() {
                finish_crop(state, false);
                *image_changed = true;
            }
        });
    }
}

fn transform_section(ui: &mut Ui, state: &mut OculanteState, image_changed: &mut bool) {
    section(ui, "轉向與翻轉");
    let edit = &mut state.edit_state;
    ui.columns(2, |col| {
        if col[0].button("向左轉").clicked() {
            rotate(&mut edit.image_op_stack, &mut edit.simple, false);
            *image_changed = true;
            state.reset_image = true;
        }
        if col[1].button("向右轉").clicked() {
            rotate(&mut edit.image_op_stack, &mut edit.simple, true);
            *image_changed = true;
            state.reset_image = true;
        }
    });
    ui.columns(2, |col| {
        if col[0].button("左右翻轉").clicked() {
            flip(&mut edit.image_op_stack, &mut edit.simple, true);
            *image_changed = true;
        }
        if col[1].button("上下翻轉").clicked() {
            flip(&mut edit.image_op_stack, &mut edit.simple, false);
            *image_changed = true;
        }
    });
    edit.simple.changed = false;
}

fn resize_section(
    ui: &mut Ui,
    state: &mut OculanteState,
    original: (u32, u32),
    image_changed: &mut bool,
) {
    section(ui, "大小");
    let stack = &mut state.edit_state.image_op_stack;
    let mut percent = resize_percent(stack, original);
    let r = ui.add(
        Slider::new(&mut percent, 5..=200)
            .suffix(" %")
            .text("縮放"),
    );
    ui.horizontal(|ui| {
        for p in [25, 50, 75, 100] {
            if ui.selectable_label(percent == p, format!("{p}%")).clicked() {
                percent = p;
                set_resize_percent(stack, original, p);
                *image_changed = true;
            }
        }
    });
    if r.changed() {
        set_resize_percent(stack, original, percent);
        *image_changed = true;
    }
    let base = size_before_resize(stack, original);
    let scale = percent as f32 / 100.;
    ui.label(
        RichText::new(format!(
            "存檔大小：{} × {} 像素",
            ((base.0 as f32 * scale).round() as u32).max(1),
            ((base.1 as f32 * scale).round() as u32).max(1)
        ))
        .small(),
    );
}

/// 現在為什麼不能存，可以存時是空字串。拉框中、圖還在載入、畫面上的圖不是
/// 目前這個檔案的（新圖還沒到）、進階面板暫時關掉所有編輯時都不能存。
pub fn save_blocker(state: &OculanteState) -> &'static str {
    if state.edit_state.simple.cropping {
        "先按「套用裁切」或「取消」再存檔"
    } else if state.edit_state.simple.perspective.is_some() {
        "先按梯形校正的「套用」或「取消」再存檔"
    } else if !state.is_loaded || !image_is_current(state) {
        "圖還在載入"
    } else if state.edit_state.skip_processing {
        "舊編輯檔暫停了處理，請先還原編輯"
    } else {
        ""
    }
}

/// 畫面上的圖是不是目前選的那個。看那一格自己的來源：讀檔來的圖要跟目前路徑一樣
/// （換圖時舊圖還在畫面上就不算）；網路、剪貼簿送來的圖沒有檔案，畫面上的就是要存的。
/// 不看 network_mode：監聽中也可以開本機檔。
fn image_is_current(state: &OculanteState) -> bool {
    state.shown_path.is_none() || state.shown_path == state.current_path
}

/// 真正的檔案：畫面上的圖是從它讀來的，可以覆蓋存檔、拿它的 EXIF、無損存 JPEG。
/// 網路、剪貼簿的圖沒有檔案（網路模式的路徑只是 "network port …" 標籤）。
pub fn image_file(state: &OculanteState) -> Option<PathBuf> {
    state
        .shown_path
        .clone()
        .filter(|p| state.current_path.as_ref() == Some(p))
}

fn save_section(ui: &mut Ui, state: &mut OculanteState, ctx: &egui::Context) {
    section(ui, "存檔");
    ui.label(RichText::new("覆蓋原檔前會先請你確認。另存新檔可保留目前的檔案。").small().weak());
    let plan = lossless_plan(state);
    // 進階面板對 JPEG 會自動放一個沒裁東西的裁切，不算編輯
    let has_edits = state.edit_state.image_op_stack.iter().any(|item| {
        item.active && !matches!(item.operation, ImageOperation::Crop([0, 0, 0, 0]))
    }) || state.edit_state.pixel_op_stack.iter().any(|item| item.active)
        || state.edit_state.paint_strokes.iter().any(|s| !s.is_empty());
    let cropping = state.edit_state.simple.cropping;
    let not_ready = save_blocker(state);
    let ready = not_ready.is_empty();
    if !ready {
        ui.label(RichText::new(not_ready).small());
    }

    let encoders = state.volatile_settings.encoding_options.clone();
    if let Some(p) = image_file(state) {
        let jpeg_lossless = plan.is_some() && is_jpeg(&p);
        if has_edits && !cropping {
            let note = if jpeg_lossless {
                "這次只有轉向、翻轉、裁切，JPEG 不重新壓縮，畫質不變。JPEG 是 8～16 像素一格存的：寬高不是格子的倍數時，轉向或翻轉後右邊或下面最多少掉 15 像素；裁切的左上角會對齊格子，多留幾個像素。"
            } else if is_jpeg(&p) {
                "JPEG 會重新壓縮一次。"
            } else {
                ""
            };
            if !note.is_empty() {
                ui.label(RichText::new(note).small());
            }
        }

        // 跟進階面板用同一個提問，開著時快速鍵不會換圖
        let modal = Modal::new(window_id::OVERWRITE, ctx);
        // 按下存檔時是哪個檔案：確認前換了圖或還在載入，就不存，免得拿舊圖蓋新檔
        let asked_id = Id::new("simple_overwrite_path");
        // 按的是「存檔並複製」
        let copy_id = Id::new("simple_overwrite_copy");
        let store = crate::originals::store_dir();
        let question = if state.animated {
            format!("{}拍攝日期等 EXIF 資料和檔案修改時間會保留。", overwrite_question(true))
        } else {
            "要覆蓋原檔嗎？拍攝日期等 EXIF 資料和檔案修改時間會保留；第一次存檔前會先留一份原圖，之後可以「復原成原圖」。".to_string()
        };
        modal.show(question, |_| {
            let asked = ctx.data(|d| d.get_temp::<PathBuf>(asked_id));
            if asked.as_ref() != Some(&p) || !save_blocker(state).is_empty() {
                state.send_message_err("圖已經換了，沒有存檔");
                return;
            }
            // 先留原圖，留不了就不蓋掉原檔
            let kept = store
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("找不到放原圖的資料夾"))
                .and_then(|dir| crate::originals::keep_original(dir, &p));
            if let Err(e) = kept {
                state.send_message_err(&format!("{e:#}，這次沒有存檔，請改用「另存新檔」"));
                return;
            }
            let copy = ctx.data(|d| d.get_temp::<bool>(copy_id)).unwrap_or(false);
            let result = save_edited(
                &state.edit_state.result_pixel_op,
                Some(&p),
                &p,
                plan.as_ref(),
                &encoders,
            );
            match result {
                Ok(mut message) => {
                    if copy {
                        // JPEG 無損存檔的裁切會對齊 8 或 16 像素，存出來的可能比預覽小一點：
                        // 複製真的存下去的那張
                        let saved = plan
                            .as_ref()
                            .and_then(|_| image::open(&p).ok());
                        let image = saved.as_ref().unwrap_or(&state.edit_state.result_pixel_op);
                        match crate::utils::clipboard_set_image(image) {
                            Ok(()) => message.push_str("，也複製到剪貼簿了"),
                            Err(e) => message.push_str(&format!("，但沒能複製到剪貼簿：{e}")),
                        }
                    }
                    state.send_message_info(&message);
                    // 檔案變了，重新讀進來，編輯清空。存過的 .oculante 編輯已經在檔案裡了，
                    // 重新讀的時候不要再套一次
                    state.edit_state = Default::default();
                    state.skip_saved_edits = Some(p.clone());
                    state.reload();
                }
                Err(e) => state.send_message_err(&format!("存檔失敗：{e}")),
            }
        });

        // 復原成原圖
        let restore_modal = Modal::new(window_id::RESTORE, ctx);
        restore_modal.show(
            "把這張換回第一次存檔前的原圖嗎？現在的檔案會被換掉，原圖的修改時間也會放回去。",
            |_| {
                let asked = ctx.data(|d| d.get_temp::<PathBuf>(asked_id));
                if asked.as_ref() != Some(&p) || !save_blocker(state).is_empty() {
                    state.send_message_err("圖已經換了，沒有復原");
                    return;
                }
                let restored = store
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("找不到放原圖的資料夾"))
                    .and_then(|dir| crate::originals::restore(dir, &p));
                match restored {
                    Ok(()) => {
                        state.send_message_info("已復原成原圖");
                        state.edit_state = Default::default();
                        state.skip_saved_edits = Some(p.clone());
                        state.reload();
                    }
                    Err(e) => state.send_message_err(&format!("復原失敗：{e:#}")),
                }
            },
        );

        let writable = FileEncoder::for_path(&p, &encoders).is_some() || jpeg_lossless;
        let format = p
            .extension()
            .map(|e| e.to_string_lossy().to_uppercase())
            .unwrap_or_default();
        let why_not = if !writable {
            format!("沒辦法寫入 {format} 檔，請用「另存新檔」")
        } else if !ready {
            not_ready.to_string()
        } else {
            "還沒有編輯".to_string()
        };
        let can_save = writable && has_edits && ready;
        let mut save = None;
        if ui
            .add_enabled(can_save, Button::new("存檔（覆蓋原檔）"))
            .on_disabled_hover_text(&why_not)
            .clicked()
        {
            save = Some(false);
        }
        if ui
            .add_enabled(can_save, Button::new("存檔並複製"))
            .on_hover_text("存好後把圖放進剪貼簿，可以直接貼到 LINE、Discord")
            .on_disabled_hover_text(&why_not)
            .clicked()
        {
            save = Some(true);
        }
        if let Some(copy) = save {
            ctx.data_mut(|d| {
                d.insert_temp(asked_id, p.clone());
                d.insert_temp(copy_id, copy);
            });
            modal.open();
        }

        // 有原圖備份才出現
        let has_backup = match &state.edit_state.simple.backup {
            Some((path, has)) if *path == p => *has,
            _ => {
                let has = store
                    .as_deref()
                    .is_some_and(|dir| crate::originals::has_backup(dir, &p));
                state.edit_state.simple.backup = Some((p.clone(), has));
                has
            }
        };
        if has_backup
            && ui
                .add_enabled(ready, Button::new("復原成原圖"))
                .on_hover_text("換回第一次用「存檔」覆蓋之前的原圖")
                .on_disabled_hover_text(not_ready)
                .clicked()
        {
            ctx.data_mut(|d| d.insert_temp(asked_id, p.clone()));
            restore_modal.open();
        }
    }

    let save_as = ui
        .add_enabled(ready, Button::new("另存新檔…"))
        .on_disabled_hover_text(not_ready)
        .clicked();

    // 系統的存檔視窗
    #[cfg(feature = "file_open")]
    if save_as {
        let image = state.edit_state.result_pixel_op.clone();
        let source = image_file(state);
        let formats = encoders.iter().map(|e| e.ext()).collect::<Vec<_>>();
        let formats = formats.iter().map(|e| e.as_str()).collect::<Vec<_>>();
        let (start, name) = crate::filebrowser::save_as_start(
            source.as_deref(),
            &state.volatile_settings.last_open_directory,
            &formats,
        );
        let sender = state.message_channel.0.clone();
        std::thread::spawn(move || {
            if let Some(dest) = rfd::FileDialog::new()
                .set_directory(start)
                .set_file_name(name)
                .save_file()
            {
                let message =
                    match save_edited(&image, source.as_deref(), &dest, plan.as_ref(), &encoders) {
                        Ok(m) => Message::info(&m),
                        Err(e) => Message::err(&format!("存檔失敗：{e}")),
                    };
                _ = sender.send(message);
                crate::utils::request_repaint();
            }
        });
    }

    // Oculante 自己的存檔視窗
    #[cfg(not(feature = "file_open"))]
    if save_as {
        let formats = encoders.iter().map(|e| e.ext()).collect::<Vec<_>>();
        let formats = formats.iter().map(|e| e.as_str()).collect::<Vec<_>>();
        filebrowser::prepare_save_as(
            &ctx,
            image_file(state).as_deref(),
            &state.volatile_settings.last_open_directory,
            &formats,
        );
        open_popup(ctx, Id::new(window_id::SAVE));
    }

    #[cfg(not(feature = "file_open"))]
    if is_popup_open(ctx, Id::new(window_id::SAVE)) {
        let keys = encoders.iter().map(|e| e.ext()).collect::<Vec<_>>();
        let key_slice = keys.iter().map(|k| k.as_str()).collect::<Vec<_>>();
        let sender = state.message_channel.0.clone();
        let image = &state.edit_state.result_pixel_op;
        let source = image_file(state);
        filebrowser::browse_modal(
            true,
            key_slice.as_slice(),
            &mut state.volatile_settings,
            |dest: &PathBuf| {
                let message =
                    match save_edited(image, source.as_deref(), dest, plan.as_ref(), &encoders) {
                        Ok(m) => Message::info(&m),
                        Err(e) => Message::err(&format!("存檔失敗：{e}")),
                    };
                _ = sender.send(message);
            },
            ctx,
            Id::new(window_id::SAVE),
        );
    }
}

// ===== 拉框裁切 =====

/// 先關掉 `which` 的運算，記下原本開著沒有，`resume` 照原樣放回去
fn pause(edit: &mut crate::image_editing::EditState, which: impl Fn(&ImageOperation) -> bool) {
    edit.simple.paused.clear();
    for item in edit.image_op_stack.iter_mut() {
        if which(&item.operation) {
            edit.simple.paused.push((item.id, item.active));
            item.active = false;
        }
    }
}

fn resume(edit: &mut crate::image_editing::EditState) {
    for (id, active) in edit.simple.paused.drain(..) {
        if let Some(item) = edit.image_op_stack.iter_mut().find(|item| item.id == id) {
            item.active = active;
        }
    }
}

/// 開始拉框：已經有裁切就從那個框開始，先把裁切和調大小關掉，看得到整張圖
pub fn start_crop(state: &mut OculanteState) {
    let edit = &mut state.edit_state;
    edit.simple.crop = edit
        .image_op_stack
        .iter()
        .find_map(|item| match item.operation {
            ImageOperation::Crop(m) if item.active && m != [0, 0, 0, 0] => {
                Some(m.map(|v| v as f32 / 10000.))
            }
            _ => None,
        });
    edit.simple.drag = None;
    pause(edit, |op| {
        matches!(op, ImageOperation::Crop(_) | ImageOperation::Resize { .. })
    });
    edit.simple.cropping = true;
    // 整張圖放進視窗
    state.reset_image = true;
}

/// 結束拉框。`apply` 把框存成裁切，否則照原樣。
pub fn finish_crop(state: &mut OculanteState, apply: bool) {
    let original = state
        .current_image
        .as_ref()
        .map(|img| (img.width(), img.height()))
        .unwrap_or_default();
    let edit = &mut state.edit_state;
    resume(edit);
    let simple = &mut edit.simple;
    simple.cropping = false;
    simple.drag = None;
    let crop = simple.crop.take();
    edit.block_panning = false;
    state.reset_image = true;
    if !apply {
        return;
    }
    let Some(crop) = crop else {
        return;
    };
    // 調大小照原本的百分比
    let percent = resize_percent(&edit.image_op_stack, original);
    let margins = crop_margins(crop);
    match find(&edit.image_op_stack, |op| matches!(op, ImageOperation::Crop(_))) {
        Some(i) => {
            edit.image_op_stack[i].operation = ImageOperation::Crop(margins);
            edit.image_op_stack[i].active = true;
        }
        None => insert_ordered(&mut edit.image_op_stack, ImageOperation::Crop(margins)),
    }
    if percent != 100 {
        set_resize_percent(&mut edit.image_op_stack, original, percent);
    }
}

/// 框存成裁切時的四邊，萬分之一為單位
fn crop_margins(m: [f32; 4]) -> [u32; 4] {
    m.map(|v| (v.clamp(0., 1.) * 10000.).round() as u32)
}

/// 框套用後實際裁出來的像素大小，和裁切本身用同一個算法，框上標的數字才會和存出來的一樣
fn crop_pixel_size(m: [f32; 4], dims: (u32, u32)) -> (u32, u32) {
    let window = cropped_range(&crop_margins(m), &dims);
    (window[2], window[3])
}

/// 框的四邊，0 到 1：左、上、右、下
fn crop_rect(m: [f32; 4]) -> Rect {
    Rect::from_min_max(pos2(m[0], m[1]), pos2(1. - m[2], 1. - m[3]))
}

fn rect_margins(r: Rect) -> [f32; 4] {
    [r.min.x, r.min.y, 1. - r.max.x, 1. - r.max.y]
}

/// 照比例改框，中心不動，放不下就縮小。`dims` 是圖的像素大小。
fn fit_to_aspect(simple: &mut SimpleEdit, dims: (f32, f32)) {
    let Some(ratio) = simple.aspect.ratio(dims, simple.portrait) else {
        return;
    };
    if dims.0 <= 0. || dims.1 <= 0. {
        return;
    }
    let rect = simple
        .crop
        .map(crop_rect)
        .unwrap_or(Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)));
    // 換成像素算比例
    let (w, h) = (rect.width() * dims.0, rect.height() * dims.1);
    let (mut nw, mut nh) = if w / h > ratio {
        (h * ratio, h)
    } else {
        (w, w / ratio)
    };
    // 新框是整張圖時，直接用整張圖裡最大的
    if simple.crop.is_none() {
        let (fw, fh) = if dims.0 / dims.1 > ratio {
            (dims.1 * ratio, dims.1)
        } else {
            (dims.0, dims.0 / ratio)
        };
        nw = fw;
        nh = fh;
    }
    let center = rect.center();
    let half = vec2(nw / dims.0 / 2., nh / dims.1 / 2.);
    let mut new = Rect::from_center_size(center, half * 2.);
    // 推回圖裡面
    new = new.translate(vec2(
        (-new.min.x).max(0.) - (new.max.x - 1.).max(0.),
        (-new.min.y).max(0.) - (new.max.y - 1.).max(0.),
    ));
    simple.crop = Some(rect_margins(new));
}

/// 從 `anchor` 拉到 `p` 的框，照比例，不超出圖。都是 0 到 1。
pub fn drag_rect(anchor: Pos2, p: Pos2, ratio: Option<f32>, dims: (f32, f32)) -> Rect {
    let p = pos2(p.x.clamp(0., 1.), p.y.clamp(0., 1.));
    let Some(ratio) = ratio else {
        return Rect::from_two_pos(anchor, p);
    };
    // 像素
    let dx = (p.x - anchor.x) * dims.0;
    let dy = (p.y - anchor.y) * dims.1;
    let mut w = dx.abs().max(dy.abs() * ratio);
    let mut h = w / ratio;
    // 往拉的方向最多到圖邊
    let room_x = if dx >= 0. { (1. - anchor.x) * dims.0 } else { anchor.x * dims.0 };
    let room_y = if dy >= 0. { (1. - anchor.y) * dims.1 } else { anchor.y * dims.1 };
    if w > room_x {
        w = room_x;
        h = w / ratio;
    }
    if h > room_y {
        h = room_y;
        w = h * ratio;
    }
    let end = pos2(
        anchor.x + w / dims.0 * dx.signum(),
        anchor.y + h / dims.1 * if dy == 0. { 1. } else { dy.signum() },
    );
    Rect::from_two_pos(anchor, end)
}

const HANDLE_REACH: f32 = 10.;

/// 滑鼠在框的哪裡：角、邊、裡面，都不是就沒有
fn hit(rect_screen: Rect, pos: Pos2) -> Option<CropDrag> {
    let corners = [
        rect_screen.left_top(),
        rect_screen.right_top(),
        rect_screen.right_bottom(),
        rect_screen.left_bottom(),
    ];
    if let Some(i) = corners.iter().position(|c| c.distance(pos) < HANDLE_REACH) {
        return Some(CropDrag::Corner(i));
    }
    let within_x = pos.x > rect_screen.left() && pos.x < rect_screen.right();
    let within_y = pos.y > rect_screen.top() && pos.y < rect_screen.bottom();
    if within_x && (pos.y - rect_screen.top()).abs() < HANDLE_REACH {
        return Some(CropDrag::Edge(0));
    }
    if within_y && (pos.x - rect_screen.right()).abs() < HANDLE_REACH {
        return Some(CropDrag::Edge(1));
    }
    if within_x && (pos.y - rect_screen.bottom()).abs() < HANDLE_REACH {
        return Some(CropDrag::Edge(2));
    }
    if within_y && (pos.x - rect_screen.left()).abs() < HANDLE_REACH {
        return Some(CropDrag::Edge(3));
    }
    rect_screen
        .contains(pos)
        .then_some(CropDrag::Move(Vec2::ZERO))
}

/// 圖上的拉框：滑鼠和畫出來的框。座標用圖的 0 到 1，跟著縮放和平移換算。
pub(crate) fn crop_canvas(
    ctx: &egui::Context,
    simple: &mut SimpleEdit,
    geo: &ImageGeometry,
    pointer_over_ui: bool,
    block_panning: &mut bool,
) {
    let dims = (geo.dimensions.0 as f32, geo.dimensions.1 as f32);
    if dims.0 <= 0. || dims.1 <= 0. || geo.scale <= 0. {
        return;
    }
    let origin = pos2(geo.offset.x, geo.offset.y);
    let size = vec2(dims.0 * geo.scale, dims.1 * geo.scale);
    let to_screen = |p: Pos2| origin + vec2(p.x * size.x, p.y * size.y);
    let to_image = |p: Pos2| pos2((p.x - origin.x) / size.x, (p.y - origin.y) / size.y);
    let ratio = simple.aspect.ratio(dims, simple.portrait);

    // Process the actual event coordinates. A complete gesture can arrive in one frame.
    use egui::{Event, PointerButton as PB};
    let canvas = crate::image_editing::canvas_rect(ctx);
    let blocked = |pos: Pos2| pointer_over_ui || !canvas.contains(pos)
        || ctx.layer_id_at(pos).is_some_and(|l| l.order != egui::Order::Background);
    let (events, down, hover) = ctx.input(|i| (
        i.events.iter().filter(|e| matches!(e, Event::PointerButton { button: PB::Primary, .. }
            | Event::PointerMoved(_) | Event::PointerGone | Event::WindowFocused(false)))
            .cloned().collect::<Vec<_>>(),
        i.pointer.primary_down(), i.pointer.hover_pos(),
    ));
    *block_panning = true;
    let screen_rect = |simple: &SimpleEdit| simple.crop.map(crop_rect)
        .map(|r| Rect::from_min_max(to_screen(r.min), to_screen(r.max)));
    let finish = |simple: &mut SimpleEdit| {
        if simple.drag.take().is_some() && let Some(r) = simple.crop.map(crop_rect)
            && (r.width() * size.x < 4. || r.height() * size.y < 4.)
        {
            simple.crop = None;
        }
    };
    for ev in events {
        if let Event::PointerButton { pos, button: PB::Primary, pressed: true, .. } = ev {
            if simple.drag.is_some() || blocked(pos) { continue; }
            let rect_screen = screen_rect(simple);
            let p = to_image(pos);
            simple.drag = match rect_screen.and_then(|r| hit(r, pos)) {
                Some(CropDrag::Move(_)) => {
                    let r = crop_rect(simple.crop.unwrap_or_default());
                    Some(CropDrag::Move(p - r.min))
                }
                Some(other) => Some(other),
                None if p.x >= -0.02 && p.x <= 1.02 && p.y >= -0.02 && p.y <= 1.02 => {
                    Some(CropDrag::New(pos2(p.x.clamp(0., 1.), p.y.clamp(0., 1.))))
                }
                None => None,
            };
            continue;
        }
        if matches!(ev, Event::PointerGone | Event::WindowFocused(false)) {
            finish(simple);
            continue;
        }
        let (pos, release) = match ev {
            Event::PointerMoved(pos) => (pos, false),
            Event::PointerButton { pos, button: PB::Primary, pressed: false, .. } => (pos, true),
            _ => continue,
        };
        if let Some(drag) = simple.drag {
            let p = to_image(pos);
            let current = simple.crop.map(crop_rect);
            let new = match drag {
                // 按一下沒拖不算，原本的框留著
                CropDrag::New(anchor) if (to_screen(anchor) - pos).length() < 4. => None,
                CropDrag::New(anchor) => Some(drag_rect(anchor, p, ratio, dims)),
                CropDrag::Corner(i) => current.map(|r| {
                    let opposite = [r.right_bottom(), r.left_bottom(), r.left_top(), r.right_top()][i];
                    drag_rect(opposite, p, ratio, dims)
                }),
                CropDrag::Edge(i) => current.map(|r| drag_edge(r, i, p, ratio, dims)),
                CropDrag::Move(grab) => current.map(|r| {
                    let size = r.size();
                    let min = pos2(
                        (p.x - grab.x).clamp(0., 1. - size.x),
                        (p.y - grab.y).clamp(0., 1. - size.y),
                    );
                    Rect::from_min_size(min, size)
                }),
            };
            if let Some(new) = new {
                simple.crop = Some(rect_margins(new));
            }
            ctx.request_repaint();
        }
        if release { finish(simple); }
    }
    if !down { finish(simple); }
    if let Some(pos) = hover {
        if !blocked(pos) {
            let rect_screen = screen_rect(simple);
            let icon = match simple.drag.or_else(|| rect_screen.and_then(|r| hit(r, pos))) {
                Some(CropDrag::Corner(0 | 2)) => CursorIcon::ResizeNwSe,
                Some(CropDrag::Corner(_)) => CursorIcon::ResizeNeSw,
                Some(CropDrag::Edge(0 | 2)) => CursorIcon::ResizeVertical,
                Some(CropDrag::Edge(_)) => CursorIcon::ResizeHorizontal,
                Some(CropDrag::Move(_)) => CursorIcon::Move,
                _ => CursorIcon::Crosshair,
            };
            ctx.set_cursor_icon(icon);
        }
    }

    // 畫：框外變暗、框線、三等分線、角的把手、大小
    let painter = ctx
        .layer_painter(egui::LayerId::new(egui::Order::Middle, Id::new("simple_crop")))
        .with_clip_rect(crate::image_editing::canvas_rect(ctx));
    let image_screen = Rect::from_min_size(origin, size);
    let shade = opacity(BLACK, Opacity::Half);
    let Some(r) = simple.crop.map(crop_rect) else {
        painter.rect_filled(image_screen, 0., opacity(BLACK, Opacity::Light));
        painter.text(
            image_screen.center(),
            Align2::CENTER_CENTER,
            "按住滑鼠拖曳，框出要留下的範圍",
            FontId::proportional(16.),
            WHITE,
        );
        return;
    };
    let r = Rect::from_min_max(to_screen(r.min), to_screen(r.max));
    for part in [
        Rect::from_min_max(image_screen.min, pos2(image_screen.max.x, r.min.y)),
        Rect::from_min_max(pos2(image_screen.min.x, r.max.y), image_screen.max),
        Rect::from_min_max(pos2(image_screen.min.x, r.min.y), pos2(r.min.x, r.max.y)),
        Rect::from_min_max(pos2(r.max.x, r.min.y), pos2(image_screen.max.x, r.max.y)),
    ] {
        if part.is_positive() {
            painter.rect_filled(part, 0., shade);
        }
    }
    let thirds = Stroke::new(1., opacity(WHITE, Opacity::Light));
    for t in [1. / 3., 2. / 3.] {
        let x = r.min.x + r.width() * t;
        let y = r.min.y + r.height() * t;
        painter.line_segment([pos2(x, r.min.y), pos2(x, r.max.y)], thirds);
        painter.line_segment([pos2(r.min.x, y), pos2(r.max.x, y)], thirds);
    }
    painter.rect_stroke(r, 0., Stroke::new(3., opacity(BLACK, Opacity::Half)), StrokeKind::Outside);
    painter.rect_stroke(r, 0., Stroke::new(1.5, WHITE), StrokeKind::Middle);
    for c in [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()] {
        let handle = Rect::from_center_size(c, vec2(10., 10.));
        painter.rect_filled(handle, 1., WHITE);
        painter.rect_stroke(handle, 1., Stroke::new(1., BLACK), StrokeKind::Outside);
    }
    let px = simple
        .crop
        .map(|m| crop_pixel_size(m, geo.dimensions))
        .unwrap_or_default();
    let label_pos = pos2(r.min.x + 4., (r.min.y - 4.).max(image_screen.min.y + 16.));
    let galley = painter.layout_no_wrap(
        format!("{} × {}", px.0, px.1),
        FontId::proportional(13.),
        WHITE,
    );
    let bg = Rect::from_min_size(label_pos - vec2(0., galley.size().y), galley.size()).expand(3.);
    painter.rect_filled(bg, 3., opacity(BLACK, Opacity::Strong));
    painter.galley(bg.min + vec2(3., 3.), galley, WHITE);
}

/// 拖一條邊。照比例時另一個方向從中間跟著變。
fn drag_edge(r: Rect, edge: usize, p: Pos2, ratio: Option<f32>, dims: (f32, f32)) -> Rect {
    let p = pos2(p.x.clamp(0., 1.), p.y.clamp(0., 1.));
    let mut n = r;
    let min_size = 0.005;
    match edge {
        0 => n.min.y = p.y.min(r.max.y - min_size),
        1 => n.max.x = p.x.max(r.min.x + min_size),
        2 => n.max.y = p.y.max(r.min.y + min_size),
        _ => n.min.x = p.x.min(r.max.x - min_size),
    }
    let Some(ratio) = ratio else {
        return n;
    };
    let center = n.center();
    if edge % 2 == 0 {
        // 高變了，寬跟著
        let mut h = n.height() * dims.1;
        let mut w = h * ratio;
        if w > dims.0 {
            w = dims.0;
            h = w / ratio;
        }
        let half_w = w / dims.0 / 2.;
        let cx = center.x.clamp(half_w, 1. - half_w);
        let (top, bottom) = if edge == 0 {
            (n.max.y - h / dims.1, n.max.y)
        } else {
            (n.min.y, n.min.y + h / dims.1)
        };
        Rect::from_min_max(pos2(cx - half_w, top), pos2(cx + half_w, bottom))
    } else {
        let mut w = n.width() * dims.0;
        let mut h = w / ratio;
        if h > dims.1 {
            h = dims.1;
            w = h * ratio;
        }
        let half_h = h / dims.1 / 2.;
        let cy = center.y.clamp(half_h, 1. - half_h);
        let (left, right) = if edge == 3 {
            (n.max.x - w / dims.0, n.max.x)
        } else {
            (n.min.x, n.min.x + w / dims.0)
        };
        Rect::from_min_max(pos2(left, cy - half_h), pos2(right, cy + half_h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack_of(ops: &[ImageOperation]) -> Vec<ImgOpItem> {
        ops.iter().cloned().map(ImgOpItem::new).collect()
    }

    fn ops(stack: &[ImgOpItem]) -> Vec<ImageOperation> {
        stack.iter().map(|i| i.operation.clone()).collect()
    }

    /// 框上標的大小和套用後裁出來的一樣：410×548 那種框以前標 410、存出 409
    #[test]
    fn the_box_label_matches_the_cut() {
        let dims = (750u32, 1000u32);
        let input = image::DynamicImage::new_rgba8(dims.0, dims.1);
        // 實測那次的框，和幾個邊界落在半像素上的框
        let boxes: [[f32; 4]; 4] = [
            [0.18533, 0.13512, 0.26801, 0.31688],
            [0.1, 0.1, 0.1, 0.1],
            [0.00067, 0.00049, 0.33361, 0.50051],
            [0.0, 0.0, 0.0, 0.0],
        ];
        for m in boxes {
            let label = crop_pixel_size(m, dims);
            let mut img = input.clone();
            ImageOperation::Crop(crop_margins(m))
                .process_image(&mut img)
                .unwrap();
            assert_eq!(label, (img.width(), img.height()), "框 {m:?}");
        }
    }

    /// 轉四次右轉回到原樣，裁切框也回到原位
    #[test]
    fn four_right_turns_are_none() {
        let mut stack = stack_of(&[ImageOperation::Crop([1000, 2000, 3000, 500])]);
        let mut simple = SimpleEdit::default();
        for _ in 0..4 {
            rotate(&mut stack, &mut simple, true);
        }
        assert_eq!(ops(&stack), vec![ImageOperation::Crop([1000, 2000, 3000, 500])]);
    }

    /// 右轉一次：轉向排在裁切前面，裁切框的左邊變上面
    #[test]
    fn a_right_turn_goes_before_the_crop() {
        let mut stack = stack_of(&[ImageOperation::Crop([1000, 2000, 3000, 500])]);
        let mut simple = SimpleEdit::default();
        rotate(&mut stack, &mut simple, true);
        assert_eq!(
            ops(&stack),
            vec![
                ImageOperation::Rotate(90),
                ImageOperation::Crop([500, 1000, 2000, 3000])
            ]
        );
        rotate(&mut stack, &mut simple, false);
        assert_eq!(ops(&stack), vec![ImageOperation::Crop([1000, 2000, 3000, 500])]);
    }

    /// 翻過的圖，看到的右轉在堆疊裡是左轉
    #[test]
    fn a_turn_after_a_flip_goes_the_other_way() {
        let mut stack = vec![];
        let mut simple = SimpleEdit::default();
        flip(&mut stack, &mut simple, true);
        rotate(&mut stack, &mut simple, true);
        assert_eq!(
            ops(&stack),
            vec![ImageOperation::Rotate(270), ImageOperation::Flip(false)]
        );
    }

    /// 上下翻是左右翻加轉 180 度，兩次就沒了
    #[test]
    fn two_vertical_flips_are_none() {
        let mut stack = vec![];
        let mut simple = SimpleEdit::default();
        flip(&mut stack, &mut simple, false);
        assert_eq!(
            ops(&stack),
            vec![ImageOperation::Rotate(180), ImageOperation::Flip(false)]
        );
        flip(&mut stack, &mut simple, false);
        assert!(stack.is_empty());
    }

    /// 堆疊算出來的圖，跟直接對看到的圖做的一樣
    #[test]
    fn the_stack_shows_what_was_asked_for() {
        use image::{GenericImageView, RgbaImage, imageops};
        let mut img = RgbaImage::new(3, 2);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([x as u8 * 50, y as u8 * 50, 0, 255]);
        }
        // 右轉、左右翻、上下翻、左轉，一步一步做
        let mut expected = img.clone();
        expected = imageops::rotate90(&expected);
        expected = imageops::flip_horizontal(&expected);
        expected = imageops::flip_vertical(&expected);
        expected = imageops::rotate270(&expected);

        let mut stack = vec![];
        let mut simple = SimpleEdit::default();
        rotate(&mut stack, &mut simple, true);
        flip(&mut stack, &mut simple, true);
        flip(&mut stack, &mut simple, false);
        rotate(&mut stack, &mut simple, false);

        let mut result = DynamicImage::ImageRgba8(img);
        for item in &stack {
            item.operation.process_image(&mut result).unwrap();
        }
        assert_eq!(result.dimensions(), expected.dimensions());
        assert_eq!(result.to_rgba8(), expected);
    }

    /// 裁切跟著轉：先裁再轉，跟先轉再用轉過的框裁一樣
    #[test]
    fn the_crop_turns_with_the_image() {
        use image::{GenericImageView, RgbaImage, imageops};
        let mut img = RgbaImage::new(10, 10);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([x as u8 * 20, y as u8 * 20, 0, 255]);
        }
        // 左邊留掉 2 格、上面 1 格
        let mut stack = stack_of(&[ImageOperation::Crop([2000, 1000, 0, 0])]);
        let mut simple = SimpleEdit::default();
        rotate(&mut stack, &mut simple, true);
        let expected = imageops::rotate90(&imageops::crop_imm(&img, 2, 1, 8, 9).to_image());

        let mut result = DynamicImage::ImageRgba8(img);
        for item in &stack {
            item.operation.process_image(&mut result).unwrap();
        }
        assert_eq!(result.dimensions(), expected.dimensions());
        assert_eq!(result.to_rgba8(), expected);
    }

    #[test]
    fn resize_keeps_its_percentage_after_a_crop() {
        let original = (1000, 500);
        let mut stack = vec![];
        set_resize_percent(&mut stack, original, 50);
        assert_eq!(resize_percent(&stack, original), 50);
        assert!(matches!(
            stack[0].operation,
            ImageOperation::Resize {
                dimensions: (500, 250),
                ..
            }
        ));
        set_resize_percent(&mut stack, original, 100);
        assert!(stack.is_empty());
    }

    #[test]
    fn a_square_drag_stays_square_and_inside() {
        let dims = (200., 100.);
        let r = drag_rect(pos2(0.5, 0.5), pos2(1.5, 1.5), Some(1.), dims);
        // 往右下最多 50 像素高，寬也是 50 像素
        assert!((r.width() * dims.0 - r.height() * dims.1).abs() < 0.01, "{r:?}");
        assert!(r.max.x <= 1. && r.max.y <= 1., "{r:?}");
        let free = drag_rect(pos2(0.2, 0.2), pos2(0.1, 0.9), None, dims);
        assert_eq!(free, Rect::from_min_max(pos2(0.1, 0.2), pos2(0.2, 0.9)));
    }

    #[test]
    fn auto_levels_stretches_a_grey_image() {
        let mut bins = [[0u32; 256]; 4];
        for v in 60..=180 {
            bins[0][v] = 100;
        }
        let levels = auto_levels(&crate::tone::Histogram(bins)).unwrap();
        assert!(levels.black >= 60 && levels.black < 70, "{levels:?}");
        assert!(levels.white <= 180 && levels.white > 170, "{levels:?}");
        // 已經從黑到白的不動
        let mut full = [[0u32; 256]; 4];
        for v in 0..=255 {
            full[0][v] = 100;
        }
        assert!(auto_levels(&crate::tone::Histogram(full)).is_none());
    }

    #[test]
    fn only_turns_flips_and_crops_are_lossless() {
        let mut state = OculanteState::default();
        state.edit_state.image_op_stack = stack_of(&[
            ImageOperation::Rotate(90),
            ImageOperation::Flip(false),
            ImageOperation::Crop([100, 0, 0, 100]),
        ]);
        let plan = lossless_plan(&state);
        if cfg!(feature = "turbo") {
            assert_eq!(
                plan,
                Some(LosslessPlan {
                    rotation: 90,
                    flip: true,
                    crop: Some([100, 0, 0, 100])
                })
            );
        } else {
            assert_eq!(plan, None);
        }
        state.edit_state.pixel_op_stack = stack_of(&[ImageOperation::Brightness(10)]);
        assert_eq!(lossless_plan(&state), None);
    }

    fn mean_diff(a: &image::RgbImage, b: &image::RgbImage) -> f64 {
        let sum: u64 = a
            .as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(x, y)| x.abs_diff(*y) as u64)
            .sum();
        sum as f64 / a.as_raw().len() as f64
    }

    /// JPEG 無損裁切用的就是拉好的框：大小、位置、內容都對，修改時間放得回去
    #[cfg(feature = "turbo")]
    #[test]
    fn a_drawn_box_is_cut_losslessly_from_a_jpeg() {
        let source = Path::new("res/tests/moss.jpg");
        let dest = std::env::temp_dir().join("oculante_test_lossless_box.jpg");
        // 框的左、上、右、下邊距，單位萬分之一，跟拉框存進清單的一樣
        let margins = [1000, 2000, 3000, 500];
        let plan = LosslessPlan {
            rotation: 0,
            flip: false,
            crop: Some(margins),
        };
        crate::image_editing::lossless_jpeg_save(source, &dest, &plan).unwrap();
        let time = modified_time(source);
        restore_modified_time(&dest, time);
        assert_eq!(modified_time(&dest), time);

        let bytes = std::fs::read(source).unwrap();
        let header = turbojpeg::Decompressor::new()
            .unwrap()
            .read_header(&bytes)
            .unwrap();
        let (mw, mh) = (
            header.subsamp.mcu_width() as u32,
            header.subsamp.mcu_height() as u32,
        );
        let original = image::open(source).unwrap();
        let saved = image::open(&dest).unwrap();
        let [x, y, w, h] = crate::image_editing::cropped_range(
            &margins,
            &(original.width(), original.height()),
        );
        // 左上角往左上對齊格子，右下角就是框的右下角
        let (ax, ay) = (x / mw * mw, y / mh * mh);
        assert_eq!((saved.width(), saved.height()), (w + x - ax, h + y - ay));
        let expected = original
            .crop_imm(ax, ay, saved.width(), saved.height())
            .to_rgb8();
        let diff = mean_diff(&expected, &saved.to_rgb8());
        assert!(diff < 2., "內容跟原圖同一塊差了 {diff}");
        _ = std::fs::remove_file(&dest);
    }

    /// EXIF 寫著要轉 90 度的照片：存出來先轉正、拿掉方向，再照框裁
    #[cfg(feature = "turbo")]
    #[test]
    fn a_photo_turned_by_exif_is_saved_upright() {
        use img_parts::ImageEXIF;
        let dir = std::env::temp_dir();
        let source = dir.join("oculante_test_exif6.jpg");
        let dest = dir.join("oculante_test_exif6_out.jpg");
        let bytes = std::fs::read("res/tests/moss.jpg").unwrap();
        let mut jpeg = img_parts::jpeg::Jpeg::from_bytes(bytes.into()).unwrap();
        jpeg.set_exif(Some(crate::tests::exif_with_orientation(6).into()));
        let mut data = Vec::new();
        jpeg.encoder().write_to(&mut data).unwrap();
        std::fs::write(&source, &data).unwrap();

        let plan = LosslessPlan {
            rotation: 0,
            flip: false,
            crop: None,
        };
        crate::image_editing::lossless_jpeg_save(&source, &dest, &plan).unwrap();
        let out = std::fs::read(&dest).unwrap();
        assert!(crate::image_editing::jpeg_orientation(&out) <= 1);
        let original = image::open("res/tests/moss.jpg").unwrap();
        let saved = image::open(&dest).unwrap();
        // 轉了 90 度：寬高對調（不完整的格子會丟掉幾個像素）
        assert!(saved.width() <= original.height() && saved.width() + 16 > original.height());
        assert!(saved.height() <= original.width() && saved.height() + 16 > original.width());
        _ = std::fs::remove_file(&source);
        _ = std::fs::remove_file(&dest);
    }

    /// 進階面板放了兩個轉向或兩個裁切，無損計畫只裝得下一個，要改走重新壓縮。
    /// 進階面板自動放的空裁切不算。
    #[test]
    fn two_turns_or_two_crops_are_not_lossless() {
        let mut state = OculanteState::default();
        state.edit_state.image_op_stack = stack_of(&[
            ImageOperation::Rotate(90),
            ImageOperation::Rotate(90),
        ]);
        assert_eq!(lossless_plan(&state), None);
        state.edit_state.image_op_stack = stack_of(&[
            ImageOperation::Crop([1000, 0, 0, 0]),
            ImageOperation::Crop([1000, 0, 0, 0]),
        ]);
        assert_eq!(lossless_plan(&state), None);
        state.edit_state.image_op_stack = stack_of(&[
            ImageOperation::Crop([0, 0, 0, 0]),
            ImageOperation::Rotate(90),
            ImageOperation::Crop([1000, 0, 0, 0]),
        ]);
        assert_eq!(lossless_plan(&state).is_some(), cfg!(feature = "turbo"));
    }

    /// 轉 90 度後拉框：畫面用的是轉過的寬高，原比例的框照轉過的圖的比例
    #[test]
    fn a_box_drawn_after_a_turn_uses_the_turned_size() {
        let original = DynamicImage::new_rgba8(400, 300);
        let mut stack = vec![];
        let mut simple = SimpleEdit::default();
        rotate(&mut stack, &mut simple, true);
        let mut result = original.clone();
        for item in &stack {
            item.operation.process_image(&mut result).unwrap();
        }
        let dims = crate::utils::shown_dimensions(Some(&original), &result, false).unwrap();
        assert_eq!(dims, (300, 400));
        // 動畫的格子不套編輯，用原圖
        assert_eq!(
            crate::utils::shown_dimensions(Some(&original), &result, true),
            Some((400, 300))
        );
        let size = (dims.0 as f32, dims.1 as f32);
        let ratio = CropAspect::Original.ratio(size, false);
        let r = drag_rect(pos2(0., 0.), pos2(1., 1.), ratio, size);
        let (w, h) = (r.width() * size.0, r.height() * size.1);
        assert!((w / h - 0.75).abs() < 0.01, "{w}x{h}");
    }

    /// 結果是空的（進階面板暫時關掉所有編輯）時不存，原檔一個位元組都不動
    #[test]
    fn an_empty_result_is_not_saved_over_the_file() {
        let dest = std::env::temp_dir().join("oculante_test_empty_result.png");
        std::fs::copy("res/tests/test.png", &dest).unwrap();
        let before = std::fs::read(&dest).unwrap();
        let result = save_edited(
            &DynamicImage::default(),
            Some(&dest),
            &dest,
            None,
            &FileEncoder::all(),
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), before);
        _ = std::fs::remove_file(&dest);
    }

    /// 寫到一半出錯，原檔不動、暫存檔不留；成功時建立時間跟原檔一樣
    #[test]
    fn a_failed_save_leaves_the_file_as_it_was() {
        let dir = std::env::temp_dir().join("oculante_test_replace");
        _ = std::fs::create_dir_all(&dir);
        let dest = dir.join("a.jpg");
        std::fs::write(&dest, b"original").unwrap();
        let created = created_time(&dest);
        let result = replace_file(&dest, |temp| {
            std::fs::write(temp, b"half")?;
            anyhow::bail!("disk full")
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        write_replacing(&dest, b"new").unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        if cfg!(windows) {
            assert_eq!(created_time(&dest), created);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        _ = std::fs::remove_dir_all(&dir);
    }

    /// 換圖時路徑先換、畫面還是舊圖（中間收到舊圖的更新也會設 is_loaded），
    /// 這時不能存，不然舊圖會蓋掉新檔
    #[test]
    fn the_old_image_is_not_saved_over_the_new_file() {
        let mut state = OculanteState::default();
        state.current_path = Some(PathBuf::from("a.jpg"));
        state.shown_path = Some(PathBuf::from("a.jpg"));
        state.is_loaded = true;
        assert_eq!(save_blocker(&state), "");
        // load() 先換路徑，舊圖收到更新時 is_loaded 又變回 true
        state.current_path = Some(PathBuf::from("b.jpg"));
        state.is_loaded = true;
        assert_eq!(save_blocker(&state), "圖還在載入");
        state.shown_path = Some(PathBuf::from("b.jpg"));
        assert_eq!(save_blocker(&state), "");
        state.edit_state.skip_processing = true;
        assert_ne!(save_blocker(&state), "");
    }

    /// 兩次同時存到同一個檔案：各用各的暫存檔，兩次都成功，不留暫存檔；
    /// 名字剛好撞到的既有檔案不會被截斷
    #[test]
    fn two_saves_at_once_do_not_share_a_temporary_file() {
        let dir = std::env::temp_dir().join("oculante_test_two_saves");
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("a.jpg");
        std::fs::write(&dest, b"original").unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = [b"first".to_vec(), b"second".to_vec()]
            .into_iter()
            .map(|content| {
                let dest = dest.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    replace_file(&dest, |temp| {
                        std::fs::write(temp, &content)?;
                        // 兩邊都寫好暫存檔才換，以前同一個名字會互相蓋掉
                        barrier.wait();
                        assert_eq!(std::fs::read(temp)?, content);
                        Ok(())
                    })
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap().unwrap();
        }
        let saved = std::fs::read(&dest).unwrap();
        assert!(saved == b"first" || saved == b"second");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        // 跟暫存檔同名的檔案已經在了：換別的名字，那個檔案不動
        let temp = create_temp(&dest).unwrap();
        std::fs::write(&temp, b"someone else").unwrap();
        let other = create_temp(&dest).unwrap();
        assert_ne!(temp, other);
        assert_eq!(std::fs::read(&temp).unwrap(), b"someone else");
        _ = std::fs::remove_dir_all(&dir);
    }

    /// EXIF 帶不上只提醒，圖照存；暫存檔寫不進去是錯誤，整個存檔中止
    #[test]
    fn a_failed_write_stops_the_save_but_a_bad_exif_does_not() {
        let dir = std::env::temp_dir().join("oculante_test_add_exif");
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exif = Some(crate::tests::exif_with_orientation(1).into());

        // 不是圖：EXIF 帶不上，提醒一句，檔案不動
        let not_an_image = dir.join("a.jpg");
        std::fs::write(&not_an_image, b"not an image").unwrap();
        let warning = crate::ui::add_exif(&not_an_image, exif.clone()).unwrap();
        assert!(warning.is_some());
        assert_eq!(std::fs::read(&not_an_image).unwrap(), b"not an image");

        // 好好的 JPEG：EXIF 寫進去
        let jpeg = dir.join("b.jpg");
        std::fs::copy("res/tests/moss.jpg", &jpeg).unwrap();
        assert_eq!(crate::ui::add_exif(&jpeg, exif.clone()).unwrap(), None);
        {
            use img_parts::ImageEXIF;
            let bytes = std::fs::read(&jpeg).unwrap();
            let parsed = img_parts::jpeg::Jpeg::from_bytes(bytes.into()).unwrap();
            assert!(parsed.exif().is_some());
        }

        // EXIF 準備好了卻寫不進去（像磁碟滿）：錯誤，replace_file 不會拿它換掉原檔
        let before = std::fs::read(&jpeg).unwrap();
        let result = crate::ui::add_exif_with(&jpeg, exif, |_, _| {
            Err(std::io::Error::other("disk full"))
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&jpeg).unwrap(), before);
        let dest = dir.join("c.jpg");
        std::fs::write(&dest, b"original").unwrap();
        let saved = replace_file(&dest, |temp| {
            std::fs::copy(&jpeg, temp)?;
            crate::ui::add_exif_with(
                temp,
                Some(crate::tests::exif_with_orientation(1).into()),
                |_, _| Err(std::io::Error::other("disk full")),
            )?;
            Ok(())
        });
        assert!(saved.is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), b"original");
        _ = std::fs::remove_dir_all(&dir);
    }

    /// 目的地是連結：換掉的是連結指到的檔案，連結留著
    #[cfg(unix)]
    #[test]
    fn a_link_keeps_pointing_to_the_saved_file() {
        let dir = std::env::temp_dir().join("oculante_test_link");
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real.jpg");
        let link = dir.join("link.jpg");
        std::fs::write(&real, b"old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_replacing(&link, b"new").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        _ = std::fs::remove_dir_all(&dir);
    }

    /// 換掉原檔後權限跟原檔一樣
    #[cfg(unix)]
    #[test]
    fn the_saved_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join("oculante_test_mode");
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("a.jpg");
        std::fs::write(&dest, b"old").unwrap();
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o600)).unwrap();
        write_replacing(&dest, b"new").unwrap();
        let mode = std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        _ = std::fs::remove_dir_all(&dir);
    }

    /// 斷掉的連結：不存，連結留著
    #[cfg(unix)]
    #[test]
    fn a_broken_link_is_not_replaced() {
        let dir = std::env::temp_dir().join("oculante_test_broken_link");
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("link.jpg");
        std::os::unix::fs::symlink(dir.join("gone.jpg"), &link).unwrap();
        assert!(write_replacing(&link, b"new").is_err());
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        _ = std::fs::remove_dir_all(&dir);
    }

    /// 暫存檔一建好就只有自己讀得到
    #[cfg(unix)]
    #[test]
    fn the_temporary_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join("oculante_test_temp_mode");
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let temp = create_temp(&dir.join("a.jpg")).unwrap();
        let mode = std::fs::metadata(&temp).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        _ = std::fs::remove_dir_all(&dir);
    }

    /// 換圖時 A 的格子還排在後面：載入 B 之後才收到的 A 丟掉，B 的照收，帶著 B 的檔名
    #[test]
    fn a_frame_of_the_previous_image_is_dropped() {
        use crate::utils::{Frame, Player, current_frame};
        let (sender, receiver) = std::sync::mpsc::channel();
        let (messages, _) = std::sync::mpsc::channel();
        let mut player = Player::new(sender, 10, messages, Default::default());
        let (a, b) = (PathBuf::from("a.png"), PathBuf::from("b.png"));
        player.cache.insert(&a, 0, std::sync::Arc::new(DynamicImage::new_rgb8(2, 2)));
        player.cache.insert(&b, 0, std::sync::Arc::new(DynamicImage::new_rgb8(3, 3)));
        player.load(&a);
        player.load(&b);
        let frames: Vec<Frame> = receiver
            .try_iter()
            .filter(|f| matches!(f, Frame::Loaded { .. }))
            .collect();
        assert_eq!(frames.len(), 2);
        let mut kept = frames
            .into_iter()
            .filter_map(|f| current_frame(f, player.current_load()));
        let (frame, source) = kept.next().unwrap();
        assert_eq!(source, Some(b));
        assert_eq!(frame.get_image().map(|i| i.width()), Some(3));
        assert!(kept.next().is_none());
        // 不是讀檔來的格子（編輯結果）照收，沒有檔名
        let (_, source) = current_frame(Frame::UpdateTexture, player.current_load()).unwrap();
        assert_eq!(source, None);
    }

    /// 網路的圖沒有檔案：可以另存新檔，不能覆蓋存檔。監聽中開本機檔照樣可以覆蓋，
    /// 也照樣檢查畫面上是不是舊圖。
    #[test]
    fn a_network_image_can_be_saved_as_but_not_over() {
        let mut state = OculanteState::default();
        state.network_mode = true;
        state.is_loaded = true;
        // 網路送來的圖
        state.current_path = Some(PathBuf::from("network port 1234"));
        state.shown_path = None;
        assert_eq!(save_blocker(&state), "");
        assert_eq!(image_file(&state), None);

        // 監聽中開了本機檔，它的圖到了
        state.current_path = Some(PathBuf::from("a.jpg"));
        state.shown_path = Some(PathBuf::from("a.jpg"));
        assert_eq!(save_blocker(&state), "");
        assert_eq!(image_file(&state), Some(PathBuf::from("a.jpg")));

        // 換到 b.jpg，畫面上還是 a 的圖：不能存
        state.current_path = Some(PathBuf::from("b.jpg"));
        assert_eq!(save_blocker(&state), "圖還在載入");
        assert_eq!(image_file(&state), None);

        // 開著本機檔時收到網路的圖：可以另存，不能拿它蓋掉 b.jpg
        state.shown_path = None;
        assert_eq!(save_blocker(&state), "");
        assert_eq!(image_file(&state), None);
    }

    /// 讀檔送來的格子包在 Frame::Loaded 裡，get_image 要拿到裡面的圖，跟拆開後一樣
    #[test]
    fn get_image_sees_through_a_loaded_frame() {
        use crate::utils::{Frame, current_frame};
        let frame = Frame::Loaded {
            load: 7,
            path: PathBuf::from("a.png"),
            frame: Box::new(Frame::new_still(DynamicImage::new_rgb8(5, 3))),
        };
        let image = frame.get_image().expect("the image inside");
        assert_eq!((image.width(), image.height()), (5, 3));
        let (inner, path) = current_frame(frame, 7).unwrap();
        assert_eq!(path, Some(PathBuf::from("a.png")));
        assert_eq!(inner.get_image(), Some(image));
    }
}

pub fn can_quick_crop(state: &OculanteState) -> bool {
    state.is_loaded && state.current_image.is_some() && !state.animated
        && !state.edit_state.simple.busy() && !state.persistent_settings.advanced_edit
}

pub fn quick_crop(ctx: &egui::Context, state: &mut OculanteState) {
    if !can_quick_crop(state) { return; }
    state.persistent_settings.edit_enabled = true;
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::new("simple_edit_tab"), Tab::Transform);
        d.insert_temp(egui::Id::new("quick_crop_top"), true);
    });
    start_crop(state);
    // Refresh the preview while pre-existing crop and resize operations are paused.
    state.edit_state.simple.changed = true;
}

#[cfg(test)]
mod quick_crop_tests {
    use super::*;

    #[test]
    fn crop_shortcut_requires_a_ready_still_and_leaves_other_tools_alone() {
        let ctx = egui::Context::default();
        let mut st = OculanteState::default();
        st.persistent_settings.edit_enabled = false;
        st.persistent_settings.advanced_edit = false;
        quick_crop(&ctx, &mut st);
        assert!(!st.edit_state.simple.cropping);
        st.current_image = Some(std::sync::Arc::new(image::DynamicImage::new_rgb8(30, 20)));
        assert!(!can_quick_crop(&st));
        st.is_loaded = true;
        st.animated = true;
        assert!(!can_quick_crop(&st));
        st.animated = false;
        st.persistent_settings.advanced_edit = true;
        quick_crop(&ctx, &mut st);
        assert!(!st.persistent_settings.edit_enabled);
        assert!(!st.edit_state.simple.cropping);
        st.persistent_settings.advanced_edit = false;
        assert!(can_quick_crop(&st));
        quick_crop(&ctx, &mut st);
        assert!(st.persistent_settings.edit_enabled && st.edit_state.simple.cropping && st.reset_image);
        assert_eq!(ctx.data(|d| d.get_temp::<Tab>(egui::Id::new("simple_edit_tab"))), Some(Tab::Transform));
        assert!(!can_quick_crop(&st));
        st.edit_state.simple.crop = Some([0.1, 0.2, 0.1, 0.2]);
        quick_crop(&ctx, &mut st);
        assert_eq!(st.edit_state.simple.crop, Some([0.1, 0.2, 0.1, 0.2]));
        finish_crop(&mut st, false);
        assert!(st.edit_state.image_op_stack.is_empty());
        assert!(!st.edit_state.simple.cropping);
    }
}

#[cfg(test)]
mod fast_drag_tests {
    use super::*;
    use egui::{Event, PointerButton};
    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }
    }
    fn feed(simple: &mut SimpleEdit, events: Vec<Event>, blocked: bool) {
        let ctx = egui::Context::default();
        let geo = ImageGeometry { scale: 1., offset: nalgebra::Vector2::new(0., 40.), dimensions: (400, 400) };
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.,600.));
        let mut pass = true;
        let mut output = ctx.run_ui(egui::RawInput { screen_rect:Some(screen), events, focused:true, ..Default::default() }, |ui| {
            if !pass { return; }
            pass = false;
            ui.ctx().data_mut(|d|d.insert_temp(Id::new(crate::image_editing::CANVAS_RECT),
                Rect::from_min_size(pos2(0.,40.),vec2(400.,400.))));
            let mut block = false;
            crop_canvas(ui.ctx(), simple, &geo, blocked, &mut block);
            assert!(block);
        });
        // 測試不畫出來，貼圖資料要明講不用，除錯版才不會當成漏掉
        output.textures_delta.clear();
    }
    #[test]
    fn fast_press_and_release_during_one_frame_makes_a_box() {
        let mut s = SimpleEdit::default();
        feed(&mut s, vec![button(pos2(100.,140.),true), Event::PointerMoved(pos2(225.,260.)),button(pos2(300.,340.),false)], false);
        assert_eq!(s.crop,Some([0.25;4]));
        assert!(s.drag.is_none());
        feed(&mut s,vec![button(pos2(200.,240.),true),button(pos2(300.,340.),false)], false);
        assert_eq!(s.crop,Some([0.5,0.5,0.,0.]));
    }
    #[test]
    fn quick_drag_ignores_panels_popups_and_accidental_clicks() {
        let mut s = SimpleEdit::default();
        for (p,block) in [(pos2(401.,190.),false),(pos2(80.,30.),false),(pos2(100.,140.),true),(pos2(299.,339.),false)] {
            feed(&mut s,vec![button(p,true),button(pos2(300.,340.),false)],block);
            assert_eq!(s.crop,None);
        }
    }
    #[test]
    fn out_of_window_release_and_pointer_loss_finish_the_gesture() {
        let mut s = SimpleEdit::default();
        feed(&mut s,vec![button(pos2(200.,240.),true),button(pos2(-80.,-30.),false)],false);
        assert_eq!(s.crop,Some([0.,0.,0.5,0.5]));
        feed(&mut s,vec![button(pos2(300.,340.),true),Event::PointerGone],false);
        assert!(s.drag.is_none());
    }
}
