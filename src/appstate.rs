use crate::{
    comparelist::CompareList,
    filebrowser::BrowserDir,
    image_editing::EditState,
    scrubber::Scrubber,
    sequence::Sequence,
    settings::{PersistentSettings, VolatileSettings},
    thumbnails::Thumbnails,
    toasts::{Anchor, Toasts},
    utils::{ExtendedImageInfo, Frame, Player},
};

use image::DynamicImage;
use nalgebra::Vector2;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageGeometry {
    /// The scale of the displayed image
    pub scale: f32,
    /// Image offset on canvas
    pub offset: Vector2<f32>,
    pub dimensions: (u32, u32),
}

/// What the image goes by while fullscreen is switched on or off, see `follow_fullscreen`
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FullscreenAnchor {
    /// Where the window's content was on the screen
    Origin(egui::Pos2),
    /// Wayland does not tell where the window is. This is the area that showed the
    /// image, the image keeps its place in proportion to it.
    Canvas(egui::Rect),
}

#[derive(Debug, Clone)]
pub enum Message {
    Info(String),
    Warning(String),
    Error(String),
    LoadError {
        /// 第幾次載入
        load: usize,
        path: PathBuf,
        /// 資料夾還在、檔案不見了。整個磁碟離線不算
        missing: bool,
        text: String,
    },
    Saved(PathBuf),
}

impl Message {
    pub fn info(m: &str) -> Self {
        Self::Info(m.into())
    }
    pub fn warn(m: &str) -> Self {
        Self::Warning(m.into())
    }
    pub fn err(m: &str) -> Self {
        Self::Error(m.into())
    }
}

/// The state of the application
pub struct OculanteState {
    pub image_geometry: ImageGeometry,
    pub compare_list: CompareList,
    /// The images of a file that holds several. Only meant for the file whose
    /// path it has, use `sequence()`.
    pub sequence: Option<Sequence>,
    pub drag_enabled: bool,
    pub reset_image: bool,
    /// Is the image fully loaded?
    pub is_loaded: bool,
    pub window_size: Vector2<f32>,
    pub cursor: Vector2<f32>,
    pub cursor_relative: Vector2<f32>,
    pub sampled_color: [f32; 4],
    pub mouse_delta: Vector2<f32>,
    pub texture_channel: (Sender<Frame>, Receiver<Frame>),
    pub message_channel: (Sender<Message>, Receiver<Message>),
    /// Channel to load images from
    pub load_channel: (Sender<PathBuf>, Receiver<PathBuf>),
    pub extended_info_channel: crate::utils::ExtendedInfoChannel,
    /// Changes whenever the pixels of the current image change: a new image,
    /// or edits applied to it. The info panel computes its numbers once for
    /// every version.
    pub image_version: u64,
    /// Changes whenever what is shown of the image changes while it is edited. The
    /// info panel computes its numbers for the edited image again.
    pub edit_version: u64,
    /// The Player, responsible for loading and sending Frames
    pub player: Player,
    pub current_path: Option<PathBuf>,
    /// Shared with the cache and the threads that look at the image
    pub current_image: Option<std::sync::Arc<DynamicImage>>,
    /// The image shown is a frame of an animation that has more than one
    pub animated: bool,
    /// 動圖檔案自己寫著無限重複（還沒讀完也先當成會重複）
    pub animation_file_loops: bool,
    /// 按了重播，下一格從動圖第一格開始
    pub replay_requested: bool,
    /// 簡單編輯覆蓋存檔後重新讀這個檔，它的 .oculante 編輯已經存進檔案裡，不要再套一次
    pub skip_saved_edits: Option<PathBuf>,
    /// 畫面上這張圖是從哪個檔案讀來的。換圖時 current_path 先換、圖還是舊的，
    /// 新圖真的到了才跟著換，存檔前要兩個一樣
    pub shown_path: Option<PathBuf>,
    /// 按了「關閉圖片」，播放中的動畫也要停
    pub close_requested: bool,
    pub settings_enabled: bool,
    /// Interactions affect a floating window first rather than what's under it, escape for example
    /// closes the window before any actions happen to contents below the window.
    pub window_was_open: bool,
    pub image_metadata: Option<ExtendedImageInfo>,
    pub tiling: usize,
    pub mouse_grab: bool,
    pub key_grab: bool,
    pub edit_state: EditState,
    pub pointer_over_ui: bool,
    /// Things that persist between launches
    pub persistent_settings: PersistentSettings,
    pub volatile_settings: VolatileSettings,
    pub always_on_top: bool,
    pub network_mode: bool,
    /// File names piped in at startup, they arrive from a background thread
    pub piped_paths: Option<std::sync::mpsc::Receiver<Vec<std::path::PathBuf>>>,
    /// 背景查新版，查完就清掉
    pub update_check: Option<Receiver<crate::update_check::Outcome>>,
    /// 這次查詢是使用者按「現在檢查」的，查完要說結果
    pub update_check_manual: bool,
    /// 上次查新版的時間和結果（存在 update_check.json）
    pub update_stamp: crate::update_check::Stamp,
    /// 關掉查新版時通知還在等的背景查詢不要送出
    pub update_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Where the image was while fullscreen is switched on or off, and when that
    /// last changed, see `follow_fullscreen`
    pub fullscreen_origin: Option<(FullscreenAnchor, std::time::Instant)>,
    /// List of images to cycle through. Usually the current dir or dropped files
    pub scrubber: Scrubber,
    pub toasts: Toasts,
    pub filebrowser_id: Option<String>,
    pub filebrowser_last_dir: BrowserDir,
    pub thumbnails: Thumbnails,
    pub new_image_loaded: bool,
}

