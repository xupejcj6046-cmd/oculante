//! Per-user Default Apps registration. No elevation or changes to the user's choices.
#[cfg(not(test))]
use anyhow::Context;
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND},
    System::Registry::*,
};

#[cfg(not(test))]
use windows_sys::Win32::UI::Shell::*;
const ID: &str = "Oculante.Focus";
const PROG: &str = "Oculante.Focus.Image.1";
const ROOT: &str = r"Software\Oculante.Focus";
/// 圖片檔的圖示：Windows 內建的一般圖片圖示
const FILE_ICON: &str = r"%SystemRoot%\System32\imageres.dll,-72";
/// 舊版登記的程式名稱和圖片類型名稱（zhtw.6 以前、zhtw.7）。換新版後，這些舊值還是
/// 算本工具寫的，可以照常重新登記或移除，不會被當成別的程式的登記。
const OLD_NAMES: &[(&str, &str)] = &[
    ("Oculante 看圖", "Oculante 圖片"),
    ("阿梓看圖", "阿梓看圖 圖片"),
];
const APPS: &str = r"Software\RegisteredApplications";
const CLASSES: &str = r"Software\Classes";
const TYPES: &[&str] = &[
    "jpg", "jpeg", "jfif", "png", "webp", "gif", "bmp", "tif", "tiff", "ico", "avif", "jxl",
    "heic", "heif", "hif", "qoi",
];

