/// eframe-based application shell.
///
/// This implements `eframe::App` and replaces notan's init/update/draw callbacks.
use image::DynamicImage;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{FontData, FontDefinitions, FontFamily, Id};
use image::math::Rect;
use log::{debug, info};
use nalgebra::Vector2;

use crate::appstate::*;
use crate::glow_renderer::{self, GlowRenderer, GlowTile, TexFilter, TexFormat};
use crate::settings::ColorTheme;
use crate::shortcuts::{self, key_pressed};
use crate::ui::*;
use crate::utils::*;
use crate::{BOLD_FONT, FONT};

#[cfg(feature = "turbo")]
use crate::image_editing::lossless_tx;

pub struct OculanteApp {
    pub state: OculanteState,
    first_frame: bool,
    /// Track if image needs re-upload to the GPU
    texture_dirty: bool,
    /// Only this part of the image needs to be uploaded again
    texture_area: Option<Rect>,
    /// Frames that arrived late in a pass, for the start of the next one, in their order
    held_frames: Vec<Frame>,
    /// Initialized only when an image has pixels to upload.
    renderer: Option<GlowRenderer>,
    /// Tiles covering the current image. One tile for images that fit in the
    /// renderer's tile size; a grid for anything larger.
    image_tiles: Vec<GlowTile>,
    stage: glow_renderer::Stage,
    /// Format of the uploaded image (selects the channel swizzle)
    image_format: TexFormat,
    /// Some pixels of the uploaded image are not opaque
    image_transparent: bool,
    /// The animation that is playing, with its frames and its clock
    animation: Option<Animation>,
    /// 哪一次載入失敗了，換下一張就不算
    failed_load: Option<usize>,
    failure_reason: String,
    overlay: overlay::Overlay,
    /// Checker texture for transparency grid
    checker_texture: Option<egui::TextureHandle>,
    /// Set when a new image arrives; cleared after upload resets the view
    reset_after_upload: bool,
    /// The position stored for an image of the compare list that is being shown
    compare_geometry: Option<ImageGeometry>,
    /// True if the most recent frame is from an image in the compare menu
    last_frame_was_compared_image: bool,
    /// True if two fingers on a trackpad scrolled last, not a mouse wheel
    trackpad_scrolled: bool,
    /// A pinch on a touchpad that Windows gives as Ctrl and the wheel
    wheel_pinch: WheelPinch,
    /// Updates system theme during runtime
    last_system_theme: Option<egui::Theme>,
    /// When the current file was last checked for changes on disk
    last_file_check: Instant,
    /// 視窗要檢查一次有沒有完整在螢幕（扣掉工作列）裡：開程式時、螢幕或解析度變了時
    fit_window: bool,
    /// 上次看到的螢幕大小，變了就再檢查
    last_monitor_size: Option<egui::Vec2>,
    /// 換螢幕後視窗停在哪裡、從什麼時候開始沒動：用系統標題列拖的時候 egui 看不到
    /// 滑鼠按著，要等視窗停穩才夾回，拖到一半不會跳
    window_settled: Option<(egui::Pos2, Instant)>,
    /// 開程式那次不用等停穩
    window_fitted_once: bool,
    /// Fonts of the system for scripts the built-in fonts do not cover
    system_fonts: SystemFonts,
    /// The file picker may prepare one visible still without displaying it.
    #[cfg(not(feature = "file_open"))]
    open_hint: Option<std::path::PathBuf>,
}

/// The frames of an animation and the time to show the next one. The frames
/// arrive from the loader thread while the first ones are already playing.
struct Animation {
    frames: Vec<(Arc<DynamicImage>, Duration)>,
    current: usize,
    /// When the frame after the current one is due
    next_switch: Instant,
    /// All frames are here, playback wraps around at the end
    complete: bool,
    /// How often the file asks to play it, `None` for forever
    plays: Option<u32>,
    /// How often it was played to the end
    played: u32,
    /// All plays are done, the last frame stays
    finished: bool,
}

impl Animation {
    fn new() -> Self {
        Self {
            frames: Vec::new(),
            current: 0,
            next_switch: Instant::now(),
            complete: false,
            plays: None,
            played: 0,
            finished: false,
        }
    }

    /// Frames without a delay play at 25 fps, nothing plays faster than 60 fps
    fn delay(delay_ms: u32) -> Duration {
        Duration::from_millis(if delay_ms > 0 {
            delay_ms.max(17) as u64
        } else {
            40
        })
    }

    fn push(&mut self, image: Arc<DynamicImage>, delay_ms: u32) {
        if self.frames.is_empty() {
            self.next_switch = Instant::now() + Self::delay(delay_ms);
        }
        self.frames.push((image, Self::delay(delay_ms)));
    }

    /// 要播幾次，`None` 是一直重複。重複播開著就一直播，關著播一次，沒切過照檔案
    fn plays_for(&self, repeat: Option<bool>) -> Option<u32> {
        match repeat {
            Some(true) => None,
            Some(false) => Some(1),
            None => self.plays,
        }
    }

    /// 回到第一格重新播，回傳第一格
    fn restart(&mut self, now: Instant) -> Option<Arc<DynamicImage>> {
        let (image, delay) = self.frames.first().map(|(i, d)| (i.clone(), *d))?;
        self.current = 0;
        self.played = 0;
        self.finished = false;
        self.next_switch = now + delay;
        Some(image)
    }

    /// The frame to show now, if it is time for a new one
    fn advance(&mut self, now: Instant, repeat: Option<bool>) -> Option<Arc<DynamicImage>> {
        // 播完停住後才打開重複播：從第一格接著播
        if self.finished && self.frames.len() > 1 && self.plays_for(repeat).is_none() {
            return self.restart(now);
        }
        if self.frames.len() < 2 || self.finished || now < self.next_switch {
            return None;
        }
        let next = self.current + 1;
        if next < self.frames.len() {
            self.current = next;
        } else if self.complete {
            self.played += 1;
            if self.plays_for(repeat).is_some_and(|plays| self.played >= plays) {
                self.finished = true;
                return None;
            }
            self.current = 0;
        } else {
            // the rest is still being decoded, the next frame arrives from the loader
            return None;
        }
        let (image, delay) = &self.frames[self.current];
        // The next frame is due one delay after this one was due, not after it was
        // shown, or the small lateness of every wake-up adds up and the animation
        // plays too slow. After a long gap, a hidden window for example, start over.
        self.next_switch = if now.duration_since(self.next_switch) < *delay {
            self.next_switch + *delay
        } else {
            now + *delay
        };
        Some(image.clone())
    }

    /// How long until the next frame is due, if one is known
    fn wake_in(&self, now: Instant) -> Option<Duration> {
        let has_next = self.current + 1 < self.frames.len() || self.complete;
        (self.frames.len() > 1 && has_next && !self.finished)
            .then(|| self.next_switch.saturating_duration_since(now))
    }
}

enum SystemFonts {
    /// Holds the built-in fonts, the system fonts are added to them
    NotLoaded(Box<FontDefinitions>),
    Loading(std::sync::mpsc::Receiver<FontDefinitions>),
    Loaded,
}

impl OculanteApp {
    pub fn new(mut state: OculanteState) -> Self {
        // Ignore a previously selected individual channel or expert mode.
        state.persistent_settings.current_channel = ColorChannel::Rgba;
        state.persistent_settings.advanced_edit = false;
        Self {
            state,
            first_frame: true,
            texture_dirty: false,
            texture_area: None,
            held_frames: Vec::new(),
            renderer: None,
            image_tiles: Vec::new(),
            stage: Default::default(),
            image_format: TexFormat::Rgba8,
            image_transparent: false,
            animation: None,
            failed_load: None,
            failure_reason: String::new(),
            overlay: Default::default(),
            checker_texture: None,
            reset_after_upload: false,
            compare_geometry: None,
            last_frame_was_compared_image: false,
            trackpad_scrolled: false,
            wheel_pinch: WheelPinch::default(),
            last_system_theme: None,
            last_file_check: Instant::now(),
            fit_window: true,
            last_monitor_size: None,
            window_settled: None,
            window_fitted_once: false,
            system_fonts: SystemFonts::Loaded,
            #[cfg(not(feature = "file_open"))]
            open_hint: None,
        }
    }

