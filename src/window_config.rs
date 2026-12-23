/// Framework-agnostic window configuration.
///
/// This struct captures all window settings so that the main entry point
/// can convert it to whichever framework is in use.
pub struct WindowSettings {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub vsync: bool,
    pub decorations: bool,
    pub min_size: Option<(u32, u32)>,
    /// 開啟時最大化
    pub maximized: bool,
}

/// 視窗有沒有系統的標題列。開程式時決定，改設定要重開才變。
pub static DECORATIONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// 有系統標題列時，最小化、最大化、關閉由系統畫
pub fn has_decorations() -> bool {
    DECORATIONS.load(std::sync::atomic::Ordering::Relaxed)
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            title: format!("{} | {}", crate::utils::APP_NAME, crate::utils::app_version()),
            width: 1026,
            height: 600,
            vsync: true,
            decorations: true,
            min_size: None,
            maximized: false,
        }
    }
}

/// Build window settings from the current platform and user preferences.
pub fn build_window_settings(state: &crate::appstate::OculanteState) -> WindowSettings {
    let mut ws = WindowSettings::default();

    // Apply saved window geometry
    let volatile_settings = &state.volatile_settings;
    if volatile_settings.window_geometry != Default::default()
    {
        ws.width = volatile_settings.window_geometry.1.0;
        ws.height = volatile_settings.window_geometry.1.1;
    }

    // Apply persistent settings
    {
        let settings = &state.persistent_settings;
        ws.vsync = settings.vsync;
        ws.decorations = !settings.borderless;
        ws.min_size = Some(settings.min_window_size);
        ws.maximized = settings.start_maximized;

        if settings.zen_mode {
            ws.title.push_str(&format!(
                "          '{}' to disable zen mode",
                crate::shortcuts::lookup(
                    &settings.shortcuts,
                    &crate::shortcuts::InputEvent::ZenMode
                )
            ));
        }
    }

    DECORATIONS.store(ws.decorations, std::sync::atomic::Ordering::Relaxed);
    ws
}

/// 把視窗（外框，points）放進可用範圍（points）：比範圍大就縮小，超出去就推回來。
/// 已經在裡面就原樣回傳。
pub fn fit_rect(window: egui::Rect, area: egui::Rect) -> egui::Rect {
    let size = egui::vec2(
        window.width().min(area.width()),
        window.height().min(area.height()),
    );
    let x = window.min.x.clamp(area.min.x, (area.max.x - size.x).max(area.min.x));
    let y = window.min.y.clamp(area.min.y, (area.max.y - size.y).max(area.min.y));
    egui::Rect::from_min_size(egui::pos2(x, y), size)
}

/// 某一點所在（或最近）的螢幕，扣掉工作列的範圍，實體像素：左、上、右、下
#[cfg(windows)]
pub fn work_area_at(x: i32, y: i32) -> Option<[i32; 4]> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct MonitorInfo {
        size: u32,
        monitor: Rect,
        work: Rect,
        flags: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
        fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    }
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    let mut info = MonitorInfo {
        size: std::mem::size_of::<MonitorInfo>() as u32,
        ..Default::default()
    };
    // SAFETY: 兩個都是 user32 的函式，info 的大小有填，指標指向這裡的變數
    let ok = unsafe {
        let monitor = MonitorFromPoint(Point { x, y }, MONITOR_DEFAULTTONEAREST);
        monitor != 0 && GetMonitorInfoW(monitor, &mut info) != 0
    };
    let w = info.work;
    (ok && w.right > w.left && w.bottom > w.top).then_some([w.left, w.top, w.right, w.bottom])
}

/// 其他系統拿不到工作列的範圍
#[cfg(not(windows))]
pub fn work_area_at(_x: i32, _y: i32) -> Option<[i32; 4]> {
    None
}

/// 把視窗外框放在可用範圍（左、上、右、下）正中間，回傳左、上、寬、高。
/// 比範圍大的那一邊先縮到跟範圍一樣，所以不會超出去。單位隨傳進來的，這裡不管 DPI。
pub fn center_in_work_area(work: [i32; 4], outer: (i32, i32)) -> [i32; 4] {
    let [left, top, right, bottom] = work;
    let (area_w, area_h) = ((right - left).max(1), (bottom - top).max(1));
    let (w, h) = (outer.0.clamp(1, area_w), outer.1.clamp(1, area_h));
    [left + (area_w - w) / 2, top + (area_h - h) / 2, w, h]
}

/// 開程式時視窗放哪裡、內容多大，單位是 egui 的 point（實體像素除以螢幕縮放）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub position: [f32; 2],
    pub inner_size: [f32; 2],
}

