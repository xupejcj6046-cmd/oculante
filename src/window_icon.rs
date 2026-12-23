//! 視窗標題列和工作列的圖示，直接用 exe 裡那份多尺寸圖示。
//!
//! eframe 的 `with_icon` 只能給一張圖，系統再把它縮成 16、32 像素，整張素描縮下來會
//! 糊成一團。exe 裡的圖示（`res/icons/icon.ico`，build.rs 放進去的，編號 1）每種大小
//! 都有，小尺寸只取中間的十字星。這裡請系統照目前螢幕的縮放挑合適的大小設到視窗上。

#[link(name = "user32")]
unsafe extern "system" {
    fn LoadImageW(
        instance: isize,
        name: *const u16,
        kind: u32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> isize;
    fn SendMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
    fn IsWindow(window: isize) -> i32;
    fn GetDpiForWindow(window: isize) -> u32;
    fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
    fn EnumThreadWindows(
        thread: u32,
        each: unsafe extern "system" fn(isize, isize) -> i32,
        data: isize,
    ) -> i32;
    fn GetClassNameW(window: isize, name: *mut u16, len: i32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetCurrentThreadId() -> u32;
}

/// winit 給每個視窗用的類別名稱
const WINIT_CLASS: &str = "Window Class";

/// 這條執行緒上 winit 建的視窗都換上 exe 的圖示。在建立視窗的執行緒、視窗建好之後呼叫
/// （eframe 建 App 的時候就是）。
pub fn use_exe_icon_on_this_thread() {
    unsafe extern "system" fn each(window: isize, _: isize) -> i32 {
        let mut name = [0u16; 32];
        // SAFETY: 緩衝區長度照實給
        let len = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
        if String::from_utf16_lossy(&name[..len.clamp(0, 32) as usize]) == WINIT_CLASS {
            use_exe_icon(window);
        }
        1
    }
    // SAFETY: 只列這條執行緒自己的視窗，回呼函式整個程式期間都在
    unsafe { EnumThreadWindows(GetCurrentThreadId(), each, 0) };
}

const IMAGE_ICON: u32 = 1;
const LR_DEFAULTCOLOR: u32 = 0;
const WM_SETICON: u32 = 0x0080;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const SM_CXICON: i32 = 11;
const SM_CXSMICON: i32 = 49;
/// build.rs 的 `set_icon` 放進 exe 的圖示編號
const ICON_RESOURCE: usize = 1;
/// 一般螢幕（100%）的 DPI
const DEFAULT_DPI: u32 = 96;

/// 把 exe 裡的圖示設成 `window` 的小圖示（標題列）和大圖示（工作列、Alt+Tab）。
/// exe 裡沒有圖示（例如測試程式）就什麼都不做，留著原本的。
pub fn use_exe_icon(window: isize) {
    // SAFETY: 視窗還在才動它；傳 null 拿到的是這個 exe 自己，不用釋放；
    // 圖示名稱用編號（MAKEINTRESOURCE），不是字串指標
    unsafe {
        if window == 0 || IsWindow(window) == 0 {
            return;
        }
        let module = GetModuleHandleW(std::ptr::null());
        let dpi = match GetDpiForWindow(window) {
            0 => DEFAULT_DPI,
            dpi => dpi,
        };
        for (which, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let size = GetSystemMetricsForDpi(metric, dpi);
            let icon = LoadImageW(
                module,
                ICON_RESOURCE as *const u16,
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            );
            if icon != 0 {
                // 圖示要跟視窗一樣活到程式結束，所以不釋放
                SendMessageW(window, WM_SETICON, which, icon);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// ICO 檔裡每張圖的邊長（標頭寫 0 表示 256）
    fn sizes(ico: &[u8]) -> Vec<u32> {
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        (0..count)
            .map(|i| match ico[6 + i * 16] {
                0 => 256,
                w => u32::from(w),
            })
            .collect()
    }

    #[test]
    fn ci_icon_has_every_size_windows_asks_for() {
        let ico = include_bytes!("../res/icons/icon.ico");
        let sizes = sizes(ico);
        for wanted in [16, 20, 24, 32, 40, 48, 64, 256] {
            assert!(sizes.contains(&wanted), "沒有 {wanted} 像素：{sizes:?}");
        }
    }

    #[test]
    fn a_missing_window_is_left_alone() {
        super::use_exe_icon(0);
        // 測試執行緒沒有視窗，什麼都不會發生
        super::use_exe_icon_on_this_thread();
    }
}