    /// Load the fonts of the system once text needs them. Reading them takes a
    /// moment and tens of megabytes, so it happens on demand and in the background.
    fn update_system_fonts(&mut self, ctx: &egui::Context) {
        if matches!(self.system_fonts, SystemFonts::Loaded) {
            return;
        }
        if !system_fonts_wanted() {
            // Text that comes from outside: paths and whatever is typed or pasted
            if let Some(path) = &self.state.current_path {
                want_system_fonts_for(&path.to_string_lossy());
            }
            for path in &self.state.volatile_settings.recent_images {
                want_system_fonts_for(&path.to_string_lossy());
            }
            // Looked at outside of `input`: wanting the fonts asks for a repaint, which
            // needs the context `input` holds. Typing 日 into a text field froze the app.
            let (typed, composing) = ctx.input(|i| {
                let typed: Vec<String> = i
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Text(text) | egui::Event::Paste(text) => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
                let composing = i.events.iter().any(|e| matches!(e, egui::Event::Ime(_)));
                (typed, composing)
            });
            for text in &typed {
                want_system_fonts_for(text);
            }
            if composing {
                want_system_fonts_for_ime();
            }
            if !system_fonts_wanted() {
                return;
            }
        }
        match std::mem::replace(&mut self.system_fonts, SystemFonts::Loaded) {
            SystemFonts::NotLoaded(fonts) => {
                let (sender, receiver) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    _ = sender.send(load_system_fonts(*fonts));
                    request_repaint();
                });
                self.system_fonts = SystemFonts::Loading(receiver);
            }
            SystemFonts::Loading(receiver) => match receiver.try_recv() {
                Ok(fonts) => ctx.set_fonts(fonts),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.system_fonts = SystemFonts::Loading(receiver)
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            },
            SystemFonts::Loaded => {}
        }
    }

    fn stage_options(&self) -> glow_renderer::Options {
        let p = &self.state.persistent_settings;
        glow_renderer::Options {
            filter: TexFilter {
                linear_min: p.linear_min_filter,
                linear_mag: p.linear_mag_filter,
                mipmaps: p.use_mipmaps,
            },
            color: p.decoders.color_management,
        }
    }

    fn plain_still(&self) -> bool {
        self.state.is_loaded
            && self.state.shown_path.is_some()
            && self.state.shown_path == self.state.current_path
            && self.animation.is_none()
            && !self.state.animated
            && !self.last_frame_was_compared_image
            && !self.state.network_mode
            && !self.state.persistent_settings.edit_enabled
            && !self.state.persistent_settings.info_enabled
            && !self.state.settings_enabled
            && self.state.persistent_settings.current_channel == ColorChannel::Rgba
            && self.state.edit_state.result_pixel_op.width() == 0
            && self.state.edit_state.result_image_op.width() == 0
            && !self.state.edit_state.simple.busy()
            && self.state.sequence().is_none()
            && self.state.player.cache.cache_size >= 2
    }

    fn idle_upload(&mut self, ctx: &egui::Context, frame: &eframe::Frame, next: Option<std::path::PathBuf>) {
        let (Some(gl), Some(renderer)) = (frame.gl(), &self.renderer) else { return };
        if !self.plain_still() || self.state.window_was_open || self.texture_dirty || self.texture_area.is_some() {
            self.stage.clear(gl,renderer);
            return;
        }
        let options = self.stage_options();
        let load = self.state.player.current_load();
        if let Some(next) = next {
            self.stage.plan(gl,renderer,next,load,options);
        }
        let cache = &self.state.player.cache;
        let budget = cache.spare_bytes().min(cache.byte_budget / 4);
        self.stage.step(gl,renderer,ctx,load,options,budget,|path| {
            cache.get(path,0).or_else(|| cache.ahead.peek(path,options.color))
        });
    }

    /// Upload or re-upload the current image as GL texture tile(s).
    /// Channel selection happens in the shader, so this is only needed when pixels change.
    fn upload_image_to_glow(&mut self, gl: &glow::Context) {
        if self.renderer.is_none() {
            self.renderer = Some(GlowRenderer::new(gl));
        }
        let Some(renderer) = &self.renderer else { return };

        // Prefer the edit result if present. Animations show their frames unedited.
        let edit_result = &self.state.edit_state.result_pixel_op;
        let img = if edit_result.width() > 0 && self.animation.is_none() {
            edit_result
        } else {
            match &self.state.current_image {
                Some(img) => img,
                None => return,
            }
        };

        let (w, h) = (img.width(), img.height());

        // 8 bit images are uploaded as they are, everything else is converted first
        let (format, layout) = glow_renderer::texture_layout(img);
        debug!("Uploading {:?} as {:?}", img.color(), format);
        let bytes = layout.as_bytes();

        let options = self.stage_options();
        let filter = options.filter;

        self.image_transparent = glow_renderer::has_transparency(bytes, format);
        let premultiply = self.premultiply();

        // Only a freshly accepted, normal still may claim a complete transfer.
        // Never bypass file validation, metadata, history or saved edit processing.
        let prepared = if self.state.new_image_loaded && self.plain_still()
            && let (Some(image), Some(path)) = (&self.state.current_image, &self.state.shown_path)
        {
            self.stage.take(image, self.state.player.current_load(), path, options)
        } else {
            None
        };
        self.stage.clear(gl, renderer);
        if let Some(tiles) = prepared {
            renderer.delete_tiles(gl, std::mem::replace(&mut self.image_tiles, tiles));
        } else if !renderer.update_tiles(
            gl,
            &mut self.image_tiles,
            bytes,
            w,
            h,
            format,
            filter,
            premultiply,
        ) {
            let old = std::mem::take(&mut self.image_tiles);
            renderer.delete_tiles(gl, old);
            self.image_tiles = renderer.create_tiles(gl, bytes, w, h, format, filter, premultiply);
        }
        self.image_format = format;

        self.update_loaded_geometry((w, h));
        self.texture_dirty = false;
        self.texture_area = None;
    }

    fn update_loaded_geometry(&mut self, dimensions: (u32, u32)) {
        self.state.image_geometry.dimensions = dimensions;
        if self.last_frame_was_compared_image {
            // A compared image goes to the position stored for it, unless the view
            // is to be kept across the compared images. It is never fitted anew.
            if let Some(geometry) = self.compare_geometry.take()
                && !self.state.persistent_settings.compare_keep_view
            {
                self.state.image_geometry.scale = geometry.scale;
                self.state.image_geometry.offset = geometry.offset;
            }
        } else if !self.state.persistent_settings.keep_view && self.reset_after_upload {
            self.state.reset_image = true;
        }
        self.reset_after_upload = false;
    }

    /// Upload only a part of the edit result, painting changes a little of it at a time
    fn upload_area_to_glow(&mut self, gl: &glow::Context, area: Rect) {
        if !self.update_area_on_gpu(gl, area) {
            self.upload_image_to_glow(gl);
        }
    }

    /// Uploads `area` of the edited image into the textures that hold it. False when they no
    /// longer fit the image, while an animation plays, or without a renderer.
    fn update_area_on_gpu(&self, gl: &glow::Context, area: Rect) -> bool {
        let Some(renderer) = &self.renderer else {
            return false;
        };
        let img = &self.state.edit_state.result_pixel_op;
        let (format, layout) = glow_renderer::texture_layout(img);
        let filter = TexFilter {
            linear_min: self.state.persistent_settings.linear_min_filter,
            linear_mag: self.state.persistent_settings.linear_mag_filter,
            mipmaps: self.state.persistent_settings.use_mipmaps,
        };
        self.animation.is_none()
            && renderer.update_tiles_area(
                gl,
                &self.image_tiles,
                layout.as_bytes(),
                img.width(),
                img.height(),
                format,
                filter,
                area,
            )
    }

    /// Uploads the parts of the image that changed in this pass (annotations or a stroke being
    /// painted) so they appear in the same frame as the overlay drawn over them, not one frame
    /// later. Any other pending frame waits for the next pass. A new image or size is laid out
    /// before it shows.
    fn upload_changed_areas(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let frames: Vec<Frame> = self.state.texture_channel.1.try_iter().collect();
        if frames.is_empty() {
            return;
        }
        let only_areas = frames
            .iter()
            .all(|f| matches!(f, Frame::UpdateTextureArea(_)));
        if !only_areas || !self.held_frames.is_empty() {
            self.held_frames.extend(frames);
            return;
        }
        for f in frames {
            self.process_frame(ctx, f);
        }
        // a whole new upload waits for the next pass, as before
        if self.texture_dirty {
            return;
        }
        let Some(gl) = frame.gl() else {
            return;
        };
        if let Some(area) = self.texture_area.take()
            && !self.update_area_on_gpu(gl, area)
        {
            // the textures no longer fit: the whole image, at the start of the next pass
            self.texture_area = Some(area);
        }
    }

    /// Whether the image is uploaded with its colors multiplied by alpha. Only then are
    /// its edges right when it is zoomed. A single channel shows the colors as they
    /// are, also those under transparency.
    fn premultiply(&self) -> bool {
        self.image_transparent
            && self.state.persistent_settings.current_channel == ColorChannel::Rgba
    }

    /// Upload the image again if it was uploaded for other channels than are shown now
    fn upload_for_channels(&mut self, frame: &eframe::Frame) {
        let Some(tile) = self.image_tiles.first() else {
            return;
        };
        if tile.texture.premultiplied != self.premultiply()
            && let Some(gl) = frame.gl()
        {
            self.upload_image_to_glow(gl);
        }
    }

    fn built_in_fonts() -> FontDefinitions {
        let mut fonts = FontDefinitions::default();
        // No offsets for text or icons, egui 0.36 centres both. The ones the old
        // egui needed put text too high and icons too low.
        fonts
            .font_data
            .insert("inter".to_owned(), Arc::new(FontData::from_static(FONT)));
        fonts.font_data.insert(
            "inter-bold".to_owned(),
            Arc::new(FontData::from_static(BOLD_FONT)),
        );

        // Icon font
        fonts.font_data.insert(
            "icons".to_owned(),
            Arc::new(FontData::from_static(crate::ICON_FONT)),
        );

        // Font families: icons first, then inter (so icon codepoints resolve to icon font)
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "icons".to_owned());
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "inter".to_owned());
        fonts.families.insert(
            FontFamily::Name("bold".to_owned().into()),
            vec!["inter-bold".into()],
        );

        fonts
    }

    /// Schedule the same font selection once. Never wait on it on the UI thread.
    #[cfg(windows)]
    pub fn prepare_fonts(mut self) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("oc-fonts".into()).spawn(move || {
            if tx.send(load_system_fonts(Self::built_in_fonts())).is_ok() {
                request_repaint();
            }
        }).is_ok() {
            self.system_fonts = SystemFonts::Loading(rx);
        }
        self
    }

    /// Set fonts, DPI and theme before the first layout instead of changing them
    /// halfway through the first frame. The regular first pass is the fallback.
    #[cfg(windows)]
    pub fn attach_window(mut self, ctx: &egui::Context) -> Self {
        self.first_frame_setup(ctx);
        self
    }

    fn first_frame_setup(&mut self, ctx: &egui::Context) {
        set_repaint_context(ctx);
        egui_extras::install_image_loaders(ctx);

        // Apply user UI scale on top of system DPI
        ctx.set_zoom_factor(self.state.persistent_settings.ui_scale);
        ctx.options_mut(|o| o.zoom_with_keyboard = false);

        // Fonts of the system for other scripts are loaded once they are needed
        want_system_fonts_for_locale();
        // 介面是中文，一開始就要中文字型
        want_system_fonts_for_ime();
        let mut fonts = Self::built_in_fonts();
        if let SystemFonts::Loading(rx) = &self.system_fonts {
            match rx.try_recv() {
                Ok(ready) => {
                    self.system_fonts = SystemFonts::Loaded;
                    fonts = ready;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.system_fonts = SystemFonts::NotLoaded(Box::new(fonts.clone()));
                }
            }
        } else {
            self.system_fonts = SystemFonts::NotLoaded(Box::new(fonts.clone()));
        }

        apply_theme(&mut self.state, ctx);
        self.last_system_theme = crate::settings::system_theme(ctx);
        ctx.set_fonts(fonts);

        // Load checker texture for transparency grid (once)
        let checker_data = include_bytes!("../res/checker.png");
        if let Ok(checker_img) = image::load_from_memory(checker_data) {
            let rgba = checker_img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            self.checker_texture = Some(ctx.load_texture(
                "checker",
                color_image,
                egui::TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    minification: egui::TextureFilter::Nearest,
                    wrap_mode: egui::TextureWrapMode::Repeat,
                    ..Default::default()
                },
            ));
        }

        // 查新版在背景跑，不擋開圖
        self.state.start_update_check(ctx, false);

        self.first_frame = false;
    }

    fn process_load_channel(&mut self) {
        if let Ok(p) = self.state.load_channel.1.try_recv() {
            self.state.current_image = None;
            self.state.load(&p);
            if let Some(dir) = p.parent() {
                self.state.volatile_settings.last_open_directory = dir.to_path_buf();
            }
            self.state.scrubber.fixed_paths = false;
        }
    }

    fn process_texture_channel(&mut self, ctx: &egui::Context) {
        let mut frames = std::mem::take(&mut self.held_frames);
        frames.extend(self.state.texture_channel.1.try_iter());
        for frame in frames {
            self.process_frame(ctx, frame);
        }
    }

    fn process_frame(&mut self, ctx: &egui::Context, frame: Frame) {
        // 換圖後才到的舊格子丟掉，畫面、is_loaded、shown_path 都不動
        let Some((frame, source)) =
            crate::utils::current_frame(frame, self.state.player.current_load())
        else {
            return;
        };
        // The frames of an animation go to the animation, the clock in `ui` shows them
        match frame {
            Frame::Animation(img, delay) => {
                if let Some(animation) = &mut self.animation {
                    animation.push(img, delay);
                }
                return;
            }
            Frame::Item { path, item, count } => {
                // only the newest load reports, but the file may have changed since
                if self.state.current_path.as_ref() == Some(&path) {
                    self.state.set_item(&path, item, Some(count));
                    ctx.request_repaint();
                }
                return;
            }
            Frame::AnimationEnd(plays) => {
                if let Some(animation) = &mut self.animation {
                    animation.complete = true;
                    animation.plays = plays;
                    // Every GIF arrives as an animation. One with a single frame is a
                    // still image, so filters and edits apply to it.
                    if animation.frames.len() < 2 {
                        self.animation = None;
                        self.texture_dirty = true;
                    }
                }
                return;
            }
            _ => {}
        }

        // 上一張圖的局部重繪不能宣告下一次載入已完成。
        if !matches!(&frame, Frame::UpdateTexture | Frame::UpdateTextureArea(_)) {
            self.state.is_loaded = true;
        }
        self.last_frame_was_compared_image = matches!(frame, Frame::CompareResult(_, _));
        if let Frame::CompareResult(_, geometry) = &frame {
            self.compare_geometry = Some(*geometry);
        }

        // Update scrubber on new images
        // Also match Animation if an AnimationStart was drained
        if matches!(&frame, Frame::AnimationStart(_) | Frame::Still(_)) {
            if let Some(path) = &self.state.current_path {
                if self.state.scrubber.has_folder_changed(path) && !self.state.scrubber.fixed_paths
                {
                    self.state.scrubber = crate::scrubber::Scrubber::new(
                        path,
                        self.state.volatile_settings.file_sort,
                    );
                    self.state.scrubber.wrap = self.state.persistent_settings.wrap_folder;
                } else {
                    let list = &self.state.scrubber;
                    let index = current_or_find(&list.entries, list.index, path);
                    if index < self.state.scrubber.entries.len() {
                        self.state.scrubber.index = index;
                    }
                }
            }

            // Update recent images
            if let Some(path) = &self.state.current_path
                && self.state.persistent_settings.max_recents > 0
                && !self.state.volatile_settings.recent_images.contains(path)
            {
                self.state
                    .volatile_settings
                    .recent_images
                    .push_front(path.clone());
                self.state
                    .volatile_settings
                    .recent_images
                    .truncate(self.state.persistent_settings.max_recents.into());
            }
        }

        if !matches!(
            frame,
            Frame::EditResult(_) | Frame::UpdateTexture | Frame::UpdateTextureArea(_)
        ) {
            // a new image, its numbers are computed when the info panel shows them
            self.state.image_metadata = None;
            // 讀檔送來的圖才知道是哪個檔案；剪貼簿、網路的圖沒有檔案
            self.state.shown_path = source.clone();
            self.state.image_version += 1;
            self.state.edit_state.result_pixel_op = Default::default();
            self.state.edit_state.result_image_op = Default::default();
            self.state.edit_state.stroke_drawing = Default::default();
            self.state.edit_state.annotate.new_image();
            // 拉框拉到一半換圖：先把暫停的裁切、調大小放回去，不然開著「換圖保留編輯」時
            // 它們會一直關著
            if self.state.edit_state.simple.busy() {
                crate::ui::simple_edit::cancel_modes(&mut self.state);
            }
            if !self.state.persistent_settings.keep_edits {
                self.state.edit_state = Default::default();
            }
            // 拉到一半的裁切框屬於上一張圖
            self.state.edit_state.simple = Default::default();
            self.state.edit_state.block_panning = false;
            // Edits saved for this image or its folder take over. Not right after the
            // simple panel saved over the file: they are in its pixels already.
            let just_saved = self.state.skip_saved_edits.take();
            if let Some(path) = &self.state.current_path
                && just_saved.as_ref() != Some(path)
                && let Some(saved) = crate::image_editing::saved_edits(path)
            {
                match saved {
                    Ok((edit_state, message)) => {
                        self.state.edit_state = edit_state;
                        self.state.persistent_settings.edit_enabled = true;
                        self.state.send_message_info(message);
                    }
                    Err(message) => self.state.send_message_err(&message),
                }
            }
        }

        match frame {
            Frame::Still(img) | Frame::CompareResult(img, _) => {
                debug!("Received image {}x{}", img.width(), img.height());

                // Insert into cache for fast back/forth navigation
                if self.state.persistent_settings.max_cache != 0
                    // 貼上、網路來的圖不屬於任何檔案，存進去的話切回來會換成別張
                    && let Some(p) = source.clone()
                {
                    let item = self.state.current_item();
                    self.state.player.cache.insert(&p, item, img.clone());
                }

                self.state.current_image = Some(img);
                self.state.new_image_loaded = true;
                self.texture_dirty = true;
                self.animation = None;
                self.reset_after_upload = true;
                ctx.request_repaint();
            }
            Frame::AnimationStart(img) => {
                debug!("Animation start {}x{}", img.width(), img.height());
                self.state.current_image = Some(img);
                self.state.new_image_loaded = true;
                self.reset_after_upload = true;
                self.texture_dirty = true;
                self.animation = Some(Animation::new());
                ctx.request_repaint();
            }
            Frame::EditResult(img) => {
                self.state.current_image = Some(img);
                self.texture_dirty = true;
                ctx.request_repaint();
            }
            Frame::UpdateTexture => {
                debug!("received UpdateTexture");
                self.texture_dirty = true;
                self.state.edit_version += 1;
                ctx.request_repaint();
            }
            Frame::UpdateTextureArea(area) => {
                self.state.edit_version += 1;
                self.texture_area = Some(
                    self.texture_area
                        .map_or(area, |before| rect_union(before, area)),
                );
                ctx.request_repaint();
            }
            // handled at the top
            Frame::Animation(..)
            | Frame::AnimationEnd(_)
            | Frame::Item { .. }
            | Frame::Loaded { .. } => {}
        }

        // Update window title
        set_title(ctx, &mut self.state);
    }

    /// 圖打不開：檔案真的不見了就從「最近開啟」拿掉；還停在這一張才清畫面，
    /// 換圖後才到的舊錯誤不動現在的圖
    fn load_failed(&mut self, load: usize, path: &std::path::Path, missing: bool, text: String) {
        if missing {
            self.state.volatile_settings.recent_images.retain(|p| p != path);
        }
        if load != self.state.player.current_load() {
            return;
        }
        let reason = text.split_once('\n').map_or(text.as_str(), |(_, reason)| reason);
        self.failure_reason = if missing {
            format!("檔案已經被移走或刪除\n{reason}")
        } else {
            reason.to_owned()
        };
        self.state.current_image = None;
        self.state.is_loaded = true;
        self.animation = None;
        self.failed_load = Some(load);
    }

    fn process_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.state.message_channel.1.try_recv() {
            match msg {
                Message::LoadError { load, path, missing, text } => {
                    self.load_failed(load, &path, missing, text);
                    if self.failed_load == Some(load) {
                        // 標題不能還寫著上一張的檔名
                        set_title(ctx, &mut self.state);
                    }
                }
                Message::Info(m) if self.state.current_image.is_some()
                    && !self.state.persistent_settings.zen_mode
                    && !self.state.persistent_settings.edit_enabled => self.overlay.notify(ctx, m),
                Message::Info(m) => {
                    self.state
                        .toasts
                        .info(m)
                        .duration(Some(Duration::from_secs(1)));
                }
                Message::Warning(m) => {
                    self.state.toasts.warning(m);
                }
                Message::Error(m) => {
                    self.state.toasts.error(m);
                }
                Message::Saved(_) => {
                    self.state.toasts.info("已儲存");
                }
            }
        }
    }
}

