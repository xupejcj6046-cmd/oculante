//! 開啟時查公開倉庫有沒有新版。只提示、不下載不安裝。
//!
//! 每天最多查一次，在背景執行，最多等 5 秒，查不到就算了，不影響開圖。
//! 先讀 `releases/latest` 跳轉到哪個 tag（只讀回應標頭，不跟著跳），不用 GitHub API：
//! 沒登入的 API 每個 IP 每小時只能查 60 次，同一個網路的人多就會查不到。
//! 跳轉看不懂（例如沒有標成 Latest 的 Release）才改讀 API 的 Release 清單，自己挑最新的。

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

/// 這一版的編號，tag 是 `v{Cargo 版本}-zhtw.{FORK_BUILD}`。發新版時要跟著改。
pub const FORK_BUILD: u32 = 8;
/// 只查自己的公開分支，不查原作者的倉庫
pub const RELEASES_API: &str =
    "https://api.github.com/repos/xupejcj6046-cmd/oculante/releases?per_page=100";
/// 最新版（標成 Latest 的 Release）的網址，GitHub 會跳轉到 `releases/tag/{tag}`
pub const LATEST_PAGE: &str = "https://github.com/xupejcj6046-cmd/oculante/releases/latest";
const RELEASE_PAGE: &str = "https://github.com/xupejcj6046-cmd/oculante/releases/tag/";
/// 跳轉網址也可能只寫路徑
const RELEASE_PATH: &str = "/xupejcj6046-cmd/oculante/releases/tag/";
/// 兩次查詢至少隔一天
pub const CHECK_INTERVAL_SECS: i64 = 24 * 60 * 60;
/// 整個查詢最多等多久
pub const TIMEOUT: Duration = Duration::from_secs(5);
/// 開圖優先，程式開好幾秒後才查
pub const START_DELAY: Duration = Duration::from_secs(3);
/// 開始查時先佔住這麼久，別的視窗不會同時查；沒查完就關掉程式，過了這段時間下次開會再查
pub const RESERVE_SECS: i64 = 120;
/// 回應最多讀這麼多，GitHub 的清單遠小於這個數
const MAX_BODY: usize = 2 * 1024 * 1024;

/// `1.0.0-rc.4-zhtw.6` 這種版本：先比官方版本，再比 zhtw 的編號
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ForkVersion {
    base: semver::Version,
    build: u32,
}

impl ForkVersion {
    pub fn label(&self) -> String {
        format!("{}-zhtw.{}", self.base, self.build)
    }
}

/// 這個程式自己的版本
pub fn current() -> ForkVersion {
    ForkVersion {
        base: semver::Version::parse(env!("CARGO_PKG_VERSION"))
            .unwrap_or_else(|_| semver::Version::new(0, 0, 0)),
        build: FORK_BUILD,
    }
}

/// 讀 `v1.0.0-rc.4-zhtw.6`。格式不對就當作不認得，不提示
pub fn parse_tag(tag: &str) -> Option<ForkVersion> {
    let tag = tag.trim();
    let rest = tag.strip_prefix('v').unwrap_or(tag);
    let (base, build) = rest.rsplit_once("-zhtw.")?;
    if build.is_empty() || !build.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let build: u32 = build.parse().ok()?;
    let base = semver::Version::parse(base).ok()?;
    // 只認一般的版本號，帶 + 的建置資訊不算
    if !base.build.is_empty() {
        return None;
    }
    Some(ForkVersion { base, build })
}

/// 查到的新版
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: ForkVersion,
    pub tag: String,
}

impl Release {
    /// Release 頁的網址。用讀過的 tag 自己組，不直接開回應裡給的網址
    pub fn url(&self) -> String {
        format!("{RELEASE_PAGE}{}", self.tag)
    }
}

/// 從 Release 清單挑版本最新的一個。草稿和看不懂的 tag 跳過
pub fn newest_release(body: &str) -> Result<Option<Release>, String> {
    let json: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("回應不是 JSON：{e}"))?;
    let Some(list) = json.as_array() else {
        let msg = json.get("message").and_then(|m| m.as_str()).unwrap_or("格式不對");
        return Err(format!("GitHub 回應：{msg}"));
    };
    let mut best: Option<Release> = None;
    for item in list {
        // 跟 `releases/latest` 一樣只看正式版：草稿和預先發行版都不提示
        let flag = |name: &str| item.get(name).and_then(|d| d.as_bool()).unwrap_or(false);
        if flag("draft") || flag("prerelease") {
            continue;
        }
        let Some(tag) = item.get("tag_name").and_then(|t| t.as_str()) else {
            continue;
        };
        let Some(version) = parse_tag(tag) else {
            continue;
        };
        if best.as_ref().is_none_or(|b| version > b.version) {
            best = Some(Release {
                version,
                tag: tag.trim().to_string(),
            });
        }
    }
    Ok(best)
}