impl OculanteState {
    /// 開啟時查新版：有開設定、離上次超過一天才查。`manual` 是按了「現在檢查」，不管間隔
    pub fn start_update_check(&mut self, ctx: &egui::Context, manual: bool) {
        use crate::update_check::{due, load_stamp, save_stamp, spawn, stamp_path};
        if self.update_check.is_some() {
            return;
        }
        // 別的視窗可能剛查過，從檔案重讀
        let path = stamp_path();
        self.update_stamp = load_stamp(path.as_deref());
        let now = crate::update_check::unix_now();
        let last = self.update_stamp.last_check;
        if manual || due(self.persistent_settings.check_updates, now, last) {
            // 先佔住幾分鐘：別的視窗不會同時查；沒查完就關掉的話，過一下下次開會再查
            self.update_stamp.last_check = crate::update_check::reserve(now);
            save_stamp(path.as_deref(), &self.update_stamp);
            self.update_check_manual = manual;
            self.update_cancel = Default::default();
            self.update_check = Some(spawn(ctx.clone(), !manual, self.update_cancel.clone()));
        }
    }

    /// 背景查完了就記下最新的 tag。查不到就沿用上次的結果
    pub fn poll_update_check(&mut self) {
        use crate::update_check::Outcome;
        let Some(rx) = &self.update_check else {
            return;
        };
        let outcome = match rx.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Outcome::Failed("查詢中斷".into()),
        };
        self.update_check = None;
        let manual = std::mem::take(&mut self.update_check_manual);
        match outcome {
            Outcome::Cancelled => {}
            Outcome::Checked(release) => {
                use crate::update_check::{load_stamp, save_stamp, stamp_path, unix_now};
                let path = stamp_path();
                let mut stamp = load_stamp(path.as_deref());
                stamp.last_check = stamp.last_check.max(unix_now());
                stamp.latest_tag = release.map(|r| r.tag);
                save_stamp(path.as_deref(), &stamp);
                self.update_stamp = stamp;
                if manual {
                    // 手動查不看「開啟時查」的開關，照查到的結果說
                    match crate::update_check::newer_tag(self.update_stamp.latest_tag.as_deref()) {
                        Some(r) => self.send_message_info(&format!("有新版 {}", r.version.label())),
                        None => self.send_message_info("已經是最新版"),
                    }
                }
            }
            Outcome::Failed(e) => {
                // 查不到也算查過，一天後再試
                use crate::update_check::{load_stamp, save_stamp, stamp_path, unix_now};
                let path = stamp_path();
                let mut stamp = load_stamp(path.as_deref());
                stamp.last_check = stamp.last_check.max(unix_now());
                save_stamp(path.as_deref(), &stamp);
                self.update_stamp = stamp;
                log::info!("查新版沒成功：{e}");
                if manual {
                    self.send_message_err(&format!("查不到新版：{e}"));
                }
            }
        }
    }

    /// GitHub 上有比這一版新的版本就回傳它。關掉查新版就不提示
    pub fn available_update(&self) -> Option<crate::update_check::Release> {
        if !self.persistent_settings.check_updates {
            return None;
        }
        crate::update_check::newer_tag(self.update_stamp.latest_tag.as_deref())
    }

    /// 動圖播完會不會從頭再播。沒切過就照檔案寫的
    pub fn animation_repeats(&self) -> bool {
        self.persistent_settings
            .repeat_animation
            .unwrap_or(self.animation_file_loops)
    }

    /// 切換重複播，回傳切換後是不是開著
    pub fn toggle_animation_repeat(&mut self) -> bool {
        let on = !self.animation_repeats();
        self.persistent_settings.repeat_animation = Some(on);
        on
    }

    pub fn send_message_info(&self, msg: &str) {
        _ = self.message_channel.0.send(Message::info(msg));
    }

    pub fn send_message_err(&self, msg: &str) {
        _ = self.message_channel.0.send(Message::err(msg));
    }

    pub fn send_message_warn(&self, msg: &str) {
        _ = self.message_channel.0.send(Message::warn(msg));
    }

    pub fn send_frame(&self, frame: Frame) {
        let _ = self.texture_channel.0.send(frame);
    }

    /// Evaluate the base path for the file browser.
    pub fn filebrowser_path(&self) -> PathBuf {
        match self.filebrowser_last_dir {
            BrowserDir::LastOpenDir => self.volatile_settings.last_open_directory.to_owned(),
            BrowserDir::CurrentImageDir => self
                .current_path
                .as_deref()
                .and_then(|path| path.parent())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.volatile_settings.last_open_directory.clone()),
        }
    }

    /// Start loading an image, it is shown when it arrives
    pub fn load(&mut self, path: &Path) {
        self.is_loaded = false;
        self.current_path = Some(path.to_owned());
        if let Some(sequence) = &mut self.sequence
            && sequence.path == path
        {
            sequence.current = 0;
        }
        self.player.load(path);
    }

    /// Read the current image from its file again, for example after it was changed there
    pub fn reload(&mut self) {
        if let Some(path) = self.current_path.clone() {
            self.is_loaded = false;
            self.player.cache.clear();
            self.player.load_item(&path, self.current_item());
        }
    }

    /// The images of the file shown, when it holds more than one
    pub fn sequence(&self) -> Option<&Sequence> {
        self.sequence
            .as_ref()
            .filter(|s| s.count > 1 && self.current_path.as_deref() == Some(&s.path))
    }

    pub(crate) fn folder_position(&self) -> Option<(usize, usize)> {
        let path = self.shown_path.as_ref()?;
        let list = &self.scrubber;
        (self.is_loaded && !self.network_mode && self.current_path.as_ref() == Some(path)
            && list.len() > 1 && list.is_at(path))
            .then(|| (list.index + 1, list.len()))
    }

    /// Which image of the file is shown, 0 for a file that holds one
    pub fn current_item(&self) -> usize {
        self.sequence().map_or(0, |s| s.current)
    }

    /// Show another image of the file
    pub fn load_item(&mut self, item: usize) {
        if let Some(path) = self.current_path.clone() {
            self.is_loaded = false;
            self.set_item(&path, item, None);
            self.player.load_item(&path, item);
        }
    }

    /// Remember which image of a file is shown, and how many it holds when that
    /// is known
    pub fn set_item(&mut self, path: &Path, item: usize, count: Option<usize>) {
        match &mut self.sequence {
            Some(sequence) if sequence.path == path => {
                sequence.current = item;
                sequence.count = count.unwrap_or(sequence.count);
            }
            _ => self.sequence = Some(Sequence::new(path, item, count.unwrap_or(item + 1))),
        }
    }
}