/// Wheel events arrive before layout updates pointer_over_ui. Check the
/// current position too, so moving onto a sidebar and scrolling in the
/// same frame cannot also zoom or navigate the picture behind the panel.
fn canvas_wheel_allowed(ctx: &egui::Context, state: &OculanteState) -> bool {
    if state.pointer_over_ui || state.window_was_open || window_open(ctx, state)
        || egui::Popup::is_any_open(ctx)
    {
        return false;
    }
    let pos = ctx.input(|i| i.pointer.hover_pos());
    pos.is_none_or(|p| {
        !overlay::intercepts(ctx, state, p)
            && crate::image_editing::canvas_rect(ctx).contains(p)
            && ctx.layer_id_at(p).is_none_or(|layer| layer.order == egui::Order::Background)
    })
}

fn reset_to_canvas(ctx: &egui::Context, state: &mut OculanteState, canvas_rect: egui::Rect) {
    // 最小化或面板暫時佔滿視窗時，保留倍率、位置和待處理的重設。
    if !canvas_rect.is_finite() || !canvas_rect.is_positive() {
        return;
    }
    if state.reset_image
        && let Some(current_image) = &state.current_image
    {
        // the area the bar and the panels leave, as in 0.9.6: fitted to the whole
        // window, the image went under them
        let draw_area = canvas_rect;
        let window_size = Vector2::new(draw_area.width(), draw_area.height());
        // 轉向、裁切過的圖，照畫面上的大小放
        let (w, h) = state.image_geometry.dimensions;
        let img_size = if w > 0 && h > 0 {
            Vector2::new(w as f32, h as f32)
        } else {
            current_image.size_vec()
        };
        let scaled_to_fit = window_size.component_div(&img_size).amin();
        state.image_geometry.scale = if state.persistent_settings.auto_scale {
            scaled_to_fit
        } else {
            scaled_to_fit.min(1.0)
        };
        // Align the edited size to the same canvas as subsequent zooms.
        center_image(state, canvas_rect);
        state.reset_image = false;
        ctx.request_repaint();
    }
}

const FILE_CHECK: Duration = Duration::from_millis(800);

fn watch_deadline(windows: bool, active: bool, elapsed: Duration) -> Option<Duration> {
    (windows && active).then(|| FILE_CHECK.saturating_sub(elapsed))
}

#[test]
fn static_view_wakes_for_file_changes_without_polling_every_frame() {
    assert_eq!(watch_deadline(true, true, Duration::ZERO), Some(FILE_CHECK));
    assert_eq!(watch_deadline(true, true, Duration::from_millis(600)), Some(Duration::from_millis(200)));
    assert_eq!(watch_deadline(true, true, FILE_CHECK), Some(Duration::ZERO));
    assert_eq!(watch_deadline(true, true, Duration::MAX), Some(Duration::ZERO));
    assert_eq!(watch_deadline(true, false, Duration::ZERO), None);
    assert_eq!(watch_deadline(false, true, Duration::ZERO), None);
}