/// 從 `releases/latest` 的回應讀出最新版：要是跳轉，而且跳到這個倉庫的某個 tag 頁
pub fn release_from_redirect(status: u32, location: Option<&str>) -> Result<Release, String> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(format!("GitHub 回 HTTP {status}，不是跳轉"));
    }
    let location = location
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .ok_or("跳轉沒有網址")?;
    let tag = location
        .strip_prefix(RELEASE_PAGE)
        .or_else(|| location.strip_prefix(RELEASE_PATH))
        .ok_or_else(|| format!("跳到別的地方：{location}"))?;
    // tag 只會有英數字、點和減號；帶 ? # % / 的都不認
    if tag.is_empty()
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(format!("跳轉網址的 tag 看不懂：{tag}"));
    }
    let version = parse_tag(tag).ok_or_else(|| format!("tag 格式不對：{tag}"))?;
    Ok(Release {
        version,
        tag: tag.to_string(),
    })
}

/// 查最新版：先讀跳轉（`head` 回傳狀態碼和 Location）。連不上就算失敗，隔天再查；
/// 有回應但看不懂才改讀 API 的清單（`api` 回傳清單內容）
pub fn lookup(
    head: impl FnOnce() -> Result<(u32, Option<String>), String>,
    api: impl FnOnce() -> Result<String, String>,
) -> Result<Option<Release>, String> {
    let (status, location) = head()?;
    match release_from_redirect(status, location.as_deref()) {
        Ok(release) => Ok(Some(release)),
        Err(why) => {
            log::info!("查新版：{why}，改讀 Release 清單");
            api()
                .and_then(|body| newest_release(&body))
                .map_err(|e| format!("{why}；改讀 Release 清單也失敗：{e}"))
        }
    }
}

/// 還沒過 `deadline` 才呼叫 `f`，給它剩下的時間；已經過了就不呼叫，直接算逾時
pub fn before<T>(
    deadline: std::time::Instant,
    f: impl FnOnce(Duration) -> Result<T, String>,
) -> Result<T, String> {
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    if left.is_zero() {
        return Err("逾時".into());
    }
    f(left)
}

/// 該不該查：有開設定、而且離上次超過一天（時鐘被調回去也重查）
pub fn due(enabled: bool, now: i64, last_check: i64) -> bool {
    enabled && (now - last_check >= CHECK_INTERVAL_SECS || now < last_check)
}

/// 開始查時記下的「上次查的時間」：等於只佔住 RESERVE_SECS 秒，查完再改成真的時間
pub fn reserve(now: i64) -> i64 {
    now - CHECK_INTERVAL_SECS + RESERVE_SECS
}

/// 已知的最新 tag 比這一版新，就回傳它
pub fn newer_tag(latest: Option<&str>) -> Option<Release> {
    let tag = latest?;
    let version = parse_tag(tag)?;
    (version > current()).then(|| Release {
        version,
        tag: tag.trim().to_string(),
    })
}

/// 背景查詢的結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 查到了，清單裡最新的那一版（可能沒有任何看得懂的版本）
    Checked(Option<Release>),
    /// 網路錯誤、逾時或回應看不懂，下次再說
    Failed(String),
    /// 還沒送出就關掉了查新版
    Cancelled,
}

/// 呼叫 `fetch` 拿 Release 清單，最多等 `timeout`（測試用，程式裡改用 `lookup`）
#[cfg(test)]
pub fn run_check<F>(fetch: F, timeout: Duration) -> Outcome
where
    F: FnOnce() -> Result<String, String> + Send + 'static,
{
    run_lookup(move || fetch().and_then(|body| newest_release(&body)), timeout)
}

/// 呼叫 `find` 查最新版，最多等 `timeout`。逾時就不等了，`find` 自己在背景收尾
pub fn run_lookup<F>(find: F, timeout: Duration) -> Outcome
where
    F: FnOnce() -> Result<Option<Release>, String> + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        _ = tx.send(find());
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(release)) => Outcome::Checked(release),
        Ok(Err(e)) => Outcome::Failed(e),
        Err(mpsc::RecvTimeoutError::Timeout) => Outcome::Failed("逾時".into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Outcome::Failed("查詢中斷".into()),
    }
}

/// 上次查的時間和查到的 tag。另存一個小檔，開始查就馬上寫，
/// 同時開好幾個看圖視窗也不會各查一次，結束時也不會被別的視窗蓋回舊時間
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Stamp {
    pub last_check: i64,
    pub latest_tag: Option<String>,
}

