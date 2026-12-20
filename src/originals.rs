//! 保留原圖：任何存檔要蓋掉已經有的檔案前（簡單編輯的「存檔」、另存新檔選到已有的檔、
//! 進階面板的存檔），先把原檔複製一份到
//! `%APPDATA%\oculante\原圖\`，之後可以「復原成原圖」。一張圖只留最早那份。
//!
//! 備份的檔名是「完整路徑的雜湊_原檔名」：同名但在不同資料夾的圖分得開，
//! 打開資料夾也看得出是哪張。修改時間跟原檔一樣，復原時一起放回去。

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// 原圖放在哪個資料夾（不一定已經建好）
pub fn store_dir() -> Option<PathBuf> {
    // 測試會存檔蓋掉暫存的圖，不要把備份放進使用者真的原圖資料夾
    if cfg!(test) {
        return Some(std::env::temp_dir().join("oculante_test_原圖"));
    }
    dirs::config_dir().map(|d| d.join("oculante").join("原圖"))
}

/// 路徑的雜湊（FNV-1a），每次開程式都一樣。Windows 不分大小寫。
fn path_hash(path: &Path) -> u64 {
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut text = full.to_string_lossy().to_string();
    if cfg!(windows) {
        text = text.to_lowercase();
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// 這張圖的備份在哪裡（不一定存在）
pub fn backup_path(dir: &Path, image: &Path) -> PathBuf {
    let name = image
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    dir.join(format!("{:016x}_{name}", path_hash(image)))
}

/// 同一個路徑換了別張圖時，舊備份改成的名字：「雜湊_改名時間_檔名」，不會被當成這張的備份
fn older_backup_path(dir: &Path, image: &Path) -> PathBuf {
    let name = image
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    dir.join(format!("{:016x}_{now}_{name}", path_hash(image)))
}

/// 要覆蓋已經存在的檔案前呼叫（存檔、另存新檔選到已有的檔、進階面板存檔）：先留原圖。
/// 檔案還不存在就什麼都不做。留不了就回傳錯誤，這時不能覆蓋。
pub fn keep_before_overwrite(dest: &Path) -> Result<()> {
    if !dest.is_file() {
        return Ok(());
    }
    let dir = store_dir().context("找不到放原圖的資料夾")?;
    keep_original(&dir, dest)?;
    Ok(())
}

pub fn has_backup(dir: &Path, image: &Path) -> bool {
    backup_path(dir, image).is_file()
}

/// 存檔前呼叫：還沒有備份就複製一份，修改時間跟原檔一樣；已經有了就留著最早那份。
/// 複製失敗回傳錯誤，這時不能覆蓋原檔。回傳這次有沒有新備份。
pub fn keep_original(dir: &Path, image: &Path) -> Result<bool> {
    let backup = backup_path(dir, image);
    if backup.is_file() {
        // 我們存檔會放回原圖的修改時間，所以存過的檔案跟備份一樣時間。不一樣就是這個路徑
        // 換成了別張圖（或被別的程式改過）：舊備份改名留著，不刪，再備份現在這張。
        let time = crate::ui::simple_edit::modified_time;
        if time(image) == time(&backup) {
            return Ok(false);
        }
        let older = older_backup_path(dir, image);
        std::fs::rename(&backup, &older)
            .with_context(|| format!("沒辦法把舊的原圖備份改名成 {}", older.display()))?;
    }
    std::fs::create_dir_all(dir).with_context(|| format!("建不了 {}", dir.display()))?;
    // 先複製到暫存名字，完整了才改名，複製到一半的不會被當成原圖。
    // 暫存名字帶程式編號，同時開兩個 Oculante 也不會寫到同一個暫存檔。
    let partial = backup.with_extension(format!("partial{}", std::process::id()));
    let result = std::fs::copy(image, &partial)
        .map_err(anyhow::Error::from)
        .and_then(|_| {
            crate::ui::simple_edit::restore_modified_time(
                &partial,
                crate::ui::simple_edit::modified_time(image),
            );
            std::fs::rename(&partial, &backup)?;
            Ok(())
        });
    if let Err(e) = result {
        _ = std::fs::remove_file(&partial);
        return Err(e.context("沒辦法先把原圖複製一份"));
    }
    Ok(true)
}

/// 復原成原圖：備份寫回原檔（經過暫存檔，原檔的建立時間不變），修改時間放回原圖的，
/// 然後刪掉備份。
pub fn restore(dir: &Path, image: &Path) -> Result<()> {
    let backup = backup_path(dir, image);
    if !backup.is_file() {
        anyhow::bail!("找不到這張圖的原圖備份");
    }
    let time = crate::ui::simple_edit::modified_time(&backup);
    crate::ui::simple_edit::replace_file(image, |temp| {
        std::fs::copy(&backup, temp)?;
        crate::ui::simple_edit::restore_modified_time(temp, time);
        Ok(())
    })?;
    _ = crate::thumbnails::generate(image);
    std::fs::remove_file(&backup).context("原圖放回去了，但備份沒刪掉")?;
    Ok(())
}

/// 有幾張備份、一共多大（位元組）
pub fn usage(dir: &Path) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .fold((0, 0), |(n, size), m| (n + 1, size + m.len()))
}

/// 刪掉所有備份，回傳刪了幾個。只刪這個資料夾裡的檔案。
pub fn clear(dir: &Path) -> Result<usize> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(0);
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        if entry.metadata().is_ok_and(|m| m.is_file()) {
            std::fs::remove_file(entry.path())
                .with_context(|| format!("刪不掉 {}", entry.path().display()))?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// 給人看的大小
pub fn human_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1024. / 1024.;
    if mb >= 1024. {
        format!("{:.1} GB", mb / 1024.)
    } else if mb >= 0.1 || bytes == 0 {
        format!("{mb:.1} MB")
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn fresh(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(name);
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 存檔前留原圖；第二次存不換掉最早那份；復原後內容、修改時間都回來，備份刪掉
    #[test]
    fn the_first_original_is_kept_and_comes_back() {
        let root = fresh("oculante_test_originals");
        let store = root.join("原圖");
        let image = root.join("照片.jpg");
        std::fs::write(&image, b"first").unwrap();
        let taken = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        crate::ui::simple_edit::restore_modified_time(&image, Some(taken));

        assert!(!has_backup(&store, &image));
        assert!(keep_original(&store, &image).unwrap());
        assert!(has_backup(&store, &image));
        let backup = backup_path(&store, &image);
        assert!(backup.file_name().unwrap().to_string_lossy().ends_with("_照片.jpg"));
        assert_eq!(
            crate::ui::simple_edit::modified_time(&backup),
            Some(taken),
            "備份的修改時間跟原圖一樣"
        );

        // 存過一次（像存檔那樣換掉內容，修改時間沿用）
        crate::ui::simple_edit::write_replacing(&image, b"second").unwrap();
        crate::ui::simple_edit::restore_modified_time(&image, Some(taken));
        // 再存一次：還是最早那份
        assert!(!keep_original(&store, &image).unwrap());
        assert_eq!(std::fs::read(&backup).unwrap(), b"first");
        assert_eq!(usage(&store), (1, 5));

        restore(&store, &image).unwrap();
        assert_eq!(std::fs::read(&image).unwrap(), b"first");
        assert_eq!(crate::ui::simple_edit::modified_time(&image), Some(taken));
        assert!(!has_backup(&store, &image));
        assert_eq!(usage(&store), (0, 0));
        // 沒有備份時復原是錯誤，檔案不動
        assert!(restore(&store, &image).is_err());
        assert_eq!(std::fs::read(&image).unwrap(), b"first");
        _ = std::fs::remove_dir_all(&root);
    }

    /// 舊照片刪掉、同一個路徑放了新照片：新照片第一次存檔也要留原圖，舊備份改名留著不刪
    #[test]
    fn a_new_photo_at_the_same_path_gets_its_own_backup() {
        let root = fresh("oculante_test_originals_replaced");
        let store = root.join("原圖");
        let image = root.join("IMG_0001.jpg");
        std::fs::write(&image, b"old photo").unwrap();
        crate::ui::simple_edit::restore_modified_time(
            &image,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000)),
        );
        assert!(keep_original(&store, &image).unwrap());
        // 換成另一張，修改時間不同
        std::fs::remove_file(&image).unwrap();
        std::fs::write(&image, b"new photo").unwrap();
        crate::ui::simple_edit::restore_modified_time(
            &image,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
        );
        assert!(keep_original(&store, &image).unwrap(), "新照片有自己的備份");
        assert_eq!(std::fs::read(backup_path(&store, &image)).unwrap(), b"new photo");
        assert_eq!(usage(&store).0, 2, "舊的備份還在");
        // 沒有存檔用的暫存檔留下
        let names: Vec<String> = std::fs::read_dir(&store)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(names.iter().all(|n| !n.contains("partial")), "{names:?}");
        restore(&store, &image).unwrap();
        assert_eq!(std::fs::read(&image).unwrap(), b"new photo");
        _ = std::fs::remove_dir_all(&root);
    }

    /// 同名的圖在不同資料夾，各有各的備份
    #[test]
    fn same_names_in_other_folders_do_not_mix() {
        let root = fresh("oculante_test_originals_names");
        let store = root.join("原圖");
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("1.png"), b"A").unwrap();
        std::fs::write(b.join("1.png"), b"B").unwrap();
        keep_original(&store, &a.join("1.png")).unwrap();
        keep_original(&store, &b.join("1.png")).unwrap();
        assert_ne!(backup_path(&store, &a.join("1.png")), backup_path(&store, &b.join("1.png")));
        assert_eq!(usage(&store).0, 2);
        assert_eq!(clear(&store).unwrap(), 2);
        assert_eq!(usage(&store), (0, 0));
        // 圖本身沒被刪
        assert_eq!(std::fs::read(a.join("1.png")).unwrap(), b"A");
        _ = std::fs::remove_dir_all(&root);
    }

    /// 複製不了（原圖不見了、備份資料夾建不起來）就是錯誤，不留半個檔案
    #[test]
    fn a_failed_copy_is_an_error() {
        let root = fresh("oculante_test_originals_fail");
        let store = root.join("原圖");
        assert!(keep_original(&store, &root.join("不存在.jpg")).is_err());
        assert_eq!(usage(&store), (0, 0));
        // 備份資料夾的位置被一個檔案佔走
        let blocked = root.join("檔案");
        std::fs::write(&blocked, b"x").unwrap();
        let image = root.join("a.jpg");
        std::fs::write(&image, b"a").unwrap();
        assert!(keep_original(&blocked, &image).is_err());
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(human_size(0), "0.0 MB");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3.0 GB");
    }
}