impl eframe::App for OculanteApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx_owned = ui.ctx().clone();
        let ctx = &ctx_owned;
        self.keep_window_on_screen(ctx);

        // Initialize on first frame
        if self.first_frame {
            self.first_frame_setup(ctx);
        } else if self.state.persistent_settings.theme == ColorTheme::System {
            let current_system_theme = crate::settings::system_theme(ctx);
            if current_system_theme != self.last_system_theme {
                self.last_system_theme = current_system_theme;
                apply_theme(&mut self.state, ctx);
            }
        }

        self.update_system_fonts(ctx);

        // The lightweight Windows UI no longer exposes the old debug switch.
        // Ignore its saved value without overwriting it for older installations.
        if !cfg!(windows) && self.state.persistent_settings.force_redraw {
            ctx.request_repaint();
        }

        // Files that Finder asked the app to open
        #[cfg(target_os = "macos")]
        {
            let files = crate::mac::take_opened_files();
            if !files.is_empty() {
                open_paths(&mut self.state, files);
            }
        }

        self.state.poll_update_check();

        // File names piped in at startup arrive from a background thread
        if let Some(receiver) = &self.state.piped_paths {
            match receiver.try_recv() {
                Ok(paths) => {
                    self.state.piped_paths = None;
                    open_paths(&mut self.state, paths);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.state.piped_paths = None,
            }
        }

        // Wake on the original file watch deadline, even if there is no input.
        // Do not keep checking an empty window, or poll a minimized window.
        let visible = ctx.input(|i| i.viewport().minimized != Some(true));
        if let Some(path) = &self.state.current_path {
            let active = !self.state.network_mode && visible;
            let elapsed = self.last_file_check.elapsed();
            if active && elapsed >= FILE_CHECK {
                self.last_file_check = Instant::now();
                self.state.player.check_modified(path);
            }
            if let Some(wait) = watch_deadline(cfg!(windows), active, self.last_file_check.elapsed()) {
                ctx.request_repaint_after(wait);
            }
        }

        // Update window size
        let screen_rect = ctx.content_rect();
        let window_size = Vector2::new(screen_rect.width(), screen_rect.height());
        // By resetting the image, we make it fill the window on resize
        if self.state.persistent_settings.fit_image_on_window_resize
            && window_size != self.state.window_size
            && self.state.window_size != Vector2::zeros()
        {
            self.state.reset_image = true;
        }
        self.state.window_size = window_size;
        follow_fullscreen(ctx, &mut self.state);

        // Process channels
        self.process_load_channel();
        self.process_texture_channel(ctx);
        self.process_messages(ctx);
        let load_before_input = self.state.player.current_load();

        // 關閉圖片時播放中的動畫也停掉，不然下一格又把圖放回畫面
        if std::mem::take(&mut self.state.close_requested) {
            self.animation = None;
            if self.state.current_path.is_none() && self.state.current_image.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{} | {}", crate::utils::APP_NAME, app_version())));
            }
        }

        // Show the next frame of an animation when it is due, and come back for the one after
        let replay = std::mem::take(&mut self.state.replay_requested);
        if let Some(animation) = &mut self.animation {
            let now = Instant::now();
            let repeat = self.state.persistent_settings.repeat_animation;
            let was_playing = !animation.finished;
            let image = if replay {
                animation.restart(now)
            } else {
                animation.advance(now, repeat)
            };
            if let Some(image) = image {
                self.state.current_image = Some(image);
                self.texture_dirty = true;
            }
            // 自己關掉重複播的不用再說；照檔案次數停下來的說一聲，不然像是當掉
            if was_playing && animation.finished && repeat.is_none() {
                let plays = animation.plays.unwrap_or(1);
                self.state.toasts.info(format!("動圖播完了（檔案設定播 {plays} 次）"));
            }
            if let Some(wait) = animation.wake_in(now) {
                ctx.request_repaint_after(wait);
            }
        }

        // Upload image to the GPU if needed, in the same pass as the frame that arrived
        if self.texture_dirty
            && let Some(gl) = frame.gl()
        {
            debug!("Texture was dirty. uploading");
            self.upload_image_to_glow(gl);
        } else if let Some(area) = self.texture_area.take()
            && let Some(gl) = frame.gl()
        {
            self.upload_area_to_glow(gl, area);
        }

        // Mouse
        let pointer_pos = ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default();
        let new_cursor = Vector2::new(pointer_pos.x, pointer_pos.y);
        self.state.mouse_delta = new_cursor - self.state.cursor;
        self.state.cursor = new_cursor;

        // 畫面上是編輯結果就用它的大小（轉向後寬高對調），跟上傳貼圖時選的同一張
        if let Some(dims) = crate::utils::shown_dimensions(
            self.state.current_image.as_deref(),
            &self.state.edit_state.result_pixel_op,
            self.animation.is_some(),
        ) {
            self.state.image_geometry.dimensions = dims;
        }

        // Only editing controls own drags. Never translate the base image.
        self.state.drag_enabled = false;
        let trackpad_pans =
            cfg!(target_os = "macos") && self.state.persistent_settings.trackpad_pans;
        if cfg!(target_os = "macos") {
            let _ = ctx.input(|i| trackpad_pan(&i.events, &mut self.trackpad_scrolled));
        }
        // On macOS a wheel zooms by its events, at most a notch each, see `wheel_notches`
        let wheel_notches = if cfg!(target_os = "macos") {
            let line = ctx.options(|o| o.input_options.line_scroll_speed);
            ctx.input(|i| wheel_notches(&i.events, line))
        } else {
            vec![]
        };
        let scroll_delta =
            if cfg!(target_os = "macos") && (!self.trackpad_scrolled || trackpad_pans) {
                0.
            } else {
                ctx.input(|i| i.smooth_scroll_delta.y)
            };
        let wheel_pinch = cfg!(target_os = "windows").then_some(&mut self.wheel_pinch);
        let (browse, pinch) = ctx.input(|i| browse_and_pinch(&i.events, i.time, wheel_pinch));
        let pinch = pinch * ctx.input(touch_zoom);
        if canvas_wheel_allowed(ctx, &self.state) {
            match browse {
                1 => next_image(&mut self.state),
                -1 => prev_image(&mut self.state),
                _ => {}
            }
            if scroll_delta != 0.0 {
                let delta = scroll_zoom(
                    scroll_delta,
                    self.trackpad_scrolled,
                    self.state.persistent_settings.zoom_multiplier,
                    self.state.image_geometry.scale,
                );
                zoom_at_cursor(&mut self.state, delta);
            }
            for notch in wheel_notches {
                let delta = scroll_zoom(
                    notch,
                    false,
                    self.state.persistent_settings.zoom_multiplier,
                    self.state.image_geometry.scale,
                );
                zoom_at_cursor(&mut self.state, delta);
            }
            if pinch != 1.0 {
                let delta = self.state.image_geometry.scale * (pinch - 1.0);
                zoom_at_cursor(&mut self.state, delta);
            }
        }

        // File drop
        ctx.input(|i| {
            for file in &i.raw.dropped_files {
                let path = file.path();
                if let Some(ext) = path.extension()
                    && SUPPORTED_EXTENSIONS.contains(&ext.to_string_lossy().to_lowercase().as_str())
                {
                    self.state.current_image = None;
                    self.state.load(path);
                }
            }
        });

        // Use the previous canvas for hit testing before this frame lays out its panels.
        center_image(&mut self.state, crate::image_editing::canvas_rect(ctx));

        // Cursor relative
        if self.state.persistent_settings.info_enabled || self.state.edit_state.painting {
            self.state.cursor_relative = pos_from_coord(
                self.state.image_geometry.offset,
                self.state.cursor,
                Vector2::new(
                    self.state.image_geometry.dimensions.0 as f32,
                    self.state.image_geometry.dimensions.1 as f32,
                ),
                self.state.image_geometry.scale,
            );
        }

        // ===== EGUI UI =====
        self.state.animated = self
            .animation
            .as_ref()
            .is_some_and(|animation| animation.frames.len() > 1);
        self.state.animation_file_loops = self
            .animation
            .as_ref()
            .is_none_or(|animation| animation.plays.is_none());
        let state = &mut self.state;

        // Interactions affect a floating window first rather than what's under it, escape for example
        let popup_was_open = egui::Popup::is_any_open(ctx);
        if let Some(id) = state.filebrowser_id.take() {
            crate::ui::open_popup(ctx, Id::new(&id));
        }
        let dialog_was_open = dialog_open(ctx);
        state.window_was_open = state.settings_enabled || dialog_was_open;

        if state.new_image_loaded {
            ctx.memory_mut(|m| m.data.remove::<f64>(Id::new("resize_aspect_ratio")));
        }

        // File browser
        #[cfg(not(feature = "file_open"))]
        {
            let open = Id::new(crate::ui::window_id::OPEN);
            let hint = Id::new("visible_still");
            if crate::ui::is_popup_open(ctx, open) {
                ctx.data_mut(|d| d.remove::<(std::path::PathBuf, bool)>(hint));
                let mut selected = false;
                crate::filebrowser::browse_modal(
                    false,
                    SUPPORTED_EXTENSIONS,
                    &mut state.volatile_settings,
                    |p| {
                        selected = true;
                        let _ = state.load_channel.0.clone().send(p.to_path_buf());
                        ctx.request_repaint();
                    },
                    ctx,
                    open,
                );
                if selected {
                    // The load channel will claim the prepared still next frame.
                    self.open_hint = None;
                } else {
                    let next = ctx.data(|d| d.get_temp::<(std::path::PathBuf, bool)>(hint))
                        .filter(|(_, over)| *over || state.current_image.is_none())
                        .filter(|_| crate::ui::is_popup_open(ctx, open)
                            && !state.network_mode && !state.persistent_settings.edit_enabled
                            && (state.is_loaded || state.current_path.is_none()))
                        .map(|(p, _)| p);
                    if self.open_hint != next {
                        state.player.cache.ahead.cancel();
                        if let Some(p) = &next {
                            state.player.plan_neighbour(p);
                        }
                        self.open_hint = next;
                    }
                }
            } else if self.open_hint.take().is_some() {
                state.player.cache.ahead.cancel();
            }
        }

        // The next and the previous image follow the order chosen in the file browser
        if !state.scrubber.fixed_paths && state.scrubber.sort != state.volatile_settings.file_sort {
            let sort = state.volatile_settings.file_sort;
            match state.current_path.clone() {
                Some(path) => {
                    let wrap = state.scrubber.wrap;
                    state.scrubber = crate::scrubber::Scrubber::new(&path, sort);
                    state.scrubber.wrap = wrap;
                }
                None => state.scrubber.sort = sort,
            }
        }

        let fixed_zoom = overlay::fixed_bar(ui, state);
        self.upload_for_channels(frame);
        let state = &mut self.state;
        show_delete_confirmation_modal(ctx, state);

        // Scrub bar
        if state.persistent_settings.show_scrub_bar {
            egui::Panel::bottom("scrubber")
                .exact_size(22.)
                .show(ui, |ui| {
                    scrubber_ui(state, ui);
                });
        }

        // Edit panel, the annotations take the mouse and the keys when it says so
        state.edit_state.annotate.grab = false;
        if state.persistent_settings.edit_enabled
            && !state.settings_enabled
            && !state.persistent_settings.zen_mode
            && state.current_image.is_some()
        {
            // 標註和梯形校正在面板內讀取按下事件，使用本幀的位置。
            let pointer = ctx.input(|i| i.pointer.interact_pos());
            state.pointer_over_ui = popup_was_open || egui::Popup::is_any_open(ctx)
                || window_open(ctx, state) || pointer.is_none_or(|p| {
                    !ui.available_rect_before_wrap().contains(p)
                        || !crate::image_editing::canvas_rect(ctx).contains(p)
                        || ctx.layer_id_at(p).is_some_and(|l| l.order != egui::Order::Background)
                });
            edit_ui(ui, state, popup_was_open);
        } else if state.edit_state.simple.busy() {
            // 面板關了，拉到一半的裁切框、梯形校正取消，下次打開重算
            crate::ui::simple_edit::cancel_modes(state);
            state.edit_state.simple.changed = true;
        }

        // Info panel
        if state.persistent_settings.info_enabled
            && !state.settings_enabled
            && !state.persistent_settings.zen_mode
            && state.current_image.is_some()
        {
            info_ui(ui, state);
        }

        let canvas_rect = ui.available_rect_before_wrap();
        // A fitted photo should stay fully visible when the side panels open or close.
        // A viewer who chose a particular zoom keeps that magnification.
        let previous = crate::image_editing::canvas_rect(ctx);
        let panels = (
            canvas_rect.right() < screen_rect.right(),
            canvas_rect.left() > screen_rect.left(),
            canvas_rect.top() > screen_rect.top(),
            canvas_rect.bottom() < screen_rect.bottom(),
        );
        let toggled = ctx.data_mut(|d| {
            let id = egui::Id::new("viewer_panels");
            let before = d.get_temp::<(bool, bool, bool, bool)>(id);
            d.insert_temp(id, panels);
            before.is_some_and(|last| last != panels)
        });
        let g = &state.image_geometry;
        if previous.size() != canvas_rect.size()
            && previous.is_finite()
            && was_fitted(previous, g.dimensions, g.scale, state.persistent_settings.auto_scale)
            && (toggled || !canvas_rect.is_positive() || !canvas_rect.is_finite())
        {
            state.reset_image = true;
        }
        // Tools that draw over the image from inside a panel clip to this
        ctx.data_mut(|data| {
            data.insert_temp(Id::new(crate::image_editing::CANVAS_RECT), canvas_rect)
        });
        follow_fullscreen_canvas(ctx, state, canvas_rect);
        let pointer_pos = ctx.input(|i| i.pointer.interact_pos());
        let over_controls = pointer_pos.is_some_and(|p| overlay::intercepts(ctx, state, p));
        let over_floating_layer = pointer_pos
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|layer| layer.order != egui::Order::Background);
        state.pointer_over_ui =
            over_controls || over_floating_layer || pointer_pos.is_none_or(|p| !canvas_rect.contains(p));
        state.mouse_grab = ctx.egui_is_using_pointer()
            || state.edit_state.painting
            || state.pointer_over_ui
            || state.edit_state.block_panning
            || state.edit_state.annotate.grab;
        if !state.mouse_grab && !popup_was_open && !state.window_was_open && !window_open(ctx, state)
            && !egui::Popup::is_any_open(ctx) && state.current_image.is_some()
            && !state.edit_state.simple.busy()
            && (!state.persistent_settings.edit_enabled || state.edit_state.annotate.tool.is_none())
            && ctx.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary))
        {
            toggle_fullscreen(ctx, state);
        }
        // A field that is typed into has the keys. The annotations take only the keys they use
        // out of the input, see `crate::ui::annotate::canvas_ui`: the other shortcuts still work.
        // A menu, a question and the file browser have them too. The settings never had: the
        // image can be changed and zoomed next to them.
        state.key_grab = ctx.egui_wants_keyboard_input() || popup_was_open || dialog_was_open
            || egui::Popup::is_any_open(ctx) || dialog_open(ctx);

        reset_to_canvas(ctx, state, canvas_rect);

        // Settings
        settings_ui(ctx, state);

        // Keyboard shortcuts
        state.key_grab |= ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx);
        if !state.key_grab {
            use shortcuts::InputEvent::*;

            if key_pressed(ctx, state, Fullscreen) {
                toggle_fullscreen(ctx, state);
            } else {
                // Esc 離開全螢幕（工具列全螢幕按鈕的提示這樣寫）。開著的視窗、選單、
                // 拉框和標註要用 Esc 時讓給它們
                let fullscreen = ctx.input(|i| i.viewport().fullscreen).unwrap_or(false);
                let escape =
                    ctx.input(|i| i.modifiers.is_none() && i.key_pressed(egui::Key::Escape));
                let busy = state.window_was_open
                    || egui::Popup::is_any_open(ctx)
                    || state.edit_state.simple.busy()
                    || state.edit_state.annotate.grab;
                if crate::utils::escape_leaves_fullscreen(fullscreen, escape, busy) {
                    toggle_fullscreen(ctx, state);
                }
            }
            if key_pressed(ctx, state, Quit) {
                _ = state.persistent_settings.save_blocking();
                _ = state.volatile_settings.save_blocking();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if key_pressed(ctx, state, ResetView) {
                state.reset_image = true;
            }
            if key_pressed(ctx, state, ZenMode) {
                toggle_zen_mode(state, ctx);
            }
            if key_pressed(ctx, state, InfoMode) {
                state.persistent_settings.info_enabled = !state.persistent_settings.info_enabled;
            }
            if key_pressed(ctx, state, EditMode) {
                state.persistent_settings.edit_enabled = !state.persistent_settings.edit_enabled;
            }
            if key_pressed(ctx, state, ScrubBar) {
                state.persistent_settings.show_scrub_bar =
                    !state.persistent_settings.show_scrub_bar;
            }
            if key_pressed(ctx, state, AlwaysOnTop) {
                state.always_on_top = !state.always_on_top;
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if state.always_on_top {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                }));
            }
            let quick = quick_browse(ctx, state);
            if key_pressed(ctx, state, NextImage) || quick > 0 {
                next_image(state);
            }
            if key_pressed(ctx, state, PreviousImage) || quick < 0 {
                prev_image(state);
            }
            if key_pressed(ctx, state, FirstImage) {
                first_image(state);
            }
            if key_pressed(ctx, state, LastImage) {
                last_image(state);
            }
            if key_pressed(ctx, state, ReplayAnimation) && state.animated {
                state.replay_requested = true;
                ctx.request_repaint();
            }
            if key_pressed(ctx, state, RepeatAnimation) && state.animated {
                let on = state.toggle_animation_repeat();
                state.send_message_info(if on {
                    "重複播放：開"
                } else {
                    "重複播放：關，播完停在最後一格"
                });
                ctx.request_repaint();
            }
            if key_pressed(ctx, state, NextItem)
                && let Some(next) = state
                    .sequence()
                    .filter(|s| s.current + 1 < s.count)
                    .map(|s| s.current + 1)
            {
                state.load_item(next);
            }
            if key_pressed(ctx, state, PreviousItem)
                && let Some(previous) = state.sequence().and_then(|s| s.current.checked_sub(1))
            {
                state.load_item(previous);
            }
            if key_pressed(ctx, state, ZoomActualSize) {
                set_zoom(1.0, None, state);
            }
            if key_pressed(ctx, state, ZoomDouble) {
                set_zoom(2.0, None, state);
            }
            if key_pressed(ctx, state, ZoomThree) {
                set_zoom(3.0, None, state);
            }
            if key_pressed(ctx, state, ZoomFour) {
                set_zoom(4.0, None, state);
            }
            if key_pressed(ctx, state, ZoomFive) {
                set_zoom(5.0, None, state);
            }
            if key_pressed(ctx, state, ZoomIn) {
                let delta = zoomratio(3.5, state.image_geometry.scale);
                let new_scale = state.image_geometry.scale + delta;
                if new_scale > 0.05 && new_scale < 40. {
                    let center = Vector2::new(state.window_size.x / 2., state.window_size.y / 2.);
                    state.image_geometry.offset -= scale_pt(
                        state.image_geometry.offset,
                        center,
                        state.image_geometry.scale,
                        delta,
                    );
                    state.image_geometry.scale += delta;
                }
            }
            if key_pressed(ctx, state, ZoomOut) {
                let delta = zoomratio(-3.5, state.image_geometry.scale);
                let new_scale = state.image_geometry.scale + delta;
                if new_scale > 0.05 && new_scale < 40. {
                    let center = Vector2::new(state.window_size.x / 2., state.window_size.y / 2.);
                    state.image_geometry.offset -= scale_pt(
                        state.image_geometry.offset,
                        center,
                        state.image_geometry.scale,
                        delta,
                    );
                    state.image_geometry.scale += delta;
                }
            }
            if key_pressed(ctx, state, Copy)
                && let Some(img) = effective_image(state)
            {
                clipboard_copy(img);
                state.send_message_info("已複製圖片");
            }
            if key_pressed(ctx, state, CopyPath)
                && let Some(path) = &state.current_path
            {
                clipboard_copy_path(path);
                state.send_message_info("已複製路徑");
            }
            if key_pressed(ctx, state, Paste) {
                match clipboard_to_image() {
                    Ok(img) => {
                        state.current_path = None;
                        state.player.stop();
                        _ = state
                            .player
                            .image_sender
                            .send(crate::utils::Frame::new_still(img));
                        state.send_message_info("已貼上圖片");
                        ctx.request_repaint();
                    }
                    Err(e) => state.send_message_err(&e.to_string()),
                }
            }
            if key_pressed(ctx, state, DeleteFile) {
                // Shared with the delete button in the top bar. Both trigger the same confirmation modal.
                request_delete_current_file(ctx, state);
                state.key_grab |= dialog_open(ctx);
            }
            if key_pressed(ctx, state, ClearImage) {
                clear_image(state);
            }
            if key_pressed(ctx, state, Browse) {
                open_picture(ui, state);
            }
            #[cfg(feature = "turbo")]
            if key_pressed(ctx, state, LosslessRotateRight)
                && let Some(p) = &state.current_path
                && lossless_tx(p, turbojpeg::Transform::op(turbojpeg::TransformOp::Rot90)).is_ok()
            {
                state.reload();
            }
            #[cfg(feature = "turbo")]
            if key_pressed(ctx, state, LosslessRotateLeft)
                && let Some(p) = &state.current_path
                && lossless_tx(p, turbojpeg::Transform::op(turbojpeg::TransformOp::Rot270)).is_ok()
            {
                state.reload();
            }
        }

        // Keyboard navigation happens after the regular texture pass. A ready
        // still can use this frame without waiting for the next vsync. Keep the
        // normal tagged channel, validation, saved edits and fit logic.
        if self.state.player.current_load() != load_before_input
            && self.state.player.ready_load
            && !self.state.is_loaded
            && !self.state.persistent_settings.edit_enabled
            && !self.state.persistent_settings.info_enabled
            && !self.state.settings_enabled
            && !self.state.window_was_open
            && !self.state.edit_state.simple.busy()
            && !self.state.network_mode
            && self.state.sequence().is_none()
            && self.animation.is_none()
        {
            self.process_texture_channel(ctx);
            if self.texture_dirty {
                if let Some(gl) = frame.gl() {
                    self.upload_image_to_glow(gl);
                } else if let Some(img) = &self.state.current_image {
                    // 無 GL 的 egui 視窗也用這次收到的圖片排版。
                    self.update_loaded_geometry((img.width(), img.height()));
                }
                ctx.memory_mut(|m| m.data.remove::<f64>(Id::new("resize_aspect_ratio")));
            }
        }

        // 鍵盤換圖、快取上傳與倍率都就緒才畫浮動列。從列上開始的轉向與
        // 裁切保留 reset_image，下一幀編輯面板算出新尺寸後才套用。
        reset_to_canvas(ctx, &mut self.state, canvas_rect);
        if let Some(label) = fixed_zoom {
            label.paint(self.state.image_geometry.scale);
        }
        self.overlay.show(ctx, &mut self.state, canvas_rect);

        // Floating controls never participate in canvas layout.
        center_image(&mut self.state, canvas_rect);
        // Layout and the fixed zoom anchor must agree before hit testing, even on the first frame.
        let state = &mut self.state;
        if state.edit_state.simple.cropping && state.persistent_settings.edit_enabled
            && !state.settings_enabled && !state.persistent_settings.zen_mode
            && !state.persistent_settings.advanced_edit && state.current_image.is_some()
        {
            let blocked = popup_was_open || state.window_was_open || window_open(ctx, state) || egui::Popup::is_any_open(ctx);
            crate::ui::simple_edit::crop_canvas(
                ctx, &mut state.edit_state.simple, &state.image_geometry, blocked,
                &mut state.edit_state.block_panning,
            );
        }

        // 關閉或載入失敗時清掉舊圖。晚到的錯誤不能取代新圖。
        let failed = self.state.current_path.is_some() && self.failed_load == Some(self.state.player.current_load());
        if self.state.current_image.is_none() && (self.state.current_path.is_none() || failed) {
            if !self.image_tiles.is_empty()
                && let (Some(gl), Some(renderer)) = (frame.gl(), &self.renderer)
            {
                let tiles = std::mem::take(&mut self.image_tiles);
                renderer.delete_tiles(gl, tiles);
            }
            overlay::empty_view(ctx, &mut self.state, canvas_rect, failed.then_some(self.failure_reason.as_str()));
        } else if !self.state.persistent_settings.zen_mode && overlay::loading_due(ctx, &self.state) {
            overlay::loading(ctx, canvas_rect, &self.state);
        }

        // ===== IMAGE RENDERING =====
        // Render image in egui's CentralPanel (behind side panels, below UI)
        let bg = self.state.persistent_settings.background_color;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(bg.to_color32()))
            .show(ui, |ui| {
                if let Some(renderer) = &self.renderer
                    && !self.image_tiles.is_empty()
                {
                    // The image starts on a whole screen pixel. A centred image with an odd
                    // width or height would otherwise sit on half a pixel, and at 100% every
                    // pixel of it would be blended with its neighbour.
                    let pixels_per_point = ui.ctx().pixels_per_point();
                    let offset = self
                        .state
                        .image_geometry
                        .offset
                        .map(|v| (v * pixels_per_point).round() / pixels_per_point);
                    let scale = self.state.image_geometry.scale;
                    let img_w = self.state.image_geometry.dimensions.0 as f32;
                    let img_h = self.state.image_geometry.dimensions.1 as f32;
                    let tiling = self.state.tiling.max(1);

                    // Draw checker background for transparency (single textured quad per tile)
                    if self.state.persistent_settings.show_checker_background
                        && let Some(checker) = &self.checker_texture
                    {
                        // The checker texture tiles via wrap_mode = Repeat.
                        // UV is scaled so the pattern stays a fixed screen size.
                        let checker_px = checker.size()[0] as f32;

                        for rep_y in 0..tiling {
                            for rep_x in 0..tiling {
                                let base_x = offset.x + rep_x as f32 * img_w * scale;
                                let base_y = offset.y + rep_y as f32 * img_h * scale;
                                let img_rect = egui::Rect::from_min_size(
                                    egui::pos2(base_x, base_y),
                                    egui::vec2(img_w * scale, img_h * scale),
                                );
                                // UV repeats = image screen size / checker texture size
                                let repeats_x = (img_w * scale) / checker_px;
                                let repeats_y = (img_h * scale) / checker_px;
                                let checker_uv = egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(repeats_x, repeats_y),
                                );
                                ui.painter()
                                    .image(checker.id(), img_rect, checker_uv, UNTINTED);
                            }
                        }
                    }

                    // The image itself: all tiles are drawn directly with GL in a paint
                    // callback, the channel selection is done by the shader.
                    let mut quads = Vec::with_capacity(self.image_tiles.len() * tiling * tiling);
                    for rep_y in 0..tiling {
                        for rep_x in 0..tiling {
                            let base = [
                                offset.x + rep_x as f32 * img_w * scale,
                                offset.y + rep_y as f32 * img_h * scale,
                            ];
                            quads.extend(self.image_tiles.iter().map(|t| t.quad(base, scale)));
                        }
                    }
                    let shader = renderer.image_shader();
                    let (swizzle_mat, color_offset) = glow_renderer::get_swizzle_mat_vec(
                        self.state.persistent_settings.current_channel,
                        self.image_format,
                    );
                    let swizzle_mat = swizzle_mat.to_cols_array();
                    let color_offset = color_offset.to_array();
                    let cb = egui_glow::CallbackFn::new(move |info, painter| {
                        glow_renderer::paint_quads(
                            painter.gl(),
                            shader,
                            &info,
                            &swizzle_mat,
                            &color_offset,
                            false,
                            &quads,
                        );
                    });
                    ui.painter().add(egui::PaintCallback {
                        rect: ui.max_rect(),
                        callback: Arc::new(cb),
                    });

                    // The outline of the brush while painting
                    if self.state.edit_state.painting
                        && !self.state.pointer_over_ui
                        && let Some(stroke) = self.state.edit_state.paint_strokes.last()
                    {
                        // The brush is as wide as this fraction of the smaller image side
                        let radius = stroke.width * img_w.min(img_h) * scale / 2.;
                        ui.painter().circle_stroke(
                            egui::pos2(self.state.cursor.x, self.state.cursor.y),
                            radius,
                            egui::Stroke::new(1.5, opacity(WHITE, Opacity::Half)),
                        );
                    }

                    // Draw frame around image if enabled
                    if self.state.persistent_settings.show_frame {
                        for rep_y in 0..tiling {
                            for rep_x in 0..tiling {
                                let frame_rect = egui::Rect::from_min_size(
                                    egui::pos2(
                                        offset.x + rep_x as f32 * img_w * scale,
                                        offset.y + rep_y as f32 * img_h * scale,
                                    ),
                                    egui::vec2(img_w * scale, img_h * scale),
                                );
                                ui.painter().rect_stroke(
                                    frame_rect,
                                    0.0,
                                    egui::Stroke::new(1.0, GRAY),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        }
                    }

                    // what Annotate draws over the image, in this layer below windows
                    let overlay = std::mem::take(&mut self.state.edit_state.annotate.overlay);
                    ui.painter()
                        .with_clip_rect(crate::image_editing::canvas_rect(ui.ctx()))
                        .extend(overlay);
                }

            });

        // Automatically hide cursor after a period of inactivity in zen mode
        let hide_delay = self.state.persistent_settings.zen_mode_cursor_timeout;
        if self.state.persistent_settings.zen_mode
            && !self.state.settings_enabled
            && hide_delay > 0.0
        {
            let idle_time = ctx.input(|i| i.pointer.time_since_last_movement());
            if idle_time >= hide_delay && !ctx.is_pointer_over_egui() {
                ctx.set_cursor_icon(egui::CursorIcon::None);
            } else if idle_time < hide_delay {
                ctx.request_repaint_after(Duration::from_secs_f32(hide_delay - idle_time));
            }
        }

        // Repaint if needed
        if self.state.network_mode {
            ctx.request_repaint();
        }
        let mut next_upload = None;
        if self.state.new_image_loaded {
            self.state.new_image_loaded = false;
            if self.state.is_loaded
                && self.state.shown_path == self.state.current_path
                && self.animation.is_none()
                && !self.state.animated
                && !self.last_frame_was_compared_image
                && !self.state.network_mode
                && !self.state.persistent_settings.edit_enabled
                && self.state.sequence().is_none()
                && let Some(shown) = &self.state.shown_path
                && let Some(path) = crate::look_ahead::neighbour(&self.state.scrubber, shown)
            {
                if cfg!(windows) {
                    self.state.player.cache.reserve_neighbour(shown, &path);
                }
                self.state.player.plan_neighbour(&path);
                next_upload = Some(path);
            }
        }

        self.upload_changed_areas(ctx, frame);
        if cfg!(windows) {
            self.idle_upload(ctx, frame, next_upload);
        }

        // Save window geometry into volatile settings for persistence. The window opens
        // with the size inside its frame, Wayland tells no position. Minimized or in full
        // screen it keeps the size it had before.
        let (outer, minimized, fullscreen) = ctx.input(|i| {
            let viewport = i.viewport();
            (viewport.outer_rect, viewport.minimized, viewport.fullscreen)
        });
        if minimized != Some(true) && fullscreen != Some(true) && self.state.window_size.min() >= 1.
        {
            let geometry = &mut self.state.volatile_settings.window_geometry;
            if let Some(outer) = outer {
                geometry.0 = (outer.left() as u32, outer.top() as u32);
            }
            geometry.1 = (
                self.state.window_size.x as u32,
                self.state.window_size.y as u32,
            );
        }
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.on_exit_inner(gl);
    }
}

