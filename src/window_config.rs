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
            title: format!("Oculante | {}", crate::utils::app_version()),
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
pub fn build_window_settings() -> WindowSettings {
    let mut ws = WindowSettings::default();

    // Apply saved window geometry
    if let Ok(volatile_settings) = crate::settings::VolatileSettings::load()
        && volatile_settings.window_geometry != Default::default()
    {
        ws.width = volatile_settings.window_geometry.1.0;
        ws.height = volatile_settings.window_geometry.1.1;
    }

    // Apply persistent settings
    if let Ok(settings) = crate::settings::PersistentSettings::load() {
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

#[cfg(test)]
mod tests {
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
    fn a_window_inside_stays() {
        let area = Rect::from_min_max(pos2(0., 0.), pos2(1920., 1032.));
        let window = Rect::from_min_size(pos2(10., 10.), vec2(800., 600.));
        assert_eq!(fit_rect(window, area), window);
    }
}