pub fn stamp_path() -> Option<std::path::PathBuf> {
    dirs::data_local_dir().map(|d| d.join("oculante").join("update_check.json"))
}

/// 讀不到、壞掉都當作沒查過
pub fn load_stamp(path: Option<&std::path::Path>) -> Stamp {
    path.and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_stamp(path: Option<&std::path::Path>, stamp: &Stamp) {
    let Some(path) = path else { return };
    if let Some(dir) = path.parent() {
        _ = std::fs::create_dir_all(dir);
    }
    // 先寫暫存檔再換掉，別的視窗不會讀到寫一半的檔
    if let Ok(json) = serde_json::to_vec_pretty(stamp) {
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, path).is_err() {
            _ = std::fs::remove_file(&tmp);
        }
    }
}

/// 現在時間（Unix 秒）
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 在背景查 GitHub，查完叫畫面重畫一次。`delayed` 是開程式時自動查，先讓開圖跑完
/// `cancel` 設成 true 就不送出（等待開圖的這幾秒內關掉查新版）
pub fn spawn(
    ctx: egui::Context,
    delayed: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Receiver<Outcome> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if delayed {
            std::thread::sleep(START_DELAY);
        }
        let outcome = if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            Outcome::Cancelled
        } else {
            // 讀跳轉和改讀清單共用 TIMEOUT：讀跳轉用掉的時間，改讀清單就少等這麼久，
            // 已經逾時就不再送出請求
            let deadline = std::time::Instant::now() + TIMEOUT;
            run_lookup(
                move || {
                    lookup(
                        || head(LATEST_PAGE, TIMEOUT),
                        || before(deadline, |left| fetch(RELEASES_API, left)),
                    )
                },
                TIMEOUT,
            )
        };
        log::info!("查新版：{outcome:?}");
        _ = tx.send(outcome);
        ctx.request_repaint();
    });
    rx
}

/// 下載一個網址的內容。只在 Windows 用系統內建的 WinHTTP，不另外帶網路套件
#[cfg(windows)]
pub fn fetch(url: &str, timeout: Duration) -> Result<String, String> {
    winhttp::get(url, timeout)
}

#[cfg(not(windows))]
pub fn fetch(_url: &str, _timeout: Duration) -> Result<String, String> {
    Err("這個系統沒有查新版".into())
}

/// 只讀一個網址的回應標頭：狀態碼和跳轉網址（Location），不跟著跳轉、不讀內容
#[cfg(windows)]
pub fn head(url: &str, timeout: Duration) -> Result<(u32, Option<String>), String> {
    winhttp::head(url, timeout)
}

#[cfg(not(windows))]
pub fn head(_url: &str, _timeout: Duration) -> Result<(u32, Option<String>), String> {
    Err("這個系統沒有查新版".into())
}

#[cfg(windows)]
mod winhttp {
    use super::MAX_BODY;
    use std::ffi::c_void;
    use std::time::Duration;
    use windows_sys::Win32::Networking::WinHttp::*;

    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn last_error(what: &str) -> String {
        let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        let why = match code {
            12002 => "逾時".to_string(),
            12007 => "找不到主機".to_string(),
            12029 => "連不上".to_string(),
            12030 | 12152 => "連線中斷".to_string(),
            12175 | 12044 | 12045 | 12057 => "安全連線失敗".to_string(),
            _ => format!("錯誤碼 {code}"),
        };
        format!("{what}失敗：{why}")
    }

    /// 只接受 http(s)://主機[:埠]/路徑
    fn split_url(url: &str) -> Option<(bool, String, u16, String)> {
        let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else {
            (false, url.strip_prefix("http://")?)
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (authority, if secure { 443 } else { 80 }),
        };
        if host.is_empty() {
            return None;
        }
        Some((secure, host.to_string(), port, path.to_string()))
    }

    /// 送出的請求。三個代號要一起留著請求才能用；先關請求、再關連線和工作階段
    struct Opened {
        request: Handle,
        _connect: Handle,
        _session: Handle,
        status: u32,
    }