impl OculanteApp {
    /// 視窗要完整在目前螢幕扣掉工作列的範圍裡：開程式時，和換螢幕、改解析度之後。
    /// 使用者正在拖的時候不動它，放開再檢查。最大化、全螢幕、縮到最小時不管。
    fn keep_window_on_screen(&mut self, ctx: &egui::Context) {
        // 只有 Windows 拿得到工作列的範圍；Wayland 也不給視窗位置，別的系統不管
        if !cfg!(windows) {
            return;
        }
        let (outer, inner, monitor, maximized, fullscreen, minimized, any_down) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.outer_rect,
                v.inner_rect,
                v.monitor_size,
                v.maximized,
                v.fullscreen,
                v.minimized,
                i.pointer.any_down(),
            )
        });
        if monitor.is_some() && monitor != self.last_monitor_size {
            if self.last_monitor_size.is_some() {
                self.fit_window = true;
                self.window_settled = None;
            }
            self.last_monitor_size = monitor;
        }
        if !self.fit_window || any_down {
            return;
        }
        if maximized == Some(true) || fullscreen == Some(true) || minimized == Some(true) {
            self.fit_window = false;
            self.window_fitted_once = true;
            return;
        }
        let (Some(outer), Some(inner)) = (outer, inner) else {
            // 視窗還沒出來，等一下再看
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        if self.window_fitted_once {
            const SETTLE: Duration = Duration::from_millis(500);
            match self.window_settled {
                Some((pos, since)) if pos == outer.min => {
                    let still = since.elapsed();
                    if still < SETTLE {
                        ctx.request_repaint_after(SETTLE - still);
                        return;
                    }
                }
                _ => {
                    self.window_settled = Some((outer.min, Instant::now()));
                    ctx.request_repaint_after(SETTLE);
                    return;
                }
            }
        }
        self.fit_window = false;
        self.window_fitted_once = true;
        self.window_settled = None;
        let ppp = ctx.pixels_per_point();
        let center = outer.center();
        let Some([l, t, r, b]) =
            crate::window_config::work_area_at((center.x * ppp) as i32, (center.y * ppp) as i32)
        else {
            return;
        };
        let area = egui::Rect::from_min_max(
            egui::pos2(l as f32 / ppp, t as f32 / ppp),
            egui::pos2(r as f32 / ppp, b as f32 / ppp),
        );
        // Windows 的外框含看不見的拉伸邊（約 7 像素），差這一點不算超出
        if area.expand(8.).contains_rect(outer) {
            return;
        }
        let fitted = crate::window_config::fit_rect(outer, area);
        if (fitted.min - outer.min).length() < 1. && (fitted.size() - outer.size()).length() < 1. {
            return;
        }
        info!("視窗超出螢幕可用範圍，從 {outer:?} 移到 {fitted:?}");
        if (fitted.size() - outer.size()).length() >= 1. {
            // 外框比內容多出來的是標題列和邊框
            let frame = outer.size() - inner.size();
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fitted.size() - frame));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(fitted.min));
    }

    fn on_exit_inner(&mut self, gl: Option<&glow::Context>) {
        if let (Some(gl), Some(renderer)) = (gl, self.renderer.take()) {
            let tiles = std::mem::take(&mut self.image_tiles);
            renderer.delete_tiles(gl, tiles);
            self.stage.clear(gl, &renderer);
            renderer.destroy(gl);
        }
        info!("Saving settings on exit");
        _ = self.state.persistent_settings.save_blocking();
        _ = self.state.volatile_settings.save_blocking();
    }
}