/// 由工作區、外框比內容多出來的邊（寬、高）和螢幕縮放，算出置中的位置和內容大小。
/// 工作區和邊框是實體像素，`inner` 是 point。
pub fn placement_in(work: [i32; 4], inner: (u32, u32), frame: (i32, i32), scale: f32) -> Placement {
    let scale = if scale.is_finite() && scale > 0. { scale } else { 1. };
    let outer = (
        (inner.0 as f32 * scale).round() as i32 + frame.0.max(0),
        (inner.1 as f32 * scale).round() as i32 + frame.1.max(0),
    );
    let [x, y, w, h] = center_in_work_area(work, outer);
    Placement {
        position: [x as f32 / scale, y as f32 / scale],
        inner_size: [
            ((w - frame.0.max(0)).max(1)) as f32 / scale,
            ((h - frame.1.max(0)).max(1)) as f32 / scale,
        ],
    }
}

/// 滑鼠所在螢幕扣掉工作列的正中間。問不到螢幕資料就回傳 None，位置交給系統決定。
#[cfg(windows)]
pub fn startup_placement(inner: (u32, u32), decorations: bool) -> Option<Placement> {
    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct MonitorInfo {
        size: u32,
        monitor: Rect,
        work: Rect,
        flags: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetProcessDpiAwarenessContext(value: isize) -> i32;
        fn GetCursorPos(point: *mut Point) -> i32;
        fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
        fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
        fn AdjustWindowRectExForDpi(rect: *mut Rect, style: u32, menu: i32, ex_style: u32, dpi: u32) -> i32;
    }
    #[link(name = "shcore")]
    unsafe extern "system" {
        fn GetDpiForMonitor(monitor: isize, kind: i32, dpi_x: *mut u32, dpi_y: *mut u32) -> i32;
    }
    const PER_MONITOR_AWARE_V2: isize = -4;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const MDT_EFFECTIVE_DPI: i32 = 0;
    // winit 開一般視窗用的樣式：WS_OVERLAPPEDWINDOW，加 WS_EX_WINDOWEDGE、WS_EX_APPWINDOW
    const STYLE: u32 = 0x00CF_0000;
    const EX_STYLE: u32 = 0x0000_0100 | 0x0004_0000;

    let mut cursor = Point::default();
    let mut info = MonitorInfo {
        size: std::mem::size_of::<MonitorInfo>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut dpi_y) = (96u32, 96u32);
    let mut frame = Rect::default();
    // SAFETY: 都是系統函式，指標指向這裡的變數，結構大小有填。
    // 先設成每個螢幕各自的 DPI，拿到的才是實體像素；winit 稍後也會設同一個值。
    let ok = unsafe {
        SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2);
        if GetCursorPos(&mut cursor) == 0 {
            return None;
        }
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        if monitor == 0 || GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) != 0 || dpi == 0 {
            dpi = 96;
        }
        !decorations || AdjustWindowRectExForDpi(&mut frame, STYLE, 0, EX_STYLE, dpi) != 0
    };
    let w = info.work;
    if !ok || w.right <= w.left || w.bottom <= w.top {
        return None;
    }
    Some(placement_in(
        [w.left, w.top, w.right, w.bottom],
        inner,
        (frame.right - frame.left, frame.bottom - frame.top),
        dpi as f32 / 96.,
    ))
}

#[cfg(not(windows))]
pub fn startup_placement(_inner: (u32, u32), _decorations: bool) -> Option<Placement> {
    None
}