fn formats() -> impl Iterator<Item = &'static str> {
    TYPES
        .iter()
        .copied()
        .filter(|ext| crate::utils::SUPPORTED_EXTENSIONS.contains(ext))
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
#[derive(Clone, PartialEq, Debug)]
struct Value(u32, Vec<u8>);
impl Value {
    fn text(s: &str) -> Self {
        Self(
            REG_SZ,
            wide(s).into_iter().flat_map(u16::to_le_bytes).collect(),
        )
    }
    /// 含 %SystemRoot% 這類變數的字串，Windows 讀的時候才展開
    fn expand(s: &str) -> Self {
        Self(REG_EXPAND_SZ, Self::text(s).1)
    }
    fn string(&self) -> Result<String> {
        ensure!(
            self.0 == REG_SZ && self.1.len().is_multiple_of(2) && self.1.ends_with(&[0, 0]),
            "登記資料格式異常，已保留原值"
        );
        let units = self.1[..self.1.len() - 2]
            .chunks_exact(2)
            .map(|x| u16::from_le_bytes([x[0], x[1]]))
            .collect::<Vec<_>>();
        Ok(String::from_utf16(&units)?)
    }
}
type Field = (String, String);
type Plan = BTreeMap<Field, Value>;
/// 這一版要寫的登記
fn layout(exe: &str) -> Result<Plan> {
    let type_name = format!("{} 圖片", crate::utils::APP_NAME);
    layout_as(exe, crate::utils::APP_NAME, &type_name, Value::expand(FILE_ICON))
}
/// 這個路徑可能由各版寫下的登記：舊名稱、zhtw.7 以前圖片檔用程式圖示
fn known(exe: &str) -> Result<Vec<Plan>> {
    let exe_icon = Value::text(&format!("\"{exe}\",0"));
    let mut plans = vec![layout(exe)?];
    let type_name = format!("{} 圖片", crate::utils::APP_NAME);
    for (name, kind) in [(crate::utils::APP_NAME, type_name.as_str())]
        .into_iter()
        .chain(OLD_NAMES.iter().copied())
    {
        for icon in [Value::expand(FILE_ICON), exe_icon.clone()] {
            plans.push(layout_as(exe, name, kind, icon)?);
        }
    }
    Ok(plans)
}
fn layout_as(exe: &str, name: &str, type_name: &str, file_icon: Value) -> Result<Plan> {
    ensure!(
        std::path::Path::new(exe).is_absolute()
            && !exe.contains(['"', '\0'])
            && exe.to_ascii_lowercase().ends_with(".exe"),
        "程式路徑無效"
    );
    let mut items = Plan::new();
    let capabilities = format!(r"{ROOT}\Capabilities");
    let prog = format!(r"{CLASSES}\{PROG}");
    let icon = format!("\"{exe}\",0");
    let mut put = |key: &str, name: &str, s: &str| {
        items.insert((key.to_owned(), name.to_owned()), Value::text(s));
    };
    put(ROOT, "ViewerPath", exe);
    put(APPS, ID, &capabilities);
    put(&capabilities, "ApplicationName", name);
    put(
        &capabilities,
        "ApplicationDescription",
        "快速瀏覽、裁切與編輯圖片",
    );
    put(&capabilities, "ApplicationIcon", &icon);
    put(&prog, "", type_name);
    put(
        &format!(r"{prog}\shell\open\command"),
        "",
        &format!("\"{exe}\" \"%1\""),
    );
    for ext in formats() {
        put(
            &format!(r"{capabilities}\FileAssociations"),
            &format!(".{ext}"),
            PROG,
        );
    }
    // 圖片檔用 Windows 一般的圖片圖示，不用程式圖示（插畫縮成檔案圖示看不清楚）
    items.insert((format!(r"{prog}\DefaultIcon"), String::new()), file_icon);
    for ext in formats() {
        items.insert(
            (
                format!(r"{CLASSES}\.{ext}\OpenWithProgids"),
                PROG.to_owned(),
            ),
            Value(REG_NONE, vec![]),
        );
    }
    Ok(items)
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
fn ok(status: u32) -> Result<()> {
    if status != 0 {
        return Err(std::io::Error::from_raw_os_error(status as i32).into());
    }
    Ok(())
}
fn absent(status: u32) -> bool {
    matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
}
#[derive(Default)]
struct Registry {
    #[cfg(test)]
    prefix: String,
    #[cfg(test)]
    fail_at: Option<usize>,
}
impl Registry {
    fn key(&self, path: &str) -> Vec<u16> {
        #[cfg(test)]
        return wide(&format!(r"{}\{}", self.prefix, path));
        #[cfg(not(test))]
        wide(path)
    }
    fn open(&self, path: &str, access: u32) -> Result<Option<Key>> {
        let mut raw = null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                self.key(path).as_ptr(),
                0,
                access,
                &mut raw,
            )
        };
        if absent(rc) {
            return Ok(None);
        }
        ok(rc)?;
        Ok(Some(Key(raw)))
    }
    fn get(&self, (path, name): &Field) -> Result<Option<Value>> {
        let Some(key) = self.open(path, KEY_QUERY_VALUE)? else {
            return Ok(None);
        };
        let name = wide(name);
        let (mut ty, mut size) = (0, 0);
        let rc = unsafe {
            RegQueryValueExW(key.0, name.as_ptr(), null(), &mut ty, null_mut(), &mut size)
        };
        if absent(rc) {
            return Ok(None);
        }
        ok(rc)?;
        ensure!(size <= 131072, "登記資料過大，沒有變更");
        let mut data = vec![0u8; size as usize];
        ok(unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                null(),
                &mut ty,
                data.as_mut_ptr(),
                &mut size,
            )
        })?;
        data.truncate(size as usize);
        Ok(Some(Value(ty, data)))
    }
    fn set(&self, (path, name): &Field, value: Option<&Value>) -> Result<()> {
        let name = wide(name);
        if let Some(v) = value {
            let mut raw = null_mut();
            ok(unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    self.key(path).as_ptr(),
                    0,
                    null(),
                    0,
                    KEY_SET_VALUE,
                    null(),
                    &mut raw,
                    null_mut(),
                )
            })?;
            let key = Key(raw);
            ok(unsafe {
                RegSetValueExW(key.0, name.as_ptr(), 0, v.0, v.1.as_ptr(), v.1.len() as u32)
            })?;
        } else if let Some(key) = self.open(path, KEY_SET_VALUE)? {
            let status = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
            if !absent(status) {
                ok(status)?;
            }
        }
        Ok(())
    }
    // Only prune empty keys in our two private namespaces, never a shared class.
    fn prune(&self, plan: &Plan) {
        let mut keys = std::collections::BTreeSet::<&str>::new();
        let prog = format!(r"{CLASSES}\{PROG}");
        for (path, _) in plan.keys() {
            let mut p = path.as_str();
            while p.starts_with(ROOT) || p.starts_with(&prog) {
                keys.insert(p);
                p = p.rsplit_once('\\').unwrap().0;
            }
        }
        for path in keys.into_iter().rev() {
            let Ok(Some(k)) = self.open(path, KEY_QUERY_VALUE) else {
                continue;
            };
            let (mut children, mut values) = (0, 0);
            let status = unsafe {
                RegQueryInfoKeyW(
                    k.0,
                    null_mut(),
                    null_mut(),
                    null(),
                    &mut children,
                    null_mut(),
                    null_mut(),
                    &mut values,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if status == 0 && children == 0 && values == 0 {
                unsafe {
                    RegDeleteKeyW(HKEY_CURRENT_USER, self.key(path).as_ptr());
                }
            }
        }
    }
    fn registered(&self) -> Result<Option<String>> {
        self.get(&(ROOT.to_owned(), "ViewerPath".to_owned()))?
            .map(|v| v.string())
            .transpose()
    }
    /// 使用者在 Windows 選了這個程式才算使用中。新版 Windows 11 記在 UserChoiceLatest，
    /// 舊版記在 UserChoice。沒選過時系統會拿唯一登記的程式充數，那不算，不然永遠移不掉。
    fn in_use(&self, ext: &str) -> Result<bool> {
        let base = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.{ext}");
        for key in [r"UserChoice", r"UserChoiceLatest\ProgId"] {
            if let Some(v) = self.get(&(format!(r"{base}\{key}"), "ProgId".to_owned()))?
                && v.string()?.eq_ignore_ascii_case(PROG)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    // Validate every value before writing. A moved portable install may update
    // its own path, but foreign data or partial changes must not be overwritten.
    fn change(&self, exe: Option<&str>) -> Result<bool> {
        let existing = self.registered()?;
        if existing.is_none() && exe.is_none() {
            return Ok(false);
        }
        let olds = existing.as_deref().map(known).transpose()?.unwrap_or_default();
        let old = olds.first().cloned().unwrap_or_default();
        let new = exe.map(layout).transpose()?.unwrap_or_default();
        if exe.is_none() {
            for ext in formats() {
                ensure!(
                    !self.in_use(ext)?,
                    ".{ext} 仍由 Oculante 開啟。請先到 Windows 選擇其他預設程式，再重設。"
                );
            }
        }
        let plan = if exe.is_some() { &new } else { &old };
        let mut changes = Vec::new();
        for key in plan.keys() {
            let current = self.get(key)?;
            ensure!(
                current.is_none() || olds.iter().any(|o| current.as_ref() == o.get(key)),
                "已有不同的 Windows 登記，已保留原設定。"
            );
            if current.as_ref() != new.get(key) {
                changes.push((key, current));
            }
        }
        // Publish the app entry last. On removal, withdraw it before the handler.
        changes.sort_by_key(|((p, _), _)| if exe.is_some() { p == APPS } else { p != APPS });
        for (i, (field, before)) in changes.iter().enumerate() {
            let change = || -> Result<()> {
                #[cfg(test)]
                if self.fail_at == Some(i) {
                    anyhow::bail!("simulated failure");
                }
                ensure!(&self.get(field)? == before, "設定已由其他程式變更");
                self.set(field, new.get(*field))
            };
            if let Err(e) = change() {
                let mut restored = true;
                for (k, v) in changes[..i].iter().rev() {
                    match self.get(k) {
                        Ok(actual) if actual.as_ref() == new.get(*k) => {
                            restored &= self.set(k, v.as_ref()).is_ok()
                        }
                        _ => restored = false,
                    }
                }
                if old.is_empty() {
                    self.prune(&new);
                }
                ensure!(
                    restored,
                    "部分登記無法復原，請檢查 Windows 預設應用程式。原因為 {e}"
                );
                return Err(e.context("沒有完成變更，已回復原登記"));
            }
        }
        if new.is_empty() {
            self.prune(&old);
        }
        Ok(!changes.is_empty())
    }
}

#[cfg(not(test))]
fn apply(register: bool) -> Result<String> {
    let registry = Registry::default();
    let path = std::env::current_exe()?;
    let name = path.to_str().context("無法讀取程式路徑")?;
    let changed = registry.change(register.then_some(name))?;
    if changed {
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null());
        }
    }
    if !register {
        return Ok(if changed {
            "已移除本工具的格式登記。其他程式與看圖設定保持原樣。"
        } else {
            "目前沒有需要移除的格式登記。"
        }
        .into());
    }
    let page = format!("ms-settings:defaultapps?registeredAppUser={ID}");
    if open::that(page).is_err() && open::that("ms-settings:defaultapps").is_err() {
        return Ok("已登記。請開啟 Windows 設定 → 應用程式 → 預設應用程式，搜尋 Oculante。".into());
    }
    Ok(format!(
        "已登記 {} 種格式。請在 Windows 確認預設程式，若未直接跳轉請搜尋 Oculante。",
        formats().count()
    ))
}
#[cfg(test)]
fn apply(_: bool) -> Result<String> {
    anyhow::bail!("Tests must use an isolated registry")
}

pub(crate) fn settings(ui: &mut egui::Ui) {
    #[derive(Default, Clone)]
    struct Status {
        confirm: bool,
        feedback: Option<(bool, String)>,
    }
    let id = ui.make_persistent_id("image_file_associations");
    let mut status = ui
        .data_mut(|d| d.get_temp::<Status>(id))
        .unwrap_or_default();
    ui.strong("Windows 圖片關聯");
    ui.label("加入「開啟檔案方式」清單，再由你在 Windows 確認預設程式。");
    ui.horizontal_wrapped(|ui| {
        if ui
            .button("一鍵關聯圖片")
            .on_hover_text("只登記目前帳戶，免系統管理員權限")
            .clicked()
        {
            status.confirm = false;
            status.feedback = Some(match apply(true) {
                Ok(s) => (true, s),
                Err(e) => (false, format!("{e:#}")),
            });
        }
        if ui.button("重設關聯").clicked() {
            status.feedback = None;
            status.confirm = true;
        }
        if ui.link("Windows 預設應用程式").clicked() {
            status.confirm = false;
            if let Err(e) = open::that("ms-settings:defaultapps") {
                status.feedback = Some((false, format!("無法開啟 Windows 設定。{e}")));
            }
        }
    });
    if status.confirm {
        ui.label("移除這裡新增的格式登記？不會清除看圖偏好，也不會代選其他預設程式。");
        ui.horizontal(|ui| {
            if ui.button("確定移除登記").clicked() {
                status.confirm = false;
                status.feedback = Some(match apply(false) {
                    Ok(s) => (true, s),
                    Err(e) => (false, format!("{e:#}")),
                });
            }
            if ui.button("取消").clicked() {
                status.confirm = false;
            }
        });
    }
    if let Some((ok, message)) = &status.feedback {
        if *ok {
            ui.label(message.as_str());
        } else {
            ui.strong(message.as_str());
        }
    }
    ui.collapsing(format!("查看 {} 種格式", formats().count()), |ui| {
        ui.label(
            formats()
                .map(|s| format!(".{s}"))
                .collect::<Vec<_>>()
                .join("  "),
        );
    });
    ui.data_mut(|d| d.insert_temp(id, status));
    ui.separator();
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXE: &str = r"C:\看圖 測試\oculante.exe";
    fn isolated() -> Registry {
        static INDEX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let prefix = format!(
            r"Software\OculanteTest_{}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            INDEX.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let mut raw = null_mut();
        let mut disposition = 0;
        ok(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(&prefix).as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                null(),
                &mut raw,
                &mut disposition,
            )
        })
        .unwrap();
        let _key = Key(raw);
        assert_eq!(disposition, REG_CREATED_NEW_KEY);
        Registry {
            prefix,
            fail_at: None,
        }
    }
    impl Drop for Registry {
        fn drop(&mut self) {
            if self.prefix.starts_with(r"Software\OculanteTest_")
                && self.prefix.matches('\\').count() == 1
            {
                unsafe {
                    RegDeleteTreeW(HKEY_CURRENT_USER, wide(&self.prefix).as_ptr());
                }
            }
        }
    }
    fn check(r: &Registry, exe: Option<&str>) {
        for (key, val) in layout(exe.unwrap_or(EXE)).unwrap() {
            assert_eq!(r.get(&key).unwrap(), exe.map(|_| val), "{key:?}");
        }
    }
    #[test]
    fn quote_paths_and_limit_formats() {
        let plan = layout(EXE).unwrap();
        assert_eq!(
            plan[&(
                format!(r"{CLASSES}\{PROG}\shell\open\command"),
                String::new()
            )]
                .string()
                .unwrap(),
            format!(r#""{EXE}" "%1""#)
        );
        // 圖片檔用一般的圖片圖示，程式本身才用 exe 的圖示
        let text = |key: String, name: &str| plan[&(key, name.to_owned())].string().unwrap();
        assert_eq!(
            plan[&(format!(r"{CLASSES}\{PROG}\DefaultIcon"), String::new())],
            Value(
                REG_EXPAND_SZ,
                Value::text(r"%SystemRoot%\System32\imageres.dll,-72").1
            )
        );
        assert_eq!(
            text(format!(r"{ROOT}\Capabilities"), "ApplicationIcon"),
            format!(r#""{EXE}",0"#)
        );
        assert!(plan.keys().all(|(path, _)| !path.contains("UserChoice")));
        assert!(formats().all(|e| crate::utils::SUPPORTED_EXTENSIONS.contains(&e)));
        assert!(layout("invalid.exe").is_err());
        assert!(layout("C:\\x\".exe").is_err());
    }
    #[test]
    fn new_existing_moved_and_reset() {
        let r = isolated();
        assert!(!r.change(None).unwrap());
        assert!(r.change(Some(EXE)).unwrap());
        check(&r, Some(EXE));
        assert!(!r.change(Some(EXE)).unwrap());
        let moved = r"D:\工具\檢視 程式.exe";
        assert!(r.change(Some(moved)).unwrap());
        check(&r, Some(moved));
        assert!(r.change(None).unwrap());
        check(&r, None);
        assert!(!r.change(None).unwrap());
    }
    #[test]
    fn rollback_install_and_reset() {
        let mut r = isolated();
        r.fail_at = Some(11);
        assert!(r.change(Some(EXE)).is_err());
        check(&r, None);
        r.fail_at = None;
        r.change(Some(EXE)).unwrap();
        r.fail_at = Some(29);
        assert!(r.change(None).is_err());
        check(&r, Some(EXE));
    }
    #[test]
    fn keeps_foreign_values_and_default() {
        let r = isolated();
        let others = [
            (
                format!(r"{CLASSES}\.jpg\OpenWithProgids"),
                "Foreign".to_string(),
            ),
            (format!(r"{CLASSES}\.jpg"), String::new()),
            (APPS.into(), "ForeignApp".to_string()),
            (ROOT.into(), "Other".to_string()),
        ];
        for k in &others {
            r.set(k, Some(&Value::text("untouched"))).unwrap();
        }
        r.change(Some(EXE)).unwrap();
        let choice = (
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.webp\UserChoice".into(),
            "ProgId".into(),
        );
        r.set(&choice, Some(&Value::text(PROG))).unwrap();
        assert!(r.change(None).is_err());
        check(&r, Some(EXE));
        r.set(&choice, Some(&Value::text("Foreign"))).unwrap();
        let latest = (
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.qoi\UserChoiceLatest\ProgId".into(),
            "ProgId".into(),
        );
        r.set(&latest, Some(&Value::text(PROG))).unwrap();
        assert!(r.change(None).is_err());
        check(&r, Some(EXE));
        r.set(&latest, Some(&Value::text("Foreign"))).unwrap();
        r.change(None).unwrap();
        check(&r, None);
        for k in &others {
            assert_eq!(r.get(k).unwrap(), Some(Value::text("untouched")));
        }
        assert_eq!(r.get(&choice).unwrap(), Some(Value::text("Foreign")));
    }
    /// zhtw.7 以前登記的（舊名稱、圖片檔用程式圖示）換新版後照樣能重新登記、移除
    #[test]
    fn older_registrations_update_and_reset() {
        let old_exe = r"D:\工具\AzuViewer.exe";
        let exe_icon = Value::text(&format!("\"{old_exe}\",0"));
        for (name, kind) in OLD_NAMES.iter().copied() {
            for reset in [false, true] {
                let r = isolated();
                for (key, val) in layout_as(old_exe, name, kind, exe_icon.clone()).unwrap() {
                    r.set(&key, Some(&val)).unwrap();
                }
                if reset {
                    assert!(r.change(None).unwrap(), "{name}");
                    check(&r, None);
                } else {
                    assert!(r.change(Some(EXE)).unwrap(), "{name}");
                    check(&r, Some(EXE));
                }
            }
        }
        // 舊版的值以外，被別的程式改過的還是不動
        let r = isolated();
        for (key, val) in layout_as(old_exe, "阿梓看圖", "阿梓看圖 圖片", exe_icon).unwrap() {
            r.set(&key, Some(&val)).unwrap();
        }
        let kind = (format!(r"{CLASSES}\{PROG}"), String::new());
        r.set(&kind, Some(&Value::text("別的程式"))).unwrap();
        assert!(r.change(Some(EXE)).is_err());
        assert_eq!(r.get(&kind).unwrap(), Some(Value::text("別的程式")));
    }
    #[test]
    fn refuse_conflicting_registration() {
        let r = isolated();
        let k = (APPS.into(), ID.into());
        r.set(&k, Some(&Value::text("other app"))).unwrap();
        assert!(r.change(Some(EXE)).is_err());
        assert_eq!(r.get(&k).unwrap(), Some(Value::text("other app")));
        assert_eq!(r.registered().unwrap(), None);
    }
}