/// Screen coordinates are egui points. The renderer handles final pixel alignment.
fn centered(area: egui::Rect, dims: (u32, u32), scale: f32) -> Option<Vector2<f32>> {
    let (w, h) = dims;
    if w == 0 || h == 0 || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    if !area.is_finite() || !area.is_positive() {
        return None;
    }
    let (sw, sh) = (w as f32 * scale, h as f32 * scale);
    if !sw.is_finite() || !sh.is_finite() {
        return None;
    }
    let c = area.center();
    let result = Vector2::new(c.x - sw * 0.5, c.y - sh * 0.5);
    result.iter().all(|v| v.is_finite()).then_some(result)
}

fn center_image(state: &mut OculanteState, canvas: egui::Rect) {
    let g = &mut state.image_geometry;
    if let Some(pos) = centered(canvas, g.dimensions, g.scale) {
        g.offset = pos;
    }
}

#[cfg(test)]
mod fixed_canvas_tests {
    use super::centered;
    use egui::{Rect, pos2, vec2};
    use nalgebra::Vector2;
    #[test]
    fn anchors_in_available_canvas_with_sidebar_and_top_bar() {
        let r = Rect::from_min_size(pos2(260., 40.), vec2(800., 600.));
        assert_eq!(centered(r, (200, 400), 1.), Some(Vector2::new(560., 140.)));
        assert_eq!(centered(r, (200, 400), 2.), Some(Vector2::new(460., -60.)));
        assert_eq!(centered(r, (400, 200), 2.), Some(Vector2::new(260., 140.)));
    }
    #[test]
    fn changing_window_or_zoom_keeps_same_visual_center() {
        for w in [300., 601., 1299.] {
            let r = Rect::from_min_size(pos2(12., 36.), vec2(w, 501.));
            for z in [0.001, 0.25, 1., 2.5, 40.] {
                let xy = centered(r, (1101, 1563), z).unwrap();
                assert!((xy.x + 550.5 * z - r.center().x).abs() < 0.003);
                assert!((xy.y + 781.5 * z - r.center().y).abs() < 0.003);
            }
        }
    }
    #[test]
    fn invalid_canvas_and_initial_frames_cannot_poison_geometry() {
        let r = Rect::from_min_size(pos2(0., 0.), vec2(1., 1.));
        for area in [Rect::EVERYTHING, Rect::NOTHING, Rect::ZERO] {
            assert_eq!(centered(area, (1, 1), 1.), None);
        }
        for s in [0., -1., f32::NAN, f32::INFINITY, f32::MAX] {
            assert_eq!(centered(r, (2, 2), s), None);
        }
        assert_eq!(centered(r, (0, 6), 1.), None);
    }
}

/// next/prev already updated the cursor. Keep the old fallback for external opens.
fn current_or_find(entries: &[std::path::PathBuf], at: usize, path: &std::path::Path) -> usize {
    if entries.get(at).is_some_and(|p| p.as_path() == path) {
        return at;
    }
    entries.iter().position(|p| p.as_path() == path).unwrap_or_default()
}

/// Extra keys are available only in the viewer and never shadow an assigned key.
fn quick_browse(ctx: &egui::Context, s: &OculanteState) -> i8 {
    if s.scrubber.len() < 2 || s.persistent_settings.edit_enabled || s.window_was_open
        || s.settings_enabled || s.edit_state.simple.busy() || s.key_grab || s.edit_state.annotate.grab
        || egui::Popup::is_any_open(ctx) || ctx.egui_is_using_pointer() || ctx.egui_wants_keyboard_input()
    {
        return 0;
    }
    let over_controls = ctx.input(|i| i.pointer.interact_pos())
        .is_some_and(|pos| overlay::intercepts(ctx, s, pos));
    ctx.input(|i| {
        if !i.modifiers.is_none() { return 0; }
        let free = |key| i.key_pressed(key) && !s.persistent_settings.shortcuts.values()
            .any(|shortcut| shortcut.modifiers.is_none() && shortcut.keys.contains(&key));
        if free(egui::Key::PageDown) || free(egui::Key::Space)
            || (!s.pointer_over_ui && !over_controls && i.pointer.button_pressed(egui::PointerButton::Extra2)) {
            1
        } else if free(egui::Key::PageUp)
            || (!s.pointer_over_ui && !over_controls && i.pointer.button_pressed(egui::PointerButton::Extra1)) {
            -1
        } else { 0 }
    })
}

#[test]
fn navigation_hint_falls_back_after_resort_or_external_open() {
    use std::path::{Path, PathBuf};
    let list = [PathBuf::from("a.jpg"), PathBuf::from("b.jpg")];
    assert_eq!(current_or_find(&list, 1, &list[1]), 1);
    assert_eq!(current_or_find(&list, 1, &list[0]), 0);
    assert_eq!(current_or_find(&list, 400, &list[1]), 1);
    assert_eq!(current_or_find(&list, 1, Path::new("gone")), 0);
    assert_eq!(current_or_find(&[], 8, &list[1]), 0);
}

fn was_fitted(area: egui::Rect, dims: (u32, u32), scale: f32, enlarge: bool) -> bool {
    if dims.0 == 0 || dims.1 == 0 || !area.is_positive() || !area.is_finite() {
        return false;
    }
    let fit = (area.width() / dims.0 as f32).min(area.height() / dims.1 as f32);
    let expected = if enlarge { fit } else { fit.min(1.) };
    (expected - scale).abs() <= expected * 0.0001
}

#[test]
fn panel_fit_keeps_manual_zoom_and_recognizes_auto_fit() {
    let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400., 900.));
    assert!(was_fitted(area, (1000, 750), 1.2, true));
    assert!(was_fitted(area, (1000, 750), 1., false));
    assert!(!was_fitted(area, (1000, 750), 2.5, true));
    assert!(!was_fitted(area, (0, 0), 1., true));
}

#[test]
fn old_viewer_preferences_open_in_full_color_with_quick_editor() {
    let mut state = OculanteState::default();
    state.persistent_settings.advanced_edit = true;
    state.persistent_settings.current_channel = ColorChannel::Red;
    let app = OculanteApp::new(state);
    assert!(!app.state.persistent_settings.advanced_edit);
    assert_eq!(app.state.persistent_settings.current_channel, ColorChannel::Rgba);
}