    /// 送出請求、等到回應標頭。`follow` 是 false 就不跟著跳轉，拿到的是跳轉本身
    fn open(
        url: &str,
        timeout: Duration,
        method: &str,
        headers: &str,
        follow: bool,
    ) -> Result<Opened, String> {
        let (secure, host, port, path) = split_url(url).ok_or("網址格式不對")?;
        let ms = timeout.as_millis().clamp(1, i32::MAX as u128) as i32;
        unsafe {
            let agent = wide("oculante-zhtw-update-check");
            let session = Handle(WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            ));
            if session.0.is_null() {
                return Err(last_error("開啟連線"));
            }
            WinHttpSetTimeouts(session.0, ms, ms, ms, ms);
            let host_w = wide(&host);
            let connect = Handle(WinHttpConnect(session.0, host_w.as_ptr(), port, 0));
            if connect.0.is_null() {
                return Err(last_error("連線"));
            }
            let verb = wide(method);
            let path_w = wide(&path);
            let request = Handle(WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                if secure { WINHTTP_FLAG_SECURE } else { 0 },
            ));
            if request.0.is_null() {
                return Err(last_error("建立請求"));
            }
            // 等回應標頭的時間另外算（預設 90 秒），也設成一樣
            let wait = ms as u32;
            WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT,
                (&wait as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            if !follow {
                let off: u32 = WINHTTP_DISABLE_REDIRECTS;
                if WinHttpSetOption(
                    request.0,
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    (&off as *const u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                ) == 0
                {
                    return Err(last_error("設定不跟著跳轉"));
                }
            }
            let headers_w = wide(headers);
            let sent = if headers.is_empty() {
                WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0)
            } else {
                WinHttpSendRequest(
                    request.0,
                    headers_w.as_ptr(),
                    (headers_w.len() - 1) as u32,
                    std::ptr::null(),
                    0,
                    0,
                    0,
                )
            };
            if sent == 0 {
                return Err(last_error("送出請求"));
            }
            if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
                return Err(last_error("等回應"));
            }
            let mut status: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            if WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status as *mut u32).cast(),
                &mut size,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(last_error("讀狀態碼"));
            }
            Ok(Opened {
                request,
                _connect: connect,
                _session: session,
                status,
            })
        }
    }

    /// 跳轉網址最多讀這麼長（字元數）
    const MAX_LOCATION: usize = 2048;

    pub fn head(url: &str, timeout: Duration) -> Result<(u32, Option<String>), String> {
        let opened = open(url, timeout, "HEAD", "", false)?;
        let mut buf = vec![0u16; MAX_LOCATION];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: 緩衝區和長度（位元組）照實給；沒有 Location 時回 0，不寫入
        let found = unsafe {
            WinHttpQueryHeaders(
                opened.request.0,
                WINHTTP_QUERY_LOCATION,
                std::ptr::null(),
                buf.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
            )
        };
        let location = (found != 0)
            .then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).min(buf.len())]));
        Ok((opened.status, location))
    }

    pub fn get(url: &str, timeout: Duration) -> Result<String, String> {
        let opened = open(
            url,
            timeout,
            "GET",
            "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
            true,
        )?;
        let request = &opened.request;
        let status = opened.status;
        unsafe {
            if status != 200 {
                return Err(format!("GitHub 回 HTTP {status}"));
            }
            let mut body = Vec::new();
            loop {
                let mut available: u32 = 0;
                if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                    return Err(last_error("讀回應"));
                }
                if available == 0 {
                    break;
                }
                if body.len() + available as usize > MAX_BODY {
                    return Err("回應太大".into());
                }
                let start = body.len();
                body.resize(start + available as usize, 0);
                let mut read: u32 = 0;
                if WinHttpReadData(
                    request.0,
                    body[start..].as_mut_ptr().cast(),
                    available,
                    &mut read,
                ) == 0
                {
                    return Err(last_error("讀回應"));
                }
                body.truncate(start + read as usize);
                if read == 0 {
                    break;
                }
            }
            String::from_utf8(body).map_err(|_| "回應不是 UTF-8".into())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::split_url;

        #[test]
        fn splits_only_http_urls() {
            assert_eq!(
                split_url("https://api.github.com/repos/a/b/releases?per_page=20"),
                Some((true, "api.github.com".into(), 443, "/repos/a/b/releases?per_page=20".into()))
            );
            assert_eq!(
                split_url("http://127.0.0.1:8080"),
                Some((false, "127.0.0.1".into(), 8080, "/".into()))
            );
            assert_eq!(split_url("ftp://x/y"), None);
            assert_eq!(split_url("https://:443/"), None);
            assert_eq!(split_url("https://x:abc/"), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn list(tags: &[(&str, bool)]) -> String {
        let items: Vec<serde_json::Value> = tags
            .iter()
            .map(|(t, draft)| {
                serde_json::json!({
                    "tag_name": t,
                    "draft": draft,
                    "prerelease": false,
                    "html_url": "https://example.com/釣魚頁"
                })
            })
            .collect();
        serde_json::Value::Array(items).to_string()
    }

    fn tag(build: u32) -> String {
        format!("v{}-zhtw.{build}", env!("CARGO_PKG_VERSION"))
    }

    #[test]
    fn reads_release_tags() {
        let v = parse_tag("v1.0.0-rc.4-zhtw.5").unwrap();
        assert_eq!(v.label(), "1.0.0-rc.4-zhtw.5");
        assert_eq!(parse_tag("1.0.0-rc.4-zhtw.5"), Some(v.clone()));
        assert_eq!(parse_tag(" v1.0.0-rc.4-zhtw.5 \n"), Some(v.clone()));
        assert!(parse_tag("v1.0.0-rc.4-zhtw.10").unwrap() > v);
        assert!(parse_tag("v1.0.0-zhtw.1").unwrap() > v, "正式版比 rc 新");
        assert!(parse_tag("v1.0.0-rc.3-zhtw.9").unwrap() < v);
    }

    #[test]
    fn odd_tags_are_ignored() {
        for t in [
            "",
            "v",
            "latest",
            "v1.0.0-rc.4",
            "v1.0.0-rc.4-zhtw.",
            "v1.0.0-rc.4-zhtw.x",
            "v1.0.0-rc.4-zhtw.-1",
            "v1.0.0-rc.4-zhtw.+1",
            "v1.0.0-rc.4-zhtw.99999999999",
            "v1.0-zhtw.3",
            "v1.0.0+build-zhtw.3",
            "v01.0.0-zhtw.3",
            "zhtw.5",
            "v1.0.0-rc.4-zhtw.５",
        ] {
            assert_eq!(parse_tag(t), None, "{t:?}");
        }
    }

    #[test]
    fn picks_newest_release_and_skips_drafts() {
        let body = list(&[
            ("v1.0.0-rc.4-zhtw.5", false),
            ("v1.0.0-rc.4-zhtw.12", true),
            ("v1.0.0-rc.4-zhtw.7", false),
            ("看不懂", false),
            ("v1.0.0-rc.4-zhtw.6", false),
        ]);
        let r = newest_release(&body).unwrap().unwrap();
        assert_eq!(r.tag, "v1.0.0-rc.4-zhtw.7");
        // 網址用 tag 自己組，不用回應給的
        assert_eq!(
            r.url(),
            "https://github.com/xupejcj6046-cmd/oculante/releases/tag/v1.0.0-rc.4-zhtw.7"
        );
    }

    /// 改讀清單時也跟 `releases/latest` 一樣，不提示預先發行版
    #[test]
    fn the_list_skips_prereleases() {
        let body = serde_json::json!([
            {"tag_name": "v1.0.0-rc.4-zhtw.9", "draft": false, "prerelease": true},
            {"tag_name": "v1.0.0-rc.4-zhtw.8", "draft": false, "prerelease": false},
            {"tag_name": "v1.0.0-rc.4-zhtw.10", "draft": true, "prerelease": false},
            {"tag_name": "v1.0.0-rc.4-zhtw.7"},
        ])
        .to_string();
        assert_eq!(newest_release(&body).unwrap().unwrap().tag, "v1.0.0-rc.4-zhtw.8");
        let only_pre = r#"[{"tag_name":"v1.0.0-rc.4-zhtw.9","prerelease":true}]"#;
        assert_eq!(newest_release(only_pre), Ok(None));
    }

    /// 讀跳轉把時間用完了，就不再改讀清單
    #[test]
    fn no_list_request_after_the_deadline() {
        use std::time::Instant;
        let past = Instant::now() - Duration::from_millis(1);
        let r: Result<(), String> = before(past, |_| panic!("逾時了不該送出"));
        assert_eq!(r, Err("逾時".into()));
        let soon = Instant::now() + Duration::from_secs(2);
        let left = before(soon, Ok).unwrap();
        assert!(left > Duration::ZERO && left <= Duration::from_secs(2), "{left:?}");
        let slow_head = || {
            std::thread::sleep(Duration::from_millis(30));
            Ok((503, None))
        };
        let deadline = Instant::now() + Duration::from_millis(10);
        let err = lookup(slow_head, || before(deadline, |_| -> Result<String, String> { panic!("不該送出") }))
            .unwrap_err();
        assert!(err.contains("503") && err.contains("逾時"), "{err}");
    }

    #[test]
    fn odd_responses() {
        assert_eq!(newest_release("[]"), Ok(None));
        assert_eq!(newest_release(&list(&[("latest", false)])), Ok(None));
        assert_eq!(newest_release(r#"[{"draft":false}]"#), Ok(None));
        assert_eq!(newest_release(r#"[{"tag_name":5}]"#), Ok(None));
        let limited = newest_release(r#"{"message":"API rate limit exceeded"}"#);
        assert!(limited.unwrap_err().contains("rate limit"));
        assert!(newest_release("<html>").is_err());
        assert!(newest_release("").is_err());
        assert!(newest_release("null").is_err());
    }

    #[test]
    fn only_newer_versions_are_offered() {
        assert_eq!(newer_tag(None), None);
        assert_eq!(newer_tag(Some(&tag(FORK_BUILD))), None, "同一版");
        assert_eq!(newer_tag(Some(&tag(FORK_BUILD - 1))), None, "舊版");
        assert_eq!(newer_tag(Some("壞掉的")), None);
        let r = newer_tag(Some(&tag(FORK_BUILD + 1))).unwrap();
        assert_eq!(r.tag, tag(FORK_BUILD + 1));
    }

    #[test]
    fn checks_at_most_once_a_day() {
        let day = CHECK_INTERVAL_SECS;
        assert!(due(true, 1_000_000, 0), "沒查過");
        assert!(!due(true, 1_000_000, 1_000_000 - day + 1));
        assert!(due(true, 1_000_000, 1_000_000 - day));
        assert!(due(true, 1_000_000, 2_000_000), "時鐘被調回去");
        assert!(!due(false, 1_000_000, 0), "關掉就不查");
    }

    #[test]
    fn fake_github_answers() {
        let newer = list(&[(&tag(FORK_BUILD + 1), false)]);
        match run_check(move || Ok(newer), TIMEOUT) {
            Outcome::Checked(Some(r)) => assert_eq!(r.tag, tag(FORK_BUILD + 1)),
            other => panic!("{other:?}"),
        }
        let same = list(&[(&tag(FORK_BUILD), false)]);
        match run_check(move || Ok(same), TIMEOUT) {
            Outcome::Checked(Some(r)) => assert!(newer_tag(Some(&r.tag)).is_none()),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            run_check(|| Err("無法連線".into()), TIMEOUT),
            Outcome::Failed("無法連線".into())
        );
        assert!(matches!(
            run_check(|| Ok("{\"message\":\"Not Found\"}".into()), TIMEOUT),
            Outcome::Failed(_)
        ));
    }

    /// `releases/latest` 跳到哪個 tag 頁，就是最新版
    #[test]
    fn reads_the_latest_redirect() {
        let page = "https://github.com/xupejcj6046-cmd/oculante/releases/tag/v1.0.0-rc.4-zhtw.9";
        for status in [301, 302, 303, 307, 308] {
            let r = release_from_redirect(status, Some(page)).unwrap();
            assert_eq!(r.tag, "v1.0.0-rc.4-zhtw.9");
            assert_eq!(r.version, parse_tag("v1.0.0-rc.4-zhtw.9").unwrap());
        }
        let relative = "/xupejcj6046-cmd/oculante/releases/tag/v1.0.0-rc.4-zhtw.9";
        assert_eq!(release_from_redirect(302, Some(relative)).unwrap().tag, "v1.0.0-rc.4-zhtw.9");
        assert_eq!(release_from_redirect(302, Some(&format!(" {page}\r\n"))).unwrap().tag, "v1.0.0-rc.4-zhtw.9");
        // 網址用 tag 自己組，不用跳轉給的
        assert_eq!(release_from_redirect(302, Some(page)).unwrap().url(), page);
    }

    /// 不是跳轉、沒有網址、跳到別處、tag 格式不對，都不算查到
    #[test]
    fn odd_redirects_are_not_releases() {
        let tag_page = "https://github.com/xupejcj6046-cmd/oculante/releases/tag/";
        for (status, location) in [
            (200, Some(format!("{tag_page}v1.0.0-rc.4-zhtw.9"))),
            (404, None),
            (429, None),
            (302, None),
            (302, Some(String::new())),
            (302, Some("   ".into())),
            // 沒有標成 Latest 的 Release 時，GitHub 跳到 Release 清單
            (302, Some("https://github.com/xupejcj6046-cmd/oculante/releases".into())),
            (302, Some("https://github.com/woelper/oculante/releases/tag/v1.0.0-rc.4-zhtw.9".into())),
            (302, Some("https://evil.example/xupejcj6046-cmd/oculante/releases/tag/v1.0.0-rc.4-zhtw.9".into())),
            (302, Some("http://github.com/xupejcj6046-cmd/oculante/releases/tag/v1.0.0-rc.4-zhtw.9".into())),
            (302, Some(tag_page.into())),
            (302, Some(format!("{tag_page}0.9.6"))),
            (302, Some(format!("{tag_page}v1.0"))),
            (302, Some(format!("{tag_page}latest"))),
            (302, Some(format!("{tag_page}v1.0.0-rc.4-zhtw.9?x=1"))),
            (302, Some(format!("{tag_page}v1.0.0-rc.4-zhtw.9#top"))),
            (302, Some(format!("{tag_page}v1.0.0-rc.4-zhtw.9/../x"))),
            (302, Some(format!("{tag_page}v1.0.0-rc.4-zhtw%2E9"))),
            (302, Some(format!("{tag_page}v1.0.0-rc.4-zhtw.９"))),
        ] {
            assert!(release_from_redirect(status, location.as_deref()).is_err(), "{status} {location:?}");
        }
    }

    /// 跳轉讀得懂就不碰 API；連不上算失敗（隔天再查）；跳轉看不懂才改讀清單
    #[test]
    fn falls_back_to_the_list_only_when_the_redirect_is_odd() {
        let page = format!("https://github.com/xupejcj6046-cmd/oculante/releases/tag/{}", tag(FORK_BUILD + 1));
        let found = lookup(|| Ok((302, Some(page))), || panic!("不該查 API")).unwrap().unwrap();
        assert_eq!(found.tag, tag(FORK_BUILD + 1));
        assert_eq!(
            lookup(|| Err("等回應失敗：逾時".into()), || panic!("不該查 API")),
            Err("等回應失敗：逾時".into())
        );
        let list_body = list(&[(&tag(FORK_BUILD + 2), false)]);
        let from_list = lookup(|| Ok((200, None)), move || Ok(list_body)).unwrap().unwrap();
        assert_eq!(from_list.tag, tag(FORK_BUILD + 2));
        let releases = "https://github.com/xupejcj6046-cmd/oculante/releases".to_string();
        assert_eq!(lookup(|| Ok((302, Some(releases))), || Ok("[]".into())), Ok(None));
        let both = lookup(|| Ok((429, None)), || Ok(r#"{"message":"API rate limit exceeded"}"#.into()));
        let err = both.unwrap_err();
        assert!(err.contains("429") && err.contains("rate limit"), "{err}");
        // 交給 run_lookup 的結果
        let page = format!("https://github.com/xupejcj6046-cmd/oculante/releases/tag/{}", tag(FORK_BUILD + 1));
        match run_lookup(move || lookup(|| Ok((302, Some(page))), || Err("x".into())), TIMEOUT) {
            Outcome::Checked(Some(r)) => assert_eq!(r.tag, tag(FORK_BUILD + 1)),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            run_lookup(|| lookup(|| Err("連線失敗：連不上".into()), || Ok("[]".into())), TIMEOUT),
            Outcome::Failed(_)
        ));
    }

    #[test]
    fn reservation_expires_if_the_check_never_finishes() {
        let now = 1_000_000;
        let last = reserve(now);
        assert!(!due(true, now, last), "剛佔住，別的視窗不查");
        assert!(!due(true, now + RESERVE_SECS - 1, last));
        assert!(due(true, now + RESERVE_SECS, last), "沒查完就關了，過一下再查");
    }

    #[test]
    fn switched_off_before_sending_does_not_connect() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let rx = spawn(egui::Context::default(), false, cancel);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)), Ok(Outcome::Cancelled));
    }

    #[test]
    fn stamp_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("oculante-stamp-{}", std::process::id()));
        let path = dir.join("sub").join("update_check.json");
        assert_eq!(load_stamp(Some(&path)), Stamp::default(), "沒有檔案");
        let stamp = Stamp { last_check: 123, latest_tag: Some("v1.0.0-rc.4-zhtw.7".into()) };
        save_stamp(Some(&path), &stamp);
        assert_eq!(load_stamp(Some(&path)), stamp);
        std::fs::write(&path, "壞掉的").unwrap();
        assert_eq!(load_stamp(Some(&path)), Stamp::default(), "壞檔當作沒查過");
        assert_eq!(load_stamp(None), Stamp::default());
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gives_up_after_timeout() {
        let start = Instant::now();
        let outcome = run_check(
            || {
                std::thread::sleep(Duration::from_secs(3));
                Ok("[]".into())
            },
            Duration::from_millis(100),
        );
        assert_eq!(outcome, Outcome::Failed("逾時".into()));
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn crashed_check_does_not_hang() {
        let outcome = run_check(|| panic!("查詢當掉"), TIMEOUT);
        assert_eq!(outcome, Outcome::Failed("查詢中斷".into()));
    }

    #[cfg(windows)]
    mod network {
        use super::super::fetch;
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::time::{Duration, Instant};

        /// 這組測試會開、關本機的埠。平行跑時，「關掉的埠」可能剛好被另一項的假伺服器拿去，
        /// 兩邊互相干擾，所以一次只跑一項。
        static PORTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

        fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
            PORTS.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// 本機的假伺服器，收到請求就回 `reply`，回傳網址和收到的請求
        fn serve(reply: &'static str) -> (String, std::thread::JoinHandle<String>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/repos/x/releases", listener.local_addr().unwrap());
            let handle = std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                _ = s.write_all(reply.as_bytes());
                String::from_utf8_lossy(&buf[..n]).into_owned()
            });
            (url, handle)
        }

        #[test]
        fn reads_a_fake_github() {
            let _ports = one_at_a_time();
            let (url, server) = serve(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 34\r\nConnection: close\r\n\r\n[{\"tag_name\":\"v9.0.0-zhtw.1\"}]    ",
            );
            let body = fetch(&url, Duration::from_secs(5)).unwrap();
            assert_eq!(body.trim(), "[{\"tag_name\":\"v9.0.0-zhtw.1\"}]");
            let request = server.join().unwrap();
            assert!(request.starts_with("GET /repos/x/releases "));
            assert!(request.contains("User-Agent: oculante-zhtw-update-check"));
            assert!(request.contains("Accept: application/vnd.github+json"));
        }

        /// 讀跳轉只送 HEAD、不跟著跳（跟著跳就會連到關著的埠而失敗）
        #[test]
        fn reads_a_redirect_without_following_it() {
            let _ports = one_at_a_time();
            let (url, server) = serve(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/followed/v9.0.0-zhtw.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            let (status, location) = super::super::head(&url, Duration::from_secs(5)).unwrap();
            assert_eq!(status, 302);
            assert_eq!(location.as_deref(), Some("http://127.0.0.1:1/followed/v9.0.0-zhtw.1"));
            let request = server.join().unwrap();
            assert!(request.starts_with("HEAD /repos/x/releases "), "{request}");
            assert!(!request.contains("application/vnd.github+json"), "{request}");
        }

        #[test]
        fn a_page_without_redirect_has_no_location() {
            let _ports = one_at_a_time();
            let (url, server) = serve("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            assert_eq!(super::super::head(&url, Duration::from_secs(5)), Ok((200, None)));
            server.join().unwrap();
        }

        #[test]
        fn http_errors_are_failures() {
            let _ports = one_at_a_time();
            let (url, server) = serve(
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            );
            let err = fetch(&url, Duration::from_secs(5)).unwrap_err();
            assert!(err.contains("403"), "{err}");
            server.join().unwrap();
        }

        #[test]
        fn closed_port_is_a_failure() {
            let _ports = one_at_a_time();
            let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            assert!(fetch(&format!("http://127.0.0.1:{port}/"), Duration::from_secs(5)).is_err());
        }

        #[test]
        fn silent_server_times_out() {
            let _ports = one_at_a_time();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let holder = std::thread::spawn(move || {
                // 收下連線但一直不回
                let conn = listener.accept();
                std::thread::sleep(Duration::from_secs(3));
                drop(conn);
            });
            // WinHTTP 逾時後會自己重試一次，實際比設定的久；5 秒上限靠 run_check 的計時
            let start = Instant::now();
            let outcome = super::super::run_check(
                move || fetch(&url, Duration::from_millis(500)),
                Duration::from_millis(500),
            );
            assert_eq!(outcome, super::super::Outcome::Failed("逾時".into()));
            assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
            holder.join().unwrap();
        }

        /// 真的連 GitHub 一次，手動跑：cargo test live_github -- --ignored --nocapture
        #[test]
        #[ignore]
        fn live_github() {
            let _ports = one_at_a_time();
            use super::super::*;
            let latest = head(LATEST_PAGE, TIMEOUT);
            eprintln!("{latest:?}");
            let (status, location) = latest.unwrap();
            assert!(release_from_redirect(status, location.as_deref()).is_ok());
            let outcome = run_check(|| fetch(RELEASES_API, TIMEOUT), TIMEOUT);
            eprintln!("{outcome:?}");
            assert!(matches!(outcome, Outcome::Checked(Some(_))));
        }

        #[test]
        fn winhttp_reports_its_own_timeout() {
            let _ports = one_at_a_time();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let holder = std::thread::spawn(move || {
                let conn = listener.accept();
                std::thread::sleep(Duration::from_secs(8));
                drop(conn);
            });
            let start = Instant::now();
            let err = fetch(&url, Duration::from_millis(500)).unwrap_err();
            // 伺服器 8 秒才斷線，WinHTTP 自己先放棄
            assert!(start.elapsed() < Duration::from_secs(7), "{:?}", start.elapsed());
            assert!(err.contains("逾時"), "{err}");
            holder.join().unwrap();
        }
    }
}
