use crate::{
    annotate::Stamp, cache::CacheMemory, file_encoder::FileEncoder, file_sort::FileSort,
    shortcuts::*, utils::ColorChannel,
};
use anyhow::{Result, anyhow};
use egui::{Context, Theme, Visuals};
use log::{debug, info, trace};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashSet, VecDeque},
    fs::{File, create_dir_all},
    path::PathBuf,
};

fn get_config_dir() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or(anyhow!("Can't get local dir"))?
        .join("oculante"))
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub enum ColorTheme {
    /// Light Theme
    Light,
    /// Dark Theme
    Dark,
    /// Same as system
    System,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct PersistentSettings {
    /// UI Scale
    pub ui_scale: f32,
    /// The UI accent color
    pub accent_color: [u8; 3],
    /// Set once the user picks an accent color, so theme switches stop overriding it
    pub accent_color_is_custom: bool,
    /// The BG color
    pub background_color: [u8; 3],
    /// Set once the user picks a background color, so theme switches stop overriding it
    pub background_color_is_custom: bool,
    /// Should we sync to monitor rate? This makes the app snappier, but also more resource intensive.
    pub vsync: bool,
    pub force_redraw: bool,
    /// Keyboard map to actions
    #[serde(deserialize_with = "crate::shortcuts::deserialize_shortcuts")]
    pub shortcuts: Shortcuts,
    /// Do not reset view when receiving a new image
    pub keep_view: bool,
    /// Do not reset view when switching between images in the compare list.  Unlike `keep_view`, this only applies to navigation within the compare list (e.g. clicking a compare list entry), not regular image browsing.
    pub compare_keep_view: bool,
    /// How many images to keep in cache
    pub max_cache: usize,
    /// How much memory the images in the cache may take
    pub cache_memory: CacheMemory,
    /// How many recent images to keep track of
    pub max_recents: u8,
    pub show_scrub_bar: bool,
    pub pin_controls: bool,
    pub wrap_folder: bool,
    /// 動圖播完要不要從頭再播：開是一直重複，關是播一次停在最後一格。
    /// 沒切過（舊設定檔也是）就照檔案寫的播放次數
    pub repeat_animation: Option<bool>,
    /// Whether to keep the image edit stack
    pub keep_edits: bool,
    pub title_format: String,
    pub info_enabled: bool,
    pub edit_enabled: bool,
    /// 編輯面板顯示原本的完整工具，而不是簡單編輯
    pub advanced_edit: bool,
    pub show_checker_background: bool,
    pub show_minimap: bool,
    pub show_frame: bool,
    #[serde(skip)]
    pub current_channel: ColorChannel,
    pub zen_mode: bool,
    pub zen_mode_cursor_timeout: f32,
    pub show_zen_mode_notification: bool,
    pub theme: ColorTheme,
    pub linear_mag_filter: bool,
    pub linear_min_filter: bool,
    pub use_mipmaps: bool,
    pub fit_image_on_window_resize: bool,
    pub zoom_multiplier: f32,
    /// Two fingers on a trackpad move the image instead of zooming, on macOS where a
    /// pinch zooms
    pub trackpad_pans: bool,
    /// The symbols on the three stamp tiles of the annotations
    pub stamps: [Stamp; 3],
    /// Automatically scale/zoom the image to fit the frame
    pub auto_scale: bool,
    pub borderless: bool,
    /// 開程式時視窗最大化
    pub start_maximized: bool,
    pub min_window_size: (u32, u32),
    pub experimental_features: bool,
    /// Tunables for decoders, such as max memory usage
    pub decoders: DecoderSettings,
    /// 開啟時查 GitHub 有沒有新版（每天最多一次）
    pub check_updates: bool,
}

impl Default for PersistentSettings {
    fn default() -> Self {
        PersistentSettings {
            ui_scale: 1.0,
            accent_color: crate::ui::DEFAULT_ACCENT,
            accent_color_is_custom: false,
            background_color: crate::ui::DEFAULT_BACKGROUND,
            background_color_is_custom: false,
            vsync: true,
            force_redraw: false,
            shortcuts: default_shortcuts(),
            keep_view: Default::default(),
            compare_keep_view: Default::default(),
            max_cache: 30,
            cache_memory: CacheMemory::Auto,
            max_recents: 12,
            show_scrub_bar: Default::default(),
            pin_controls: false,
            wrap_folder: true,
            repeat_animation: None,
            keep_edits: Default::default(),
            title_format: "{APP} | {VERSION} | {FULLPATH}".into(),
            info_enabled: Default::default(),
            edit_enabled: Default::default(),
            advanced_edit: false,
            show_checker_background: Default::default(),
            show_minimap: Default::default(),
            show_frame: Default::default(),
            current_channel: ColorChannel::Rgba,
            zen_mode: false,
            zen_mode_cursor_timeout: 1.5,
            show_zen_mode_notification: true,
            theme: ColorTheme::Dark,
            linear_mag_filter: false,
            linear_min_filter: true,
            use_mipmaps: true,
            fit_image_on_window_resize: false,
            zoom_multiplier: 1.0,
            trackpad_pans: true,
            stamps: Stamp::TILES,
            auto_scale: false,
            borderless: false,
            start_maximized: false,
            min_window_size: (100, 100),
            experimental_features: false,
            decoders: Default::default(),
            check_updates: true,
        }
    }
}

impl PersistentSettings {
    pub fn load() -> Result<Self> {
        let config_path = get_config_dir()?
            .join("config.json")
            .canonicalize()
            // migrate old config
            .unwrap_or(
                dirs::config_local_dir()
                    .ok_or(anyhow!("Can't get config_local_dir"))?
                    .join(".oculante"),
            );
        debug!("Loaded persistent settings: {}", config_path.display());

        let mut settings = serde_json::from_reader::<_, PersistentSettings>(
            std::io::BufReader::new(File::open(config_path)?),
        )?;
        crate::shortcuts::add_missing_defaults(&mut settings.shortcuts);
        Ok(settings)
    }

    pub fn save_blocking(&self) -> Result<()> {
        let config_dir = get_config_dir()?;
        if !config_dir.exists() {
            info!("Created {}", config_dir.display());
            _ = create_dir_all(&config_dir);
        }
        let config_path = config_dir.join("config.json");
        let f = File::create(&config_path)?;
        serde_json::to_writer_pretty(f, self)?;
        debug!("Saved to {}", config_path.display());
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct VolatileSettings {
    pub favourite_images: HashSet<PathBuf>,
    pub recent_images: VecDeque<PathBuf>,
    pub window_geometry: ((u32, u32), (u32, u32)),
    pub last_open_directory: PathBuf,
    pub folder_bookmarks: BTreeSet<PathBuf>,
    #[serde(deserialize_with = "crate::file_encoder::deserialize_encoders")]
    pub encoding_options: Vec<FileEncoder>,
    /// The order of the files in the file browser and of the next and previous image
    pub file_sort: FileSort,
    /// The file browser shows a list instead of thumbnails
    pub browser_list: bool,
}

impl Default for VolatileSettings {
    fn default() -> Self {
        Self {
            favourite_images: Default::default(),
            recent_images: Default::default(),
            window_geometry: Default::default(),
            last_open_directory: Default::default(),
            folder_bookmarks: Default::default(),
            encoding_options: FileEncoder::all(),
            file_sort: Default::default(),
            browser_list: false,
        }
    }
}

impl VolatileSettings {
    pub fn load() -> Result<Self> {
        let config_path = get_config_dir()?
            .join("config_volatile.json")
            .canonicalize()
            // migrate old config
            ?;

        let file = std::io::BufReader::new(File::open(config_path)?);
        let s = serde_json::from_reader::<_, VolatileSettings>(file)?;
        info!("Loaded volatile settings.");
        Ok(s)
    }

    pub fn save_blocking(&self) -> Result<()> {
        let local_dir = get_config_dir()?;
        if !local_dir.exists() {
            _ = create_dir_all(&local_dir);
        }

        let f = File::create(local_dir.join("config_volatile.json"))?;
        serde_json::to_writer_pretty(f, self)?;
        trace!("Saved volatile settings");
        Ok(())
    }
}

/// The theme of the system. On Linux and the BSDs winit does not tell it, there it is
/// the one the desktop portal tells.
pub fn system_theme(ctx: &Context) -> Option<Theme> {
    ctx.system_theme().or_else(crate::desktop_theme::preferred)
}

pub fn set_system_theme(ctx: &Context) {
    crate::desktop_theme::watch(ctx);
    match system_theme(ctx) {
        Some(Theme::Dark) => ctx.set_visuals(Visuals::dark()),
        Some(Theme::Light) => ctx.set_visuals(Visuals::light()),
        None => ctx.set_visuals(Visuals::dark()),
    }
}

/// SVGs are drawn at twice their nominal size, so they stay sharp when zoomed in
pub const DEFAULT_SVG_SCALE: f32 = 2.0;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct DecoderSettings {
    pub svg_scale: f32,
    /// Images with a color profile are converted to sRGB
    pub color_management: bool,
}

impl Default for DecoderSettings {
    fn default() -> Self {
        Self {
            svg_scale: DEFAULT_SVG_SCALE,
            color_management: true,
        }
    }
}

#[test]
fn old_viewer_settings_default_to_auto_hide() {
    let mut old = serde_json::to_value(PersistentSettings::default()).unwrap();
    old.as_object_mut().unwrap().remove("pin_controls");
    old["borderless"] = true.into();
    old["accent_color_is_custom"] = true.into();
    old["accent_color"] = serde_json::json!([20, 40, 160]);
    let mut settings: PersistentSettings = serde_json::from_value(old).unwrap();
    assert!(!settings.pin_controls);
    assert!(settings.borderless && settings.accent_color_is_custom);
    assert_eq!(settings.accent_color, [20, 40, 160]);
    settings.pin_controls = true;
    let saved = serde_json::to_string(&settings).unwrap();
    assert!(serde_json::from_str::<PersistentSettings>(&saved).unwrap().pin_controls);
}

/// 舊設定檔沒有重複播的設定：照檔案的播放次數。切過之後會記住
#[test]
fn old_settings_repeat_animations_as_the_file_says() {
    let mut old = serde_json::to_value(PersistentSettings::default()).unwrap();
    old.as_object_mut().unwrap().remove("repeat_animation");
    let mut settings: PersistentSettings = serde_json::from_value(old).unwrap();
    assert_eq!(settings.repeat_animation, None);
    for choice in [Some(false), Some(true), None] {
        settings.repeat_animation = choice;
        let saved = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<PersistentSettings>(&saved).unwrap().repeat_animation,
            choice
        );
    }
}