#[test]
fn preferences_and_picker_do_not_scroll_the_photo_underneath() {
    let ctx = egui::Context::default();
    let mut state = OculanteState::default();
    state.pointer_over_ui = false;
    state.window_was_open = false;
    state.settings_enabled = false;
    assert!(canvas_wheel_allowed(&ctx, &state));
    state.settings_enabled = true;
    assert!(!canvas_wheel_allowed(&ctx, &state));
    state.settings_enabled = false;
    state.window_was_open = true;
    assert!(!canvas_wheel_allowed(&ctx, &state));
    state.window_was_open = false;
    let picker = egui::Id::new(crate::ui::window_id::OPEN);
    crate::ui::open_popup(&ctx, picker);
    assert!(!canvas_wheel_allowed(&ctx, &state));
    crate::ui::close_popup(&ctx, picker);
    assert!(canvas_wheel_allowed(&ctx, &state));
    state.pointer_over_ui = true;
    assert!(!canvas_wheel_allowed(&ctx, &state));
}

#[test]
fn late_load_error_keeps_the_current_image() {
    let gone = std::path::PathBuf::from("gone.jpg");
    let kept = std::path::PathBuf::from("offline.jpg");
    let mut state = OculanteState::default();
    state.current_image = Some(Arc::new(DynamicImage::new_rgba8(2, 2)));
    state.volatile_settings.recent_images = [gone.clone(), kept.clone()].into();
    let mut app = OculanteApp::new(state);
    let load = app.state.player.current_load();

    app.load_failed(load + 1, &gone, true, "old".into());
    assert!(app.state.current_image.is_some());
    assert_eq!(app.failed_load, None);
    assert_eq!(app.state.volatile_settings.recent_images, [kept.clone()]);

    app.load_failed(load, &kept, false, "now".into());
    assert!(app.state.current_image.is_none());
    assert_eq!(app.failed_load, Some(load));
    assert_eq!(app.state.volatile_settings.recent_images, [kept]);
}

/// 從清單移除最後一張：播放中的動畫也要停，不然下一格又把圖放回畫面
#[test]
fn removing_the_last_image_stops_its_animation() {
    let mut state = OculanteState::default();
    state.current_image = Some(Arc::new(DynamicImage::new_rgba8(2, 2)));
    state.scrubber.entries = vec!["only.gif".into()];
    crate::utils::clear_image(&mut state);
    assert!(state.current_image.is_none());
    assert!(state.close_requested);
}

/// 三格的動圖，每格 100 毫秒，每格的紅色值就是第幾格
#[cfg(test)]
fn three_frames(plays: Option<u32>, start: Instant) -> Animation {
    let mut a = Animation::new();
    for v in 0..3 {
        let pixel = image::Rgba([v, 0, 0, 255]);
        a.push(Arc::new(image::RgbaImage::from_pixel(1, 1, pixel).into()), 100);
    }
    a.complete = true;
    a.plays = plays;
    a.next_switch = start + Duration::from_millis(100);
    a
}

#[cfg(test)]
fn frame_number(image: Option<Arc<DynamicImage>>) -> Option<u8> {
    image.map(|i| i.to_rgba8().get_pixel(0, 0)[0])
}

/// 重複播關著：播完停在最後一格，之後不再換格，也不再排下次喚醒
#[test]
fn repeat_off_stops_on_the_last_frame() {
    let t0 = Instant::now();
    let at = |ms| t0 + Duration::from_millis(ms);
    // 檔案寫無限重複，使用者關掉重複播
    let mut a = three_frames(None, t0);
    assert_eq!(frame_number(a.advance(at(100), Some(false))), Some(1));
    assert_eq!(frame_number(a.advance(at(200), Some(false))), Some(2));
    assert_eq!(frame_number(a.advance(at(300), Some(false))), None);
    assert!(a.finished);
    assert_eq!(a.current, 2, "停在最後一格");
    assert_eq!(frame_number(a.advance(at(900), Some(false))), None);
    assert_eq!(a.wake_in(at(900)), None);
}

/// 重複播開著：播到最後一格後繞回第一格，檔案寫只播一次也一樣
#[test]
fn repeat_on_wraps_around() {
    let t0 = Instant::now();
    let at = |ms| t0 + Duration::from_millis(ms);
    for file in [Some(1), Some(3), None] {
        let mut a = three_frames(file, t0);
        let shown: Vec<_> = (1..=7)
            .map(|step| frame_number(a.advance(at(step * 100), Some(true))))
            .collect();
        assert_eq!(
            shown,
            [Some(1), Some(2), Some(0), Some(1), Some(2), Some(0), Some(1)],
            "{file:?}"
        );
        assert!(!a.finished);
    }
    // 沒切過：照檔案，寫播 2 次就播 2 次
    let mut a = three_frames(Some(2), t0);
    let shown: Vec<_> = (1..=7)
        .map(|step| frame_number(a.advance(at(step * 100), None)))
        .collect();
    assert_eq!(shown, [Some(1), Some(2), Some(0), Some(1), Some(2), None, None]);
    assert!(a.finished);
}

/// 重播：播到一半、播完停住都回到第一格，從頭照常播；停住後才打開重複播也從頭播
#[test]
fn replay_goes_back_to_the_first_frame() {
    let t0 = Instant::now();
    let at = |ms| t0 + Duration::from_millis(ms);
    let mut a = three_frames(None, t0);
    assert_eq!(frame_number(a.advance(at(100), Some(false))), Some(1));
    // 播到一半
    assert_eq!(frame_number(a.restart(at(150))), Some(0));
    assert_eq!(a.current, 0);
    assert_eq!(frame_number(a.advance(at(200), Some(false))), None, "第一格要停滿 100 毫秒");
    assert_eq!(frame_number(a.advance(at(250), Some(false))), Some(1));
    assert_eq!(frame_number(a.advance(at(350), Some(false))), Some(2));
    assert_eq!(frame_number(a.advance(at(450), Some(false))), None);
    assert!(a.finished);
    // 播完停住後重播
    assert_eq!(frame_number(a.restart(at(1000))), Some(0));
    assert!(!a.finished);
    assert_eq!(a.wake_in(at(1000)), Some(Duration::from_millis(100)));
    assert_eq!(frame_number(a.advance(at(1100), Some(false))), Some(1));
    assert_eq!(frame_number(a.advance(at(1200), Some(false))), Some(2));
    assert_eq!(frame_number(a.advance(at(1300), Some(false))), None);
    assert!(a.finished, "重播後一樣只播一次");
    // 停住後打開重複播：從第一格接著播
    assert_eq!(frame_number(a.advance(at(2000), Some(true))), Some(0));
    assert_eq!(frame_number(a.advance(at(2100), Some(true))), Some(1));
    // 還沒解完的動圖也能重播
    let mut partial = Animation::new();
    assert_eq!(frame_number(partial.restart(t0)), None);
    partial.push(three_frames(None, t0).frames[0].0.clone(), 100);
    assert_eq!(frame_number(partial.restart(t0)), Some(0));
}

/// 重複播按鈕亮不亮：沒切過看檔案，切過就照使用者的
#[test]
fn the_repeat_button_shows_what_will_happen() {
    let mut state = OculanteState::default();
    state.persistent_settings.repeat_animation = None;
    state.animation_file_loops = true;
    assert!(state.animation_repeats());
    assert!(!state.toggle_animation_repeat());
    assert_eq!(state.persistent_settings.repeat_animation, Some(false));
    assert!(state.toggle_animation_repeat());
    assert_eq!(state.persistent_settings.repeat_animation, Some(true));
    state.persistent_settings.repeat_animation = None;
    state.animation_file_loops = false;
    assert!(!state.animation_repeats());
}

/// 載入中貼上或關閉圖片：晚到的舊圖和舊錯誤都不能蓋掉現在的畫面
#[test]
fn late_results_do_not_replace_a_pasted_or_closed_image() {
    let path = std::path::PathBuf::from("slow.jpg");
    let mut state = OculanteState::default();
    state.current_image = Some(Arc::new(DynamicImage::new_rgba8(2, 2)));
    let mut app = OculanteApp::new(state);
    let load = app.state.player.current_load();

    // what pasting does before it sends the new image
    app.state.player.stop();
    app.load_failed(load, &path, false, "old".into());
    assert!(app.state.current_image.is_some());
    assert_eq!(app.failed_load, None);

    let load = app.state.player.current_load();
    crate::utils::close_image(&mut app.state);
    let frame = Box::new(Frame::new_still(DynamicImage::new_rgba8(5, 5)));
    app.process_frame(&egui::Context::default(), Frame::Loaded { load, path, frame });
    assert!(app.state.current_image.is_none());
}

#[test]
fn floating_controls_preserve_full_canvas_fit_and_manual_zoom() {
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024., 600.));
    let mut state = OculanteState::default();
    state.persistent_settings = Default::default();
    state.current_image = Some(Arc::new(DynamicImage::new_rgba8(401, 801)));
    state.is_loaded = true;
    state.image_geometry.dimensions = (401, 801);
    for fit in [true, false] {
        let mut controls = overlay::Overlay::default();
        state.reset_image = fit;
        state.image_geometry.scale = 1.25;
        let mut before = None;
        for (time, alpha) in [(0., 1.), (2.29, 0.5), (2.38, 0.)] {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time + if fit { 0. } else { 10. }),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let _ = overlay::fixed_bar(ui, &mut state);
                controls.show(ui.ctx(), &mut state, ui.available_rect_before_wrap());
                let canvas = ui.available_rect_before_wrap();
                reset_to_canvas(ui.ctx(), &mut state, canvas);
                center_image(&mut state, canvas);
                let g = &state.image_geometry;
                assert_eq!(canvas, screen);
                assert_eq!(controls.alpha(), alpha);
                assert_eq!(g.scale, if fit { 600. / 801. } else { 1.25 });
                let current = (canvas, g.scale, g.offset);
                assert_eq!(*before.get_or_insert(current), current);
            });
            output.textures_delta.clear();
        }
    }
}

#[test]
fn wheel_and_side_buttons_do_not_pass_through_newly_visible_controls() {
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720., 480.));
    let mut state = OculanteState::default();
    state.persistent_settings = Default::default();
    state.current_image = Some(Arc::new(DynamicImage::new_rgba8(2, 2)));
    state.scrubber.entries = vec!["a.jpg".into(), "b.jpg".into()];
    let pos = egui::pos2(360., 430.);
    let input = egui::RawInput {
        screen_rect: Some(screen),
        events: vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Extra2,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let ctx = ui.ctx();
        ctx.data_mut(|d| d.insert_temp(Id::new(crate::image_editing::CANVAS_RECT), screen));
        assert!(!canvas_wheel_allowed(ctx, &state));
        assert_eq!(quick_browse(ctx, &state), 0);
    });
    output.textures_delta.clear();
}

#[cfg(test)]
mod viewer_tests {
    use super::*;
    use egui::{Context, Event, Key, Modifiers, Pos2, RawInput, Shape, pos2, vec2};

    struct Viewer {
        app: OculanteApp,
        ctx: Context,
        screen: egui::Rect,
        time: f64,
        labels: Vec<(String, Pos2)>,
    }

    impl Viewer {
        fn new(w: u32, h: u32) -> Self {
            let mut s = OculanteState::default();
            s.persistent_settings = Default::default();
            s.volatile_settings = Default::default();
            s.current_image = Some(Arc::new(DynamicImage::new_rgba8(w, h)));
            s.scrubber.entries = vec!["first.jpg".into(), "second.jpg".into()];
            s.scrubber.fixed_paths = true;
            s.current_path = Some(s.scrubber.entries[0].clone());
            s.shown_path = s.current_path.clone();
            s.is_loaded = true;
            s.reset_image = true;
            let mut app = OculanteApp::new(s);
            app.first_frame = false;
            app.fit_window = false;
            let mut v = Self {
                app, ctx: Context::default(), time: 0., labels: Vec::new(),
                screen: egui::Rect::from_min_size(Pos2::ZERO, vec2(1280., 720.)),
            };
            v.frame(vec![]);
            v.frame(vec![]);
            v
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.02;
            let input = RawInput {
                time: Some(self.time), screen_rect: Some(self.screen), events, ..Default::default()
            };
            let mut frame = eframe::Frame::_new_kittest();
            let mut output = self.ctx.run_ui(input, |ui| {
                eframe::App::ui(&mut self.app, ui, &mut frame);
            });
            output.textures_delta.clear();
            self.labels = output.shapes.iter().filter_map(|shape| {
                if let Shape::Text(t) = &shape.shape {
                    let center = t.pos + t.galley.size() * 0.5;
                    shape.clip_rect.contains(center).then(|| (t.galley.text().to_owned(), center))
                } else {
                    None
                }
            }).collect();
        }