impl Default for OculanteState {
    fn default() -> OculanteState {
        let persistent_settings = PersistentSettings::load().unwrap_or_default();

        // A recent file may be on an offline drive. Never probe it or discard it at startup.
        let volatile_settings = VolatileSettings::load().unwrap_or_default();

        let tx_channel = mpsc::channel();
        let msg_channel = mpsc::channel();
        let meta_channel = mpsc::channel();
        OculanteState {
            image_geometry: ImageGeometry {
                scale: 1.0,
                offset: Default::default(),
                dimensions: Default::default(),
            },
            compare_list: Default::default(),
            sequence: None,
            drag_enabled: Default::default(),
            reset_image: Default::default(),
            is_loaded: Default::default(),
            cursor: Default::default(),
            cursor_relative: Default::default(),
            sampled_color: [0., 0., 0., 0.],
            player: Player::new(
                tx_channel.0.clone(),
                persistent_settings.max_cache,
                msg_channel.0.clone(),
                persistent_settings.decoders,
            ),
            texture_channel: tx_channel,
            message_channel: msg_channel,
            load_channel: mpsc::channel(),
            extended_info_channel: meta_channel,
            image_version: 0,
            edit_version: 0,
            mouse_delta: Default::default(),
            current_image: Default::default(),
            animated: false,
            animation_file_loops: true,
            replay_requested: false,
            skip_saved_edits: None,
            shown_path: None,
            close_requested: false,
            current_path: Default::default(),
            settings_enabled: Default::default(),
            window_was_open: false,
            image_metadata: Default::default(),
            tiling: 1,
            mouse_grab: Default::default(),
            key_grab: Default::default(),
            edit_state: Default::default(),
            pointer_over_ui: Default::default(),
            persistent_settings,
            volatile_settings,
            always_on_top: Default::default(),
            network_mode: Default::default(),
            piped_paths: None,
            update_check: None,
            update_check_manual: false,
            update_cancel: Default::default(),
            update_stamp: crate::update_check::load_stamp(
                crate::update_check::stamp_path().as_deref(),
            ),
            window_size: Default::default(),
            fullscreen_origin: Default::default(),
            scrubber: Default::default(),
            toasts: Toasts::default().with_anchor(Anchor::BottomLeft),
            filebrowser_id: None,
            filebrowser_last_dir: Default::default(),
            thumbnails: Default::default(),
            new_image_loaded: false,
        }
    }
}
