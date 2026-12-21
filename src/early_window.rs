//! 開程式時先把視窗顯示出來，不等顯示卡驅動。
//!
//! eframe 把視窗藏到第一格畫完才顯示，中間載入 OpenGL 驅動要 200 多毫秒，這段時間
//! 螢幕上什麼都沒有。這裡在主執行緒裝一個只管自己這條執行緒的 CBT 掛鉤：winit 的視窗
//! 建好之後、glutin 要建驅動用的假視窗的時候，把主視窗顯示出來並塗上背景色，
//! 然後馬上拆掉掛鉤。全部都在主執行緒上依序做，沒有另開執行緒。
//! 沒有等到那個假視窗（別的驅動、別的後端）就什麼都不做，照 eframe 原本的時機顯示。

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowsHookExW(
        id: i32,
        hook: unsafe extern "system" fn(i32, usize, isize) -> isize,
        module: isize,
        thread: u32,
    ) -> isize;
    fn UnhookWindowsHookEx(hook: isize) -> i32;
    fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
    fn GetClassNameW(window: isize, name: *mut u16, len: i32) -> i32;
    fn ShowWindow(window: isize, command: i32) -> i32;
    fn IsWindow(window: isize) -> i32;
    fn GetForegroundWindow() -> isize;
    fn SetForegroundWindow(window: isize) -> i32;
    fn GetDC(window: isize) -> isize;
    fn ReleaseDC(window: isize, dc: isize) -> i32;
    fn GetClientRect(window: isize, rect: *mut Rect) -> i32;
    fn FillRect(dc: isize, rect: *const Rect, brush: isize) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateSolidBrush(color: u32) -> isize;
    fn DeleteObject(object: isize) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

const WH_CBT: i32 = 5;
const HCBT_CREATEWND: i32 = 3;
const SW_SHOW: i32 = 5;
/// winit 給每個視窗用的類別名稱
const WINIT_CLASS: &str = "Window Class";
/// glutin 為了問驅動有哪些功能，先開的假視窗。它出現時主視窗已經設定完了
const DRIVER_PROBE_CLASS: &str = "WglDummy Window";

static HOOK: AtomicIsize = AtomicIsize::new(0);
static MAIN_WINDOW: AtomicIsize = AtomicIsize::new(0);
static BACKGROUND: AtomicU32 = AtomicU32::new(0);
/// 提早顯示出來的那個視窗，沒有提早顯示就是 0
static SHOWN: AtomicIsize = AtomicIsize::new(0);

/// COLORREF 是 0x00BBGGRR
pub(crate) fn colorref(rgb: [u8; 3]) -> u32 {
    u32::from(rgb[0]) | u32::from(rgb[1]) << 8 | u32::from(rgb[2]) << 16
}

/// 在建立視窗的那條執行緒上、建立視窗之前呼叫一次。`background` 是畫布的底色。
pub fn show_window_before_first_frame(background: [u8; 3]) {
    if HOOK.load(Ordering::Relaxed) != 0 {
        return;
    }
    BACKGROUND.store(colorref(background), Ordering::Relaxed);
    MAIN_WINDOW.store(0, Ordering::Relaxed);
    // SAFETY: 掛鉤只裝在目前這條執行緒，回呼函式是下面的 `on_cbt`，整個程式期間都在
    let hook = unsafe { SetWindowsHookExW(WH_CBT, on_cbt, 0, GetCurrentThreadId()) };
    HOOK.store(hook, Ordering::Relaxed);
}

/// 驅動載好、要畫第一格之前呼叫：拆掉掛鉤（沒用到的話也不會一直留著）。
/// 視窗有提早顯示的話，這時再要一次前景。太早顯示時系統偶爾還不給前景，
/// 原本的顯示時機就是現在，所以拿前景的時間點跟以前一樣。
pub fn done() {
    unhook();
    let shown = SHOWN.swap(0, Ordering::Relaxed);
    // SAFETY: 視窗還在才動它；系統不給前景時這個呼叫什麼都不做
    unsafe {
        if shown != 0 && IsWindow(shown) != 0 && GetForegroundWindow() != shown {
            SetForegroundWindow(shown);
        }
    }
}

fn unhook() {
    let hook = HOOK.swap(0, Ordering::Relaxed);
    if hook != 0 {
        // SAFETY: 是 `SetWindowsHookExW` 回傳、還沒拆過的掛鉤
        unsafe { UnhookWindowsHookEx(hook) };
    }
}

unsafe extern "system" fn on_cbt(code: i32, wparam: usize, lparam: isize) -> isize {
    let hook = HOOK.load(Ordering::Relaxed);
    if code == HCBT_CREATEWND && hook != 0 {
        let created = wparam as isize;
        let main = MAIN_WINDOW.load(Ordering::Relaxed);
        let mut name = [0u16; 32];
        // SAFETY: 緩衝區長度照實給
        let len = unsafe { GetClassNameW(created, name.as_mut_ptr(), name.len() as i32) };
        let class = String::from_utf16_lossy(&name[..len.clamp(0, 32) as usize]);
        if main == 0 {
            if class == WINIT_CLASS {
                MAIN_WINDOW.store(created, Ordering::Relaxed);
            }
        } else if created != main && class == DRIVER_PROBE_CLASS {
            // 主視窗已經建完，下一個視窗正要建：先拆掛鉤，顯示時引起的事件就不會再進來
            unhook();
            // SAFETY: 視窗還在才動它；DC 用完就還，筆刷用完就刪
            unsafe {
                if IsWindow(main) != 0 {
                    ShowWindow(main, SW_SHOW);
                    SHOWN.store(main, Ordering::Relaxed);
                    let dc = GetDC(main);
                    if dc != 0 {
                        let mut area = Rect::default();
                        let brush = CreateSolidBrush(BACKGROUND.load(Ordering::Relaxed));
                        if brush != 0 {
                            if GetClientRect(main, &mut area) != 0 {
                                FillRect(dc, &area, brush);
                            }
                            DeleteObject(brush);
                        }
                        ReleaseDC(main, dc);
                    }
                }
            }
        }
    }
    // SAFETY: 照規定把事件往下傳
    unsafe { CallNextHookEx(hook, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn colorref_is_blue_green_red() {
        assert_eq!(super::colorref([0x12, 0x34, 0x56]), 0x0056_3412);
        assert_eq!(super::colorref([30, 30, 30]), 0x001E_1E1E);
    }

    #[test]
    fn the_hook_is_removed_again_and_can_be_asked_for_twice() {
        super::show_window_before_first_frame([30, 30, 30]);
        super::show_window_before_first_frame([200, 200, 200]);
        super::done();
        super::done();
        assert_eq!(super::HOOK.load(std::sync::atomic::Ordering::Relaxed), 0);
    }
}