        fn has(&self, label: &str) -> bool {
            self.labels.iter().any(|(text, _)| text == label)
        }

        fn click(&mut self, label: &str) {
            let pos = self.labels.iter().find(|(text, _)| text == label)
                .unwrap_or_else(|| panic!("找不到 {label}，畫面有 {:?}", self.labels)).1;
            self.frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton {
                    pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                }]);
            }
            self.frame(vec![]);
        }

        fn key(&mut self, key: Key) {
            self.frame(vec![Event::Key {
                key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE,
            }]);
        }

        fn canvas(&self) -> egui::Rect {
            crate::image_editing::canvas_rect(&self.ctx)
        }
    }

    #[test]
    fn floating_menu_fits_the_rotated_image_and_crop_preview() {
        for action in ["向右轉", "拉框裁切"] {
            let mut v = Viewer::new(1600, 900);
            assert_eq!(v.app.state.image_geometry.scale, 0.8);
            if action == "拉框裁切" {
                // 已調整大小的預覽，拉框期間會暫停縮圖，必須適應原始尺寸。
                let edit = &mut v.app.state.edit_state;
                simple_edit::set_resize_percent(&mut edit.image_op_stack, (1600, 900), 50);
                edit.result_pixel_op = DynamicImage::new_rgba8(800, 450);
                v.app.state.reset_image = true;
                v.frame(vec![]);
                assert_eq!(v.app.state.image_geometry.scale, 1.);
            }
            v.click("更多");
            assert!(v.labels.iter().any(|(s, p)| s.ends_with("結束程式") && v.screen.contains(*p)), "{:?}", v.labels);
            assert_eq!(v.labels.iter().filter(|(s, _)| s.contains("看整張")).count(), 1);
            v.click(action);
            v.frame(vec![]);
            let g = &v.app.state.image_geometry;
            assert!(v.app.state.persistent_settings.edit_enabled);
            assert!(v.canvas().width() < v.screen.width());
            if action == "向右轉" {
                assert_eq!(g.dimensions, (900, 1600));
                assert_eq!(g.scale, v.canvas().height() / 1600.);
            } else {
                assert!(v.app.state.edit_state.simple.cropping);
                assert_eq!(g.dimensions, (1600, 900));
                assert_eq!(g.scale, v.canvas().width() / 1600.);
            }
        }
    }

    #[test]
    fn preferences_allow_shortcuts_until_a_delete_question_opens() {
        let mut v = Viewer::new(64, 48);
        v.app.state.settings_enabled = true;
        v.key(Key::Num2);
        assert_eq!(v.app.state.image_geometry.scale, 2.);
        v.key(Key::Delete);
        assert!(dialog_open(&v.ctx));
        let original = v.app.state.current_path.clone();
        v.key(Key::ArrowRight);
        assert_eq!(v.app.state.current_path, original);
        assert_eq!(v.app.state.scrubber.index, 0);
        v.key(Key::Num3);
        assert_eq!(v.app.state.image_geometry.scale, 2.);
        // 模擬外部換圖，確認視窗必須取消，不能改問新檔。
        v.app.state.current_path = Some(v.app.state.scrubber.entries[1].clone());
        v.app.state.shown_path = v.app.state.current_path.clone();
        v.frame(vec![]);
        assert!(!dialog_open(&v.ctx));
        assert!(v.app.state.current_image.is_some());
    }

    #[test]
    fn a_broken_picture_can_still_be_deleted() {
        let mut v = Viewer::new(64, 48);
        v.app.state.player.stop();
        let broken = v.app.state.scrubber.entries[1].clone();
        v.app.state.current_path = Some(broken.clone());
        v.app.state.is_loaded = false;
        // 還沒換好圖，畫面上是上一張，不能問
        v.key(Key::Delete);
        assert!(!dialog_open(&v.ctx));
        let load = v.app.state.player.current_load();
        v.app.load_failed(load, &broken, false, "壞圖".into());
        v.frame(vec![Event::Key {
            key: Key::Delete, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE,
        }]);
        v.key(Key::Delete);
        v.frame(vec![]);
        assert!(dialog_open(&v.ctx));
        assert!(v.labels.iter().any(|(t, _)| t.contains("second.jpg")));
    }

    #[test]
    fn a_picture_from_the_network_is_not_cached_as_the_open_file() {
        let mut v = Viewer::new(64, 48);
        let path = v.app.state.current_path.clone().unwrap();
        v.app.state.send_frame(Frame::new_still(DynamicImage::new_rgba8(42, 42)));
        v.frame(vec![]);
        assert_eq!(v.app.state.current_image.as_ref().unwrap().width(), 42);
        assert!(v.app.state.player.cache.get(&path, 0).is_none());
        let load = v.app.state.player.current_load();
        v.app.state.send_frame(Frame::Loaded {
            load, path: path.clone(), frame: Box::new(Frame::new_still(DynamicImage::new_rgba8(43, 43))),
        });
        v.frame(vec![]);
        assert_eq!(v.app.state.player.cache.get(&path, 0).unwrap().width(), 43);
    }

    #[test]
    fn a_folder_named_like_a_picture_is_never_deleted() {
        let dir = std::env::temp_dir().join(format!("oculante-folder-{}.jpg", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut v = Viewer::new(64, 48);
        v.app.state.current_path = Some(dir.clone());
        v.app.state.current_image = None;
        v.key(Key::Delete);
        assert!(!dialog_open(&v.ctx));
        assert!(dir.is_dir());
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn escape_closes_more_without_deselecting_the_annotation() {
        use crate::annotate::tests::{arrow_at, item};
        use crate::image_editing::ImageOperation;
        let mut v = Viewer::new(100, 100);
        v.app.state.persistent_settings.edit_enabled = true;
        v.app.state.edit_state.image_op_stack.push(item(ImageOperation::Annotate(vec![
            arrow_at([10, 10], [60, 60]),
        ])));
        v.ctx.data_mut(|d| d.insert_temp(Id::new("simple_edit_tab"), simple_edit::Tab::Draw));
        v.frame(vec![]);
        v.click("選取");
        v.app.state.edit_state.annotate.selected = vec![0];
        v.click("更多");
        assert!(egui::Popup::is_any_open(&v.ctx));
        v.key(Key::Escape);
        assert!(!egui::Popup::is_any_open(&v.ctx));
        assert_eq!(v.app.state.edit_state.annotate.selected, [0]);
        assert!(v.app.state.edit_state.annotate.tool.is_some());
        v.frame(vec![Event::Key {
            key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE,
        }]);
        v.key(Key::Escape);
        assert!(v.app.state.edit_state.annotate.selected.is_empty());
    }

    #[test]
    fn cached_key_navigation_paints_the_accepted_image_caption_immediately() {
        let mut v = Viewer::new(100, 100);
        v.app.state.persistent_settings.pin_controls = true;
        let path = v.app.state.scrubber.entries[1].clone();
        let next = Arc::new(DynamicImage::new_rgba8(90, 1440));
        v.app.state.player.cache.insert(&path, 0, next.clone());
        assert!(v.has("first.jpg"));
        v.key(Key::ArrowRight);
        assert!(v.app.state.player.ready_load);
        assert!(Arc::ptr_eq(v.app.state.current_image.as_ref().unwrap(), &next));
        assert!(v.has("second.jpg") && v.has("2 / 2") && v.has("50%"));
        assert!(!v.has("first.jpg") && !v.has("1 / 2") && !v.has("100%"));
        assert!(!v.labels.iter().any(|(t, _)| t.contains("載入中")));
    }

    #[test]
    fn wheel_zooms_only_on_canvas_and_does_not_reveal_controls() {
        let mut v = Viewer::new(100, 100);
        let wheel = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line, delta: vec2(0., 1.),
            phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE,
        };
        v.frame(vec![Event::PointerMoved(pos2(640., 660.)), wheel.clone()]);
        assert_eq!(v.app.state.image_geometry.scale, 1.);
        v.frame(vec![Event::PointerMoved(v.screen.center())]);
        v.time += 4.;
        v.frame(vec![]);
        let before = v.app.state.image_geometry.scale;
        v.frame(vec![wheel]);
        assert!(v.app.state.image_geometry.scale > before);
        assert_eq!(v.app.overlay.alpha(), 0.);
        assert!(v.labels.iter().any(|(t, _)| t.starts_with("縮放 ")));
    }

    #[test]
    fn narrow_panels_leave_room_and_invalid_fit_waits_for_recovery() {
        let mut v = Viewer::new(800, 600);
        v.app.state.persistent_settings.edit_enabled = true;
        v.app.state.persistent_settings.info_enabled = true;
        v.frame(vec![]);
        assert!(v.canvas().left() > 0. && v.canvas().right() < v.screen.right());
        v.screen.max.x = 320.;
        v.frame(vec![]);
        assert!(v.canvas().width() >= 79. && v.canvas().right() < 320.);
        assert!(v.canvas().is_positive());
        let s = &mut v.app.state;
        let before = (s.image_geometry.scale, s.image_geometry.offset);
        s.reset_image = true;
        reset_to_canvas(&v.ctx, s, egui::Rect::ZERO);
        assert_eq!((s.image_geometry.scale, s.image_geometry.offset), before);
        assert!(s.reset_image);
        v.screen.max.x = 1280.;
        v.frame(vec![]);
        let g = &v.app.state.image_geometry;
        assert!(was_fitted(v.canvas(), g.dimensions, g.scale, false));
        assert!(!v.app.state.reset_image);
    }

    #[test]
    fn scrub_bar_refits_a_fitted_image_but_keeps_manual_zoom() {
        for manual in [false, true] {
            let mut v = Viewer::new(90, 1440);
            if manual {
                v.key(Key::Num2);
            }
            v.key(Key::S);
            v.frame(vec![]);
            assert!(v.canvas().bottom() < v.screen.bottom());
            let expected = if manual { 2. } else { v.canvas().height() / 1440. };
            assert_eq!(v.app.state.image_geometry.scale, expected);
        }
    }

    #[test]
    fn loading_hint_waits_for_the_deadline_and_clears_on_delivery() {
        let mut v = Viewer::new(40, 40);
        v.time += 4.;
        let s = &mut v.app.state;
        let path = s.scrubber.entries[1].clone();
        s.player.stop();
        s.current_path = Some(path.clone());
        s.is_loaded = false;
        s.send_frame(Frame::UpdateTexture);
        v.frame(vec![]);
        assert!(!v.has("載入中　second.jpg"));
        v.time += 0.16;
        v.frame(vec![]);
        assert!(!v.has("載入中　second.jpg"));
        v.frame(vec![]);
        assert!(v.has("載入中　second.jpg"));
        v.app.state.send_frame(Frame::Loaded {
            load: v.app.state.player.current_load(), path,
            frame: Box::new(Frame::new_still(DynamicImage::new_rgba8(42, 42))),
        });
        v.frame(vec![]);
        assert!(!v.has("載入中　second.jpg"));
    }

    #[test]
    fn page_and_paste_hints_never_reuse_the_folder_counter() {
        let mut v = Viewer::new(40, 40);
        v.time += 4.;
        let path = v.app.state.current_path.clone().unwrap();
        let s = &mut v.app.state;
        s.player.stop();
        s.send_frame(Frame::Item { path: path.clone(), item: 1, count: 5 });
        s.send_frame(Frame::Loaded {
            load: s.player.current_load(), path,
            frame: Box::new(Frame::new_still(DynamicImage::new_rgba8(41, 41))),
        });
        v.frame(vec![]);
        assert!(v.has("第 2 / 5 頁"));
        let s = &mut v.app.state;
        s.current_path = None;
        s.player.stop();
        s.send_frame(Frame::new_still(DynamicImage::new_rgba8(42, 42)));
        v.frame(vec![]);
        assert_eq!(v.app.state.current_image.as_ref().unwrap().width(), 42);
        assert!(!v.labels.iter().any(|(t, _)| t.contains(" / ")));
        v.app.state.persistent_settings.pin_controls = true;
        v.frame(vec![]);
        assert!(v.has("剪貼簿圖片") && !v.has("1 / 2"));
    }
}