/// 給 eframe 的視窗圖示。
///
/// Windows：給空的圖示。eframe 收到空圖示就不會每一格都把自己的圖示蓋上去
/// （沒給的話它會蓋上 egui 預設圖示），標題列和工作列改由 `window_icon`
/// 從 exe 拿多尺寸圖示，小尺寸才會用裁過的那張。
/// 其他系統：用 `res/icons/icon.ico` 裡最大的那張。
pub fn app_icon() -> egui::IconData {
    if cfg!(windows) {
        return egui::IconData::default();
    }
    image::load_from_memory_with_format(
        include_bytes!("../res/icons/icon.ico"),
        image::ImageFormat::Ico,
    )
    .map(|img| {
        let rgba = img.into_rgba8();
        egui::IconData {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        }
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    /// Windows 上 eframe 不能拿到圖示，不然會蓋掉 exe 的多尺寸圖示
    #[test]
    fn eframe_gets_no_icon_on_windows() {
        let icon = super::app_icon();
        if cfg!(windows) {
            assert!(icon.is_empty());
        } else {
            assert_eq!((icon.width, icon.height), (256, 256));
        }
    }

    /// 其他系統用的 ico 要讀得出來，而且是最大的 256 那張
    #[test]
    fn ci_icon_file_can_be_read() {
        let img = image::load_from_memory_with_format(
            include_bytes!("../res/icons/icon.ico"),
            image::ImageFormat::Ico,
        )
        .unwrap();
        assert_eq!((img.width(), img.height()), (256, 256));
    }

    use super::fit_rect;
    use egui::{Rect, pos2, vec2};

    #[test]
    fn a_window_below_the_screen_is_moved_up() {
        let area = Rect::from_min_max(pos2(0., 0.), pos2(1920., 1032.));
        let window = Rect::from_min_size(pos2(100., 300.), vec2(1026., 900.));
        let fitted = fit_rect(window, area);
        assert_eq!(fitted, Rect::from_min_size(pos2(100., 132.), vec2(1026., 900.)));
    }

    #[test]
    fn a_window_larger_than_the_screen_shrinks() {
        let area = Rect::from_min_max(pos2(1920., 0.), pos2(3200., 680.));
        let window = Rect::from_min_size(pos2(1800., -20.), vec2(1600., 900.));
        let fitted = fit_rect(window, area);
        assert_eq!(fitted, area);
    }

    #[test]
    fn a_new_window_is_centred_above_the_taskbar() {
        use super::center_in_work_area;
        // 1920×1080，工作列在下面佔 48
        assert_eq!(center_in_work_area([0, 0, 1920, 1032], (1040, 680)), [440, 176, 1040, 680]);
        // 工作列在左邊或上面：工作區不是從 0 開始
        assert_eq!(center_in_work_area([60, 0, 1920, 1080], (860, 600)), [560, 240, 860, 600]);
        assert_eq!(center_in_work_area([0, 48, 1920, 1080], (1000, 500)), [460, 314, 1000, 500]);
    }

    #[test]
    fn a_new_window_is_centred_on_the_monitor_it_was_asked_for() {
        use super::center_in_work_area;
        // 左邊的副螢幕座標是負的，右邊的從主螢幕寬度開始，上下不一樣高
        assert_eq!(center_in_work_area([-1920, 0, 0, 1040], (800, 600)), [-1360, 220, 800, 600]);
        assert_eq!(center_in_work_area([1920, -360, 4480, 1040], (1000, 700)), [2700, -10, 1000, 700]);
        let [x, y, w, h] = center_in_work_area([1920, -360, 4480, 1040], (1000, 700));
        assert!(x >= 1920 && x + w <= 4480 && y >= -360 && y + h <= 1040);
    }

    #[test]
    fn a_new_window_larger_than_the_screen_shrinks_to_it() {
        use super::center_in_work_area;
        assert_eq!(center_in_work_area([0, 0, 1280, 680], (1600, 900)), [0, 0, 1280, 680]);
        // 只有一邊太大：那一邊貼齊，另一邊照樣置中
        assert_eq!(center_in_work_area([0, 0, 1280, 680], (1000, 900)), [140, 0, 1000, 680]);
        // 壞掉的工作區或大小不會算出負的寬高
        let [_, _, w, h] = center_in_work_area([100, 100, 100, 50], (0, -5));
        assert!(w >= 1 && h >= 1);
    }

    #[test]
    fn placement_counts_the_frame_and_the_scale_of_the_screen() {
        use super::{Placement, placement_in};
        // 100%：內容 1000×600，外框多 16×39
        assert_eq!(
            placement_in([0, 0, 1920, 1032], (1000, 600), (16, 39), 1.),
            Placement { position: [452., 196.], inner_size: [1000., 600.] }
        );
        // 150%：point 是實體像素除以 1.5，外框在實體像素上置中
        let p = placement_in([0, 0, 2880, 1560], (1000, 600), (24, 58), 1.5);
        let outer = (1500 + 24, 900 + 58);
        assert_eq!(p.position, [((2880 - outer.0) / 2) as f32 / 1.5, ((1560 - outer.1) / 2) as f32 / 1.5]);
        assert_eq!(p.inner_size, [1000., 600.]);
        // 記下來的大小比螢幕大：外框縮到工作區，內容扣掉邊框
        let p = placement_in([0, 0, 1280, 680], (1600, 900), (16, 39), 1.);
        assert_eq!(p, Placement { position: [0., 0.], inner_size: [1264., 641.] });
        // 縮放是 0 或壞值時當成 100%
        assert_eq!(placement_in([0, 0, 800, 600], (400, 300), (0, 0), 0.).position, [200., 150.]);
        assert_eq!(placement_in([0, 0, 800, 600], (400, 300), (0, 0), f32::NAN).position, [200., 150.]);
    }

    #[cfg(windows)]
    #[test]
    fn startup_placement_stays_inside_the_work_area_of_this_machine() {
        use super::{startup_placement, work_area_at};
        // 沒有桌面的環境（服務、CI）問不到，那就交給系統
        let Some(p) = startup_placement((800, 500), true) else { return };
        assert!(p.inner_size[0] >= 1. && p.inner_size[1] >= 1.);
        assert!(p.inner_size[0] <= 800. && p.inner_size[1] <= 500.);
        assert!(p.position[0].is_finite() && p.position[1].is_finite());
        assert!(work_area_at(0, 0).is_some());
    }

    #[test]
    fn a_window_inside_stays() {
        let area = Rect::from_min_max(pos2(0., 0.), pos2(1920., 1032.));
        let window = Rect::from_min_size(pos2(10., 10.), vec2(800., 600.));
        assert_eq!(fit_rect(window, area), window);
    }
}
