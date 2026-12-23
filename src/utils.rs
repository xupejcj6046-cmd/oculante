use arboard::Clipboard;

use img_parts::{Bytes, DynImage, ImageEXIF};
use log::{debug, error, info};
use nalgebra::{Vector2, clamp};
use rayon::prelude::ParallelIterator;
use rayon::slice::ParallelSliceMut;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsStr;

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::SystemTime;

use anyhow::{Context, Result};
use image::{self, DynamicImage, GenericImageView};
use image::{EncodableLayout, Rgba, RgbaImage};
use std::sync::mpsc::{self};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, OnceLock};
use strum::Display;
use strum::EnumIter;

use crate::appstate::{FullscreenAnchor, ImageGeometry, Message, OculanteState};
use crate::cache::Cache;
use crate::image_loader::{open_image_item, rotate_dynimage};
use crate::scrubber::find_first_image_in_directory;
use crate::settings::DecoderSettings;
use crate::shortcuts::{InputEvent, Shortcuts, lookup};

pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "bmp",
    "dds",
    "exr",
    "ff",
    "gif",
    "hdr",
    "ico",
    "jpeg",
    "jpg",
    "jfif",
    "png",
    "pnm",
    "psd",
    "svg",
    "tga",
    "tif",
    "tiff",
    "webp",
    "nef",
    "cr2",
    "dng",
    "mos",
    "erf",
    "raf",
    "arw",
    "3fr",
    "ari",
    "srf",
    "sr2",
    "braw",
    "r3d",
    "icns",
    "nrw",
    "raw",
    "cr3",
    "crw",
    "rw2",
    "rwl",
    "orf",
    "ori",
    "pef",
    "srw",
    "mrw",
    "iiq",
    "fff",
    "kdc",
    "mef",
    "x3f",
    "arq",
    "avif",
    "jxl",
    "ppm",
    "dcm",
    "ima",
    "qoi",
    "ktx2",
    "kra",
    "ora",
    "otb",
    "pcx",
    "sgi",
    "wbmp",
    "xbm",
    "xpm",
    #[cfg(feature = "j2k")]
    "jp2",
    #[cfg(feature = "heif_native")]
    "heif",
    #[cfg(feature = "heif_native")]
    "heic",
    #[cfg(feature = "heif_native")]
    "hif",
];

#[derive(Debug, Clone, Default)]
pub struct DicomData {
    pub dicom_data: HashMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct ExtendedImageInfo {
    pub num_pixels: usize,
    pub num_transparent_pixels: usize,
    pub num_colors: usize,
    pub red_histogram: Vec<(i32, u64)>,
    pub green_histogram: Vec<(i32, u64)>,
    pub blue_histogram: Vec<(i32, u64)>,
    pub exif: HashMap<String, String>,
    pub dicom: Option<DicomData>,
    /// The name of the color profile of the file
    pub color_profile: Option<String>,
}

impl ExtendedImageInfo {
    pub fn with_exif(&mut self, image_path: &Path) -> Result<()> {
        if image_path.extension() == Some(OsStr::new("gif")) {
            return Ok(());
        }

        // User-friendly Exif in key/value form. The reader only reads as much of
        // the file as it needs, and gives up early on formats without EXIF.
        let mut reader = std::io::BufReader::new(std::fs::File::open(image_path)?);
        let exif = exif::Reader::new().read_from_container(&mut reader)?;
        for f in exif.fields() {
            self.exif.insert(
                f.tag.to_string(),
                f.display_value().with_unit(&exif).to_string(),
            );
        }
        Ok(())
    }

    pub fn with_dicom(&mut self, image_path: &Path) -> Result<()> {
        if is_dicom(image_path) {
            let obj = dicom_object::open_file(image_path)?;
            let mut dicom_data = HashMap::new();

            // WIP: Find out interesting items to display
            for name in &[
                "StudyDate",
                "ModalitiesInStudy",
                "Modality",
                "SourceType",
                "ImageType",
                "Manufacturer",
                "InstitutionName",
                "PrivateDataElement",
                "PrivateDataElementName",
                "OperatorsName",
                "ManufacturerModelName",
                "PatientName",
                "PatientBirthDate",
                "PatientAge",
                "PixelSpacing",
            ] {
                if let Ok(e) = obj.element_by_name(name)
                    && let Ok(s) = e.to_str()
                {
                    info!("{name}: {s}");
                    dicom_data.insert(name.to_string(), s.to_string());
                }
            }
            self.dicom = Some(DicomData { dicom_data })
        }

        Ok(())
    }

    /// Reads 8 bit images in the layout they have, and converts others band by
    /// band, instead of converting the whole image to RGBA first.
    pub fn from_dynamic_image(img: &DynamicImage) -> Self {
        let width = img.width() as usize;
        // the samples of the rows from y on
        let band = |channels: usize, y: u32, rows: u32| {
            y as usize * width * channels..(y + rows) as usize * width * channels
        };
        Self::from_bands(img.height(), |y, rows, counts| match img {
            DynamicImage::ImageRgba8(i) => counts.add(
                i.as_raw()[band(4, y, rows)]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| [p[0], p[1], p[2], p[3]]),
            ),
            DynamicImage::ImageRgb8(i) => counts.add(
                i.as_raw()[band(3, y, rows)]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|p| [p[0], p[1], p[2], u8::MAX]),
            ),
            DynamicImage::ImageLuma8(i) => counts.add(
                i.as_raw()[band(1, y, rows)]
                    .iter()
                    .map(|l| [*l, *l, *l, u8::MAX]),
            ),
            DynamicImage::ImageLumaA8(i) => counts.add(
                i.as_raw()[band(2, y, rows)]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| [p[0], p[0], p[0], p[1]]),
            ),
            // the conversion of the image crate, on one band at a time
            _ => {
                let rgba = img.crop_imm(0, y, img.width(), rows).to_rgba8();
                counts.add(
                    rgba.as_raw()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| [p[0], p[1], p[2], p[3]]),
                );
            }
        })
    }

    /// Counts the image in bands of rows, in parallel. `band` adds the pixels of
    /// the rows from y on to the counts.
    fn from_bands(height: u32, band: impl Fn(u32, u32, &mut PixelCounts) + Sync) -> Self {
        use rayon::prelude::*;
        const BAND_ROWS: u32 = 64;
        // Every color that occurs sets a bit, shared by all bands
        let color_map: Vec<std::sync::atomic::AtomicU32> = (0..PixelCounts::COLOR_WORDS)
            .map(|_| std::sync::atomic::AtomicU32::new(0))
            .collect();
        let counts = (0..height.div_ceil(BAND_ROWS))
            .into_par_iter()
            .map(|index| {
                let y = index * BAND_ROWS;
                let mut counts = PixelCounts::new(&color_map);
                band(y, BAND_ROWS.min(height - y), &mut counts);
                counts
            })
            .reduce(
                || PixelCounts::new(&color_map),
                |mut a, b| {
                    a.merge(&b);
                    a
                },
            );

        let num_colors = color_map
            .iter()
            .map(|word| word.load(std::sync::atomic::Ordering::Relaxed).count_ones() as usize)
            .sum();
        let histogram = |channel: &[u64; 256]| -> Vec<(i32, u64)> {
            channel
                .iter()
                .enumerate()
                .map(|(k, v)| (k as i32, *v))
                .collect()
        };

        Self {
            num_pixels: counts.pixels,
            num_transparent_pixels: counts.transparent,
            num_colors,
            blue_histogram: histogram(&counts.histograms[2]),
            green_histogram: histogram(&counts.histograms[1]),
            red_histogram: histogram(&counts.histograms[0]),
            exif: Default::default(),
            dicom: Default::default(),
            color_profile: None,
        }
    }
}

/// Histograms and pixel counts of a part of an image
struct PixelCounts<'a> {
    histograms: [[u64; 256]; 3],
    pixels: usize,
    transparent: usize,
    color_map: &'a [std::sync::atomic::AtomicU32],
}

impl<'a> PixelCounts<'a> {
    /// One bit for every 24 bit color
    const COLOR_WORDS: usize = 1 << (24 - 5);

    fn new(color_map: &'a [std::sync::atomic::AtomicU32]) -> Self {
        Self {
            histograms: [[0; 256]; 3],
            pixels: 0,
            transparent: 0,
            color_map,
        }
    }

    fn add(&mut self, pixels: impl Iterator<Item = [u8; 4]>) {
        use std::sync::atomic::Ordering::Relaxed;
        for p in pixels {
            self.pixels += 1;
            if p == [0, 0, 0, 0] {
                self.transparent += 1;
            }
            self.histograms[0][p[0] as usize] += 1;
            self.histograms[1][p[1] as usize] += 1;
            self.histograms[2][p[2] as usize] += 1;
            let color = u32::from_le_bytes([p[0], p[1], p[2], 0]);
            let (word, bit) = ((color >> 5) as usize, 1 << (color & 31));
            // most colors are seen again and again, reading first saves writes
            if self.color_map[word].load(Relaxed) & bit == 0 {
                self.color_map[word].fetch_or(bit, Relaxed);
            }
        }
    }

    fn merge(&mut self, other: &Self) {
        for (mine, theirs) in self.histograms.iter_mut().zip(&other.histograms) {
            for (a, b) in mine.iter_mut().zip(theirs) {
                *a += b;
            }
        }
        self.pixels += other.pixels;
        self.transparent += other.transparent;
    }
}

#[derive(Debug)]
pub struct Player {
    pub image_sender: Sender<Frame>,
    pub stop_sender: Sender<()>,
    pub message_sender: Sender<Message>,
    pub cache: Cache,
    pub(crate) ready_load: bool,
    watcher: HashMap<PathBuf, SystemTime>,
    /// 讀檔當時檔案系統記的變更時間，切回看過的圖時用來確認檔案沒被換掉
    versions: HashMap<PathBuf, i64>,
    decoder_opts: DecoderSettings,
    /// Counts the loads, so a thread can tell that a newer load overtook it
    loads: Arc<std::sync::atomic::AtomicUsize>,
}

impl Player {
    /// Create a new Player
    pub fn new(
        image_sender: Sender<Frame>,
        cache_size: usize,
        message_sender: Sender<Message>,
        decoder_opts: DecoderSettings,
    ) -> Player {
        let (stop_sender, _): (Sender<()>, Receiver<()>) = mpsc::channel();
        Player {
            image_sender,
            stop_sender,
            message_sender,
            cache: Cache::new(cache_size),
            ready_load: false,
            watcher: Default::default(),
            versions: Default::default(),
            decoder_opts,
            loads: Default::default(),
        }
    }

    // Updates decoder settings for subsequently loaded images. To apply to images that are already loaded, clear cache and reload.
    pub fn set_decoder_opts(&mut self, decoder_opts: DecoderSettings) {
        self.cache.ahead.cancel();
        self.decoder_opts = decoder_opts;
    }

    pub fn check_modified(&mut self, path: &Path) {
        if let Some(watched_mod) = self.watcher.get(path)
            && let Ok(meta) = std::fs::metadata(path)
            && let Ok(modified) = meta.modified()
            && watched_mod != &modified
        {
            debug!(
                "Modified! read from meta {:?} stored: {:?}",
                modified, watched_mod
            );

            self.cache.remove(path);
            self.load(path);
        }
    }

    /// The main loading function of the player. `item` is one of the images of
    /// a file that holds several, see `image_count`.
    pub fn load_advanced(
        &mut self,
        img_location: &Path,
        item: usize,
        forced_frame_source: Option<Frame>,
    ) {
        debug!("Stopping player on load");
        self.ready_load = false;
        use crate::look_ahead::Claim;
        // Asked before the file is read: if it changes meanwhile, it is read again next time
        if let Some(version) = crate::look_ahead::content_version(img_location)
            && self.versions.insert(img_location.to_owned(), version)
                .is_some_and(|known| known != version)
        {
            debug!("{} was replaced, not using the cache", img_location.display());
            self.cache.data.retain(|(p, _), _| p != img_location);
        }
        let cached = self.cache.get(img_location, item);
        let ahead = if cached.is_none() && item == 0 && forced_frame_source.is_none() {
            self.cache.ahead.claim(img_location, self.decoder_opts, self.cache.spare_bytes())
        } else {
            None
        };
        self.halt();
        let (stop_sender, stop_receiver): (Sender<()>, Receiver<()>) = mpsc::channel();
        self.stop_sender = stop_sender;
        self.send_image_count(img_location, item);
        let load = self.current_load();
        let tag = |frame: Frame| Frame::Loaded {
            load,
            path: img_location.to_owned(),
            frame: Box::new(frame),
        };

        let (hit, pending) = match ahead {
            Some(Claim::Ready(img, modified)) => {
                self.watcher.insert(img_location.to_owned(), modified);
                (Some(img), None)
            }
            Some(Claim::Loading(pending)) => (None, Some(pending)),
            None => (cached, None),
        };
        if let Some(cached_image) = hit {
            self.ready_load = item == 0 && forced_frame_source.is_none();
            debug!("Cache hit for {} ({item})", img_location.display());

            let frame = Frame::new_still(cached_image);
            if let Some(fs) = forced_frame_source {
                debug!("Frame source set to {fs}");
                _ = self.image_sender.send(tag(frame.transmute(fs)));
            } else {
                _ = self.image_sender.send(tag(frame));
            }
            return;
        }

        debug!("Image not in cache.");

        send_with_prediction(
            pending,
            img_location,
            item,
            load,
            self.image_sender.clone(),
            self.message_sender.clone(),
            stop_receiver,
            forced_frame_source,
            self.decoder_opts,
        );

        if let Ok(meta) = std::fs::metadata(img_location)
            && let Ok(modified) = meta.modified()
        {
            self.watcher.insert(img_location.into(), modified);
        }
    }

    pub fn load(&mut self, img_location: &Path) {
        self.load_advanced(img_location, 0, None);
    }

    /// One of the images of a file that holds several
    pub fn load_item(&mut self, img_location: &Path, item: usize) {
        self.load_advanced(img_location, item, None);
    }

    /// Tell the app how many images the file holds, unless a newer load came first
    fn send_image_count(&self, path: &Path, item: usize) {
        use std::sync::atomic::Ordering;
        let load = self.loads.fetch_add(1, Ordering::Relaxed) + 1;
        let (loads, sender, path) = (
            self.loads.clone(),
            self.image_sender.clone(),
            path.to_owned(),
        );
        // No I/O is needed for formats that the loader always counts as one item.
        // The load sequence was advanced above, even on cache hits.
        if single_item(&path) {
            _ = sender.send(Frame::Item { path, item, count: 1 });
            request_repaint();
            return;
        }
        thread::spawn(move || {
            let count = crate::image_loader::image_count(&path);
            if loads.load(Ordering::Relaxed) == load {
                _ = sender.send(Frame::Item { path, item, count });
                request_repaint();
            }
        });
    }

    pub(crate) fn plan_neighbour(&self, path: &Path) {
        if self.cache.get(path, 0).is_none() {
            self.cache.ahead.plan(path, self.decoder_opts, self.cache.spare_bytes());
        }
    }

    /// 停止目前的載入，已經送出或晚到的結果也作廢（見 `current_frame`）
    pub fn stop(&self) {
        self.halt();
        // the thread may be past its last look at the stop signal
        self.loads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// 只叫執行緒停下。接著就要載入別張時用：編號由新的載入加一，多加一次
    /// 會讓先上傳好的下一張貼圖對不上（見 `staged_image`）
    fn halt(&self) {
        self.cache.ahead.cancel();
        _ = self.stop_sender.send(());
    }

    /// 第幾次載入，送出的格子帶著它
    pub fn current_load(&self) -> usize {
        self.loads.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The egui context, for threads that have something new to show.
static REPAINT_CONTEXT: OnceLock<egui::Context> = OnceLock::new();

/// Remember the context, so background threads can ask for a repaint.
pub fn set_repaint_context(ctx: &egui::Context) {
    _ = REPAINT_CONTEXT.set(ctx.clone());
}

/// Ask the UI to draw a frame. The UI only draws on input, so without this the
/// result of background work would not show up before the next input event.
pub fn request_repaint() {
    if let Some(ctx) = REPAINT_CONTEXT.get() {
        ctx.request_repaint();
    }
}

pub fn send_image_threaded(
    img_location: &Path,
    item: usize,
    load: usize,
    image_sender: Sender<Frame>,
    message_sender: Sender<Message>,
    stop_receiver: Receiver<()>,
    forced_frame_source: Option<Frame>,
    decoder_opts: DecoderSettings,
) {
    send_with_prediction(None, img_location, item, load, image_sender, message_sender,
        stop_receiver, forced_frame_source, decoder_opts);
}

fn send_with_prediction(
    pending: Option<crate::look_ahead::Pending>,
    img_location: &Path,
    item: usize,
    load: usize,
    image_sender: Sender<Frame>,
    message_sender: Sender<Message>,
    stop_receiver: Receiver<()>,
    forced_frame_source: Option<Frame>,
    decoder_opts: DecoderSettings,
) {
    let loc = img_location.to_owned();

    let path = img_location.to_path_buf();
    thread::spawn(move || {
        let timer = std::time::Instant::now();
        // 每一格都帶著檔案和載入次數
        let texture_sender = TaggedSender {
            sender: image_sender,
            load,
            path: path.clone(),
        };

        if let Some(task) = pending {
            let image = task.receive(&path, decoder_opts);
            if stop_receiver.try_recv().is_ok() {
                return;
            }
            if let Some(image) = image {
                // Already oriented and color managed by the original worker.
                let _ = texture_sender.send(Frame::new_still(image));
                request_repaint();
                return;
            }
        }
        match open_image_item(&loc, item, Some(message_sender.clone()), Some(decoder_opts)) {
            Ok(frame_receiver) => {
                debug!("Got a frame receiver from opening image");

                // The frames of an animation are handed over as they are decoded.
                // The app keeps them and keeps the time, so this thread never
                // waits and ends with the decoding.
                let mut animation_frames = 0;
                let mut end_sent = false;
                for mut f in frame_receiver.iter() {
                    if stop_receiver.try_recv().is_ok() {
                        debug!("Stopped from receiver.");
                        return;
                    }

                    match f {
                        Frame::Animation(ref buffer, _) => {
                            if animation_frames == 0 {
                                _ = texture_sender.send(Frame::new_reset(buffer.clone()));
                            }
                            animation_frames += 1;
                            _ = texture_sender.send(f);
                            request_repaint();
                        }
                        Frame::Still(ref mut buffer) => {
                            debug!("Received image in {:?}", timer.elapsed());
                            // nobody else holds the image yet, so this does not copy it
                            _ = rotate_dynimage(Arc::make_mut(buffer), &path);

                            // TODO force frame sournce
                            if let Some(new_frame) = forced_frame_source {
                                debug!("Converting from {f} to {new_frame}");
                                let _ = texture_sender.send(f.transmute(new_frame));
                            } else {
                                let _ = texture_sender.send(f);
                            }
                            request_repaint();
                            return;
                        }
                        Frame::AnimationEnd(plays) => {
                            debug!("Animation decoded, {animation_frames} frames, plays {plays:?}");
                            _ = texture_sender.send(f);
                            request_repaint();
                            end_sent = true;
                        }
                        _ => (),
                    }
                }

                // a loader that does not know the play count, the animation loops
                // 有些格式在別的執行緒解碼，或只丟掉壞的格子，失敗時一格都沒有。
                // 不說出來的話會一直停在載入中，也不能刪。
                if animation_frames == 0 {
                    _ = message_sender.send(Message::LoadError {
                        load,
                        missing: false,
                        text: format!("無法開啟 {}\n沒有解出任何圖片", path.display()),
                        path,
                    });
                    request_repaint();
                } else if !end_sent {
                    debug!("Animation decoded, {animation_frames} frames");
                    _ = texture_sender.send(Frame::AnimationEnd(None));
                    request_repaint();
                }
            }
            Err(e) => {
                error!("{e}");
                // 在這條執行緒查，離線的網路磁碟才不會卡住介面
                let missing = matches!(path.try_exists(), Ok(false))
                    && path.parent().is_some_and(Path::is_dir);
                _ = message_sender.send(Message::LoadError {
                    load,
                    missing,
                    text: format!("無法開啟 {}\n{e}", path.display()),
                    path,
                });
                request_repaint();
            }
        }
    });
}

/// 送出的格子包成 `Frame::Loaded`
struct TaggedSender {
    sender: Sender<Frame>,
    load: usize,
    path: PathBuf,
}

impl TaggedSender {
    fn send(&self, frame: Frame) -> Result<(), mpsc::SendError<Frame>> {
        self.sender.send(Frame::Loaded {
            load: self.load,
            path: self.path.clone(),
            frame: Box::new(frame),
        })
    }
}

/// A single frame
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Display)]
pub enum Frame {
    /// A regular still frame (most common)
    Still(Arc<DynamicImage>),
    /// Part of an animation. Delay in ms
    Animation(Arc<DynamicImage>, u32),
    /// First frame of animation. This is necessary to reset the image and stop the player.
    AnimationStart(Arc<DynamicImage>),
    /// Result of an edit operation with image
    EditResult(Arc<DynamicImage>),
    /// Only update the current texture.
    UpdateTexture,
    /// Only this part of the current texture changed
    UpdateTextureArea(image::math::Rect),
    /// All frames of the animation were sent. Holds how often the file asks to
    /// play it, `None` for forever.
    AnimationEnd(Option<u32>),
    /// TODO: Replace with edit result. A result of a compare operation. Image keeps transform.
    CompareResult(Arc<DynamicImage>, ImageGeometry),
    /// The file holds `count` images, `item` of them is loaded
    Item {
        path: PathBuf,
        item: usize,
        count: usize,
    },
    /// 播放器讀檔送來的格子，帶著是哪個檔案、第幾次載入。換圖後還排在後面的
    /// 舊格子靠這個認出來丟掉，不會被當成新檔的圖
    Loaded {
        load: usize,
        path: PathBuf,
        frame: Box<Frame>,
    },
}

/// 播放器送來的格子拆開：是舊的載入送來的就丟掉（`None`），否則回傳格子和它的檔案。
/// 不是播放器送的（編輯結果、剪貼簿、網路）沒有檔案。
pub fn current_frame(frame: Frame, current_load: usize) -> Option<(Frame, Option<PathBuf>)> {
    match frame {
        Frame::Loaded { load, path, frame } => {
            if load == current_load {
                Some((*frame, Some(path)))
            } else {
                debug!("Dropped a frame of an older load of {}", path.display());
                None
            }
        }
        other => Some((other, None)),
    }
}

/// The smallest rectangle around both
pub fn rect_union(a: image::math::Rect, b: image::math::Rect) -> image::math::Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    image::math::Rect {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
    }
}

impl Frame {
    pub fn new_reset(buffer: impl Into<Arc<DynamicImage>>) -> Frame {
        Frame::AnimationStart(buffer.into())
    }

    pub fn new_animation(buffer: impl Into<Arc<DynamicImage>>, delay_ms: u32) -> Frame {
        Frame::Animation(buffer.into(), delay_ms)
    }

    pub fn new_still(buffer: impl Into<Arc<DynamicImage>>) -> Frame {
        Frame::Still(buffer.into())
    }

    // Convert one `Frame` variant to something else, replacing its buffer.
    // This is useful to force a certain frame type.
    pub fn transmute(self, forced_variant: Self) -> Frame {
        let mut forced_variant = forced_variant;
        match &self {
            Frame::Still(img)
            | Frame::Animation(img, _)
            | Frame::AnimationStart(img)
            | Frame::EditResult(img)
            | Frame::CompareResult(img, _) => match forced_variant {
                Frame::Still(ref mut image_buffer)
                | Frame::Animation(ref mut image_buffer, _)
                | Frame::AnimationStart(ref mut image_buffer)
                | Frame::EditResult(ref mut image_buffer)
                | Frame::CompareResult(ref mut image_buffer, _) => *image_buffer = img.clone(),
                Frame::UpdateTexture
                | Frame::UpdateTextureArea(_)
                | Frame::AnimationEnd(_)
                | Frame::Item { .. }
                | Frame::Loaded { .. } => (),
            },
            Frame::UpdateTexture
            | Frame::UpdateTextureArea(_)
            | Frame::AnimationEnd(_)
            | Frame::Item { .. }
            | Frame::Loaded { .. } => (),
        }
        forced_variant
    }

    /// Return the image buffor of a `Frame`.
    pub fn get_image(&self) -> Option<DynamicImage> {
        match self {
            Frame::AnimationStart(img)
            | Frame::Still(img)
            | Frame::EditResult(img)
            | Frame::CompareResult(img, _)
            | Frame::Animation(img, _) => Some(DynamicImage::clone(img)),
            // 讀檔送來的格子包在裡面
            Frame::Loaded { frame, .. } => frame.get_image(),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, EnumIter, Display, Clone, Copy)]
pub enum ColorChannel {
    Red,
    Green,
    Blue,
    Alpha,
    Rgb,
    Rgba,
}

impl ColorChannel {
    pub fn hotkey(&self, shortcuts: &Shortcuts) -> String {
        match self {
            Self::Red => lookup(shortcuts, &InputEvent::RedChannel),
            Self::Green => lookup(shortcuts, &InputEvent::GreenChannel),
            Self::Blue => lookup(shortcuts, &InputEvent::BlueChannel),
            Self::Alpha => lookup(shortcuts, &InputEvent::AlphaChannel),
            Self::Rgb => lookup(shortcuts, &InputEvent::RGBChannel),
            Self::Rgba => lookup(shortcuts, &InputEvent::RGBAChannel),
        }
    }
}

pub fn zoomratio(i: f32, s: f32) -> f32 {
    i * s * 0.1
}

/// How much scrolling in this frame changes the scale. A notch of a mouse wheel is
/// 40 points in egui and zooms by about half, on every platform as in 0.9.6. A
/// trackpad on macOS scrolls in fewer points and zooms more for each. In the rc a
/// wheel zoomed there by the trackpad's measure, several times too fast (#813).
pub fn scroll_zoom(scroll: f32, trackpad_on_macos: bool, multiplier: f32, scale: f32) -> f32 {
    let divisor = if trackpad_on_macos { 1.5 } else { 10. };
    zoomratio(((scroll / divisor) * multiplier).clamp(-5.0, 5.0), scale)
}

/// The notches of a mouse wheel in this frame, in points, each at most one notch.
/// macOS speeds up a wheel that is spun fast, a notch then comes as several lines,
/// and egui's smoothed scroll zoomed by all of them, far too fast (#813). 0.9.6
/// zoomed at most a notch for each of the wheel's events. `line` is egui's points
/// per line.
pub fn wheel_notches(events: &[egui::Event], line: f32) -> Vec<f32> {
    events
        .iter()
        .filter_map(|event| match event {
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta,
                modifiers,
                ..
            } if !(modifiers.ctrl || modifiers.command) && delta.y != 0. => {
                Some(delta.y.clamp(-1., 1.) * line)
            }
            _ => None,
        })
        .collect()
}

/// Windows gives a pinch on a touchpad to the app as Ctrl and the wheel, in parts
/// of a notch. Those zoom, and whole notches too while a pinch goes on: one of
/// exactly a notch would go to another image in the middle of it.
#[derive(Default)]
pub struct WheelPinch {
    /// when the last part of a notch came, on egui's clock
    last: Option<f64>,
}

impl WheelPinch {
    /// How long after a part of a notch whole ones still zoom, in seconds
    const AFTER: f64 = 0.5;

    fn is_pinch(&mut self, delta: f32, now: f64) -> bool {
        if delta.fract() != 0. {
            self.last = Some(now);
        }
        self.last.is_some_and(|last| now - last < Self::AFTER)
    }
}

/// What the wheel and the trackpad ask for in one frame, besides scrolling: the
/// direction to go through the images (Ctrl or Cmd and the wheel, 1 is the next
/// one, -1 the one before) and the factor a pinch on a trackpad zooms by.
/// egui turns Ctrl and the wheel into zooming and leaves its scroll delta at
/// zero then, so both are read from the events. `wheel_pinch` is there on Windows.
pub fn browse_and_pinch(
    events: &[egui::Event],
    now: f64,
    mut wheel_pinch: Option<&mut WheelPinch>,
) -> (i32, f32) {
    let mut browse = 0.;
    let mut pinch = 1.;
    for event in events {
        match event {
            egui::Event::MouseWheel {
                delta, modifiers, ..
            } if modifiers.ctrl || modifiers.command => {
                if let Some(wheel_pinch) = wheel_pinch.as_deref_mut()
                    && wheel_pinch.is_pinch(delta.y, now)
                {
                    // as fast as egui zooms with Ctrl and the wheel, about 22 % a notch
                    pinch *= (delta.y * 0.2).exp();
                } else {
                    browse -= delta.y;
                }
            }
            egui::Event::Zoom(factor) => pinch *= factor,
            _ => {}
        }
    }
    // a notch of the wheel can come in two events, it goes one image further
    let direction = if browse > 0. {
        1
    } else if browse < 0. {
        -1
    } else {
        0
    };
    (direction, pinch)
}

/// How far two fingers on a trackpad move the image in this frame. Trackpads scroll
/// in points and mouse wheels in lines, `trackpad` keeps which one scrolled last: egui
/// smooths the scrolling of a wheel over the next frames, a trackpad's must not zoom
/// there. With Ctrl or Cmd held the scrolling goes through the images instead.
pub fn trackpad_pan(events: &[egui::Event], trackpad: &mut bool) -> egui::Vec2 {
    let mut pan = egui::Vec2::ZERO;
    for event in events {
        if let egui::Event::MouseWheel {
            unit,
            delta,
            modifiers,
            ..
        } = event
            && !(modifiers.ctrl || modifiers.command)
        {
            *trackpad = *unit == egui::MouseWheelUnit::Point;
            if *trackpad {
                pan += *delta;
            }
        }
    }
    pan
}

/// The factor two fingers on a touchscreen zoom by in this frame, 1 without them.
/// The first finger moves the pointer as the mouse does, so the image follows it
/// and the zoom keeps the pixel under it where it is.
pub fn touch_zoom(input: &egui::InputState) -> f32 {
    input.multi_touch().map_or(1., |touch| touch.zoom_delta)
}

/// Changes the scale by `delta`, the pixel under the cursor stays where it is
pub fn zoom_at_cursor(state: &mut OculanteState, delta: f32) {
    let new_scale = state.image_geometry.scale + delta;
    if new_scale > 0.01 && new_scale < 40. {
        state.image_geometry.offset -= scale_pt(
            state.image_geometry.offset,
            state.cursor,
            state.image_geometry.scale,
            delta,
        );
        state.image_geometry.scale += delta;
    }
}

/// Whether a deleted file goes to the trash. On NetBSD and FreeBSD it is removed for good.
pub const DELETE_TO_TRASH: bool = cfg!(not(any(target_os = "netbsd", target_os = "freebsd")));

/// What the app asks before it deletes the file `name`
pub fn delete_question(name: &str, to_trash: bool) -> String {
    if to_trash {
        format!("要把「{name}」移到資源回收筒嗎？
之後可以從資源回收筒還原。")
    } else {
        format!("要刪除「{name}」嗎？刪了就救不回來。")
    }
}

/// What the app asks before it saves over the file shown. Only the frame shown is
/// written, an animation loses the others (#821, also in 0.9.6). Files of several
/// images are of formats Oculante can't write, it doesn't offer to save over them.
pub fn overwrite_question(animated: bool) -> &'static str {
    if animated {
        "要覆蓋原檔嗎？只會存目前這一格，動畫的其他格會不見。"
    } else {
        "要覆蓋原檔嗎？"
    }
}

pub fn delete_file(state: &mut OculanteState) {
    if let Some(p) = state.current_path.clone() {
        let name = p
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        #[cfg(not(any(target_os = "netbsd", target_os = "freebsd")))]
        let deleted = trash::delete(&p).map_err(|e| e.to_string());
        #[cfg(any(target_os = "netbsd", target_os = "freebsd"))]
        let deleted = std::fs::remove_file(&p).map_err(|e| e.to_string());

        // The image stays when the file is still there
        if let Err(e) = deleted {
            state.send_message_err(&if DELETE_TO_TRASH {
                format!("沒能把 {name} 移到資源回收筒：{e}")
            } else {
                format!("沒能刪除 {name}：{e}")
            });
            return;
        }
        if DELETE_TO_TRASH {
            state.send_message_info(&format!("已把 {name} 移到資源回收筒"));
        } else {
            state.send_message_info(&format!("已刪除 {name}"));
        }
        // remove from cache so we don't suceed to load it agaim
        state.player.cache.remove(&p);
    }
    clear_image(state);
}

/// Display RGBA values nicely
pub fn disp_col(col: [f32; 4]) -> String {
    format!("{:.0},{:.0},{:.0},{:.0}", col[0], col[1], col[2], col[3])
}

/// The color as #rrggbbaa, as it is stored. Not through egui's Color32, which
/// premultiplies: the color of a transparent pixel would be lost.
pub fn hex_color(col: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", col[0], col[1], col[2], col[3])
}

/// Normalized RGB values (0-1)
pub fn disp_col_norm(col: [f32; 4], divisor: f32) -> String {
    format!(
        "{:.2},{:.2},{:.2},{:.2}",
        col[0] / divisor,
        col[1] / divisor,
        col[2] / divisor,
        col[3] / divisor
    )
}

/// 按 Esc 要不要離開全螢幕：只在全螢幕、沒有別的東西（視窗、選單、拉框、標註）要用 Esc 時
pub fn escape_leaves_fullscreen(fullscreen: bool, escape: bool, busy: bool) -> bool {
    fullscreen && escape && !busy
}

pub fn toggle_fullscreen(ctx: &egui::Context, state: &mut OculanteState) {
    let fullscreen = ctx.input(|i| i.viewport().fullscreen).unwrap_or(false);
    let anchor = match ctx.input(|i| i.viewport().inner_rect) {
        Some(inner) => Some(FullscreenAnchor::Origin(inner.min)),
        // Wayland does not tell where the window is
        None => Some(crate::image_editing::canvas_rect(ctx))
            .filter(|canvas| canvas.is_finite() && canvas.area() > 0.)
            .map(FullscreenAnchor::Canvas),
    };
    state.fullscreen_origin = anchor.map(|anchor| (anchor, std::time::Instant::now()));
    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
}

/// The window's content moves on the screen when fullscreen is switched on or off.
/// Move the image back by as much, so the pixel under the cursor stays under it. The
/// window can take a few frames to get there, on macOS it is animated.
pub fn follow_fullscreen(ctx: &egui::Context, state: &mut OculanteState) {
    let Some((FullscreenAnchor::Origin(origin), moved_at)) = state.fullscreen_origin else {
        return;
    };
    // After that the window was moved by hand
    if moved_at.elapsed() > std::time::Duration::from_secs(2) {
        state.fullscreen_origin = None;
        return;
    }
    match ctx.input(|i| i.viewport().inner_rect) {
        Some(inner) if inner.min != origin => {
            let moved = origin - inner.min;
            state.image_geometry.offset.x += moved.x;
            state.image_geometry.offset.y += moved.y;
            debug!("Fullscreen moved the window by {moved:?}");
            state.fullscreen_origin = Some((
                FullscreenAnchor::Origin(inner.min),
                std::time::Instant::now(),
            ));
        }
        _ => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
    }
}

/// Where the window is not known (Wayland), the image keeps its place in proportion
/// to the area that shows it: centred stays centred, a third from the left stays a
/// third from the left.
pub fn follow_fullscreen_canvas(
    ctx: &egui::Context,
    state: &mut OculanteState,
    canvas: egui::Rect,
) {
    let Some((FullscreenAnchor::Canvas(before), changed_at)) = state.fullscreen_origin else {
        return;
    };
    // After that the window or a panel was resized by hand
    if changed_at.elapsed() > std::time::Duration::from_secs(2) {
        state.fullscreen_origin = None;
        return;
    }
    if canvas == before || canvas.area() <= 0. {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        return;
    }
    let fraction = keep_in_proportion(&mut state.image_geometry, before, canvas);
    debug!(
        "Fullscreen resized the canvas from {before:?} to {canvas:?}, the image stays at {fraction:?}"
    );
    state.fullscreen_origin = Some((FullscreenAnchor::Canvas(canvas), std::time::Instant::now()));
}

/// Moves the image from one canvas to another so its centre is at the same fraction of
/// either. Gives that fraction.
pub fn keep_in_proportion(
    geometry: &mut ImageGeometry,
    before: egui::Rect,
    after: egui::Rect,
) -> Vector2<f32> {
    let centre = geometry.offset + geometry.dimensions.size_vec() * geometry.scale / 2.;
    let fraction = Vector2::new(
        (centre.x - before.min.x) / before.width(),
        (centre.y - before.min.y) / before.height(),
    );
    geometry.offset += Vector2::new(
        after.min.x + fraction.x * after.width(),
        after.min.y + fraction.y * after.height(),
    ) - centre;
    fraction
}

/// Determine if an enxtension is compatible with oculante
pub fn is_ext_compatible(fname: &Path) -> bool {
    SUPPORTED_EXTENSIONS.contains(
        &fname
            .extension()
            .unwrap_or_default()
            .to_str()
            .unwrap_or_default()
            .to_lowercase()
            .as_str(),
    )
}

/// Mark pixels with no alpha but color info
pub fn highlight_bleed(img: &DynamicImage) -> DynamicImage {
    let mut updated_img = img.to_rgba8();
    updated_img.par_chunks_mut(4).for_each(|pixel| {
        if pixel[3] == 0 && (pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0) {
            pixel[1] = pixel[1].saturating_add(100);
            pixel[3] = 255;
        }
    });
    DynamicImage::ImageRgba8(updated_img)
}

/// Mark pixels with transparency
pub fn highlight_semitrans(img: &DynamicImage) -> DynamicImage {
    let mut updated_img = img.to_rgba8();
    updated_img.par_chunks_mut(4).for_each(|pixel| {
        if pixel[3] != 0 && pixel[3] != 255 {
            pixel[1] = pixel[1].saturating_add(100);
            pixel[3] = pixel[1].saturating_add(100);
        }
    });
    DynamicImage::ImageRgba8(updated_img)
}

pub fn scale_pt(
    origin: Vector2<f32>,
    pt: Vector2<f32>,
    scale: f32,
    scale_inc: f32,
) -> Vector2<f32> {
    ((pt - origin) * scale_inc) / scale
}

pub fn pos_from_coord(
    origin: Vector2<f32>,
    pt: Vector2<f32>,
    bounds: Vector2<f32>,
    scale: f32,
) -> Vector2<f32> {
    let mut size = (pt - origin) / scale;
    size.x = clamp(size.x, 0.0, bounds.x - 1.0);
    size.y = clamp(size.y, 0.0, bounds.y - 1.0);
    size
}

/// The version of the image and of its edits that the numbers of the info panel are for
pub type InfoVersion = (u64, u64);

/// Computes the numbers of the info panel for an image in the background. EXIF and
/// DICOM are read from the file, unless they are known from numbers computed before
/// for it: edits do not change them. The numbers come back with the version of the
/// image they belong to.
pub fn send_extended_info(
    img: Arc<DynamicImage>,
    path: Option<PathBuf>,
    known: Option<&ExtendedImageInfo>,
    version: InfoVersion,
    channel: &ExtendedInfoChannel,
) {
    let sender = channel.0.clone();
    let known = known.map(|info| {
        (
            info.exif.clone(),
            info.dicom.clone(),
            info.color_profile.clone(),
        )
    });
    thread::spawn(move || {
        let mut e_info = ExtendedImageInfo::from_dynamic_image(&img);
        match known {
            Some((exif, dicom, color_profile)) => {
                e_info.exif = exif;
                e_info.dicom = dicom;
                e_info.color_profile = color_profile;
            }
            None => {
                if let Some(p) = path {
                    _ = e_info.with_exif(&p);
                    _ = e_info.with_dicom(&p);
                    let extension = p.extension().and_then(|e| e.to_str()).unwrap_or_default();
                    e_info.color_profile = crate::color_profile::icc_profile(&p, extension)
                        .map(|icc| crate::color_profile::name(&icc));
                }
            }
        }
        debug!("Sending extended info");
        _ = sender.send((version, e_info));
        request_repaint();
    });
}

pub trait ImageExt {
    fn size_vec(&self) -> Vector2<f32> {
        unimplemented!()
    }
}

impl ImageExt for RgbaImage {
    fn size_vec(&self) -> Vector2<f32> {
        Vector2::new(self.width() as f32, self.height() as f32)
    }
}

impl ImageExt for DynamicImage {
    fn size_vec(&self) -> Vector2<f32> {
        Vector2::new(self.width() as f32, self.height() as f32)
    }
}

impl ImageExt for (i32, i32) {
    fn size_vec(&self) -> Vector2<f32> {
        Vector2::new(self.0 as f32, self.1 as f32)
    }
}

impl ImageExt for (f32, f32) {
    fn size_vec(&self) -> Vector2<f32> {
        Vector2::new(self.0, self.1)
    }
}

impl ImageExt for (u32, u32) {
    fn size_vec(&self) -> Vector2<f32> {
        Vector2::new(self.0 as f32, self.1 as f32)
    }
}

// Have user facing copy functions use this, effective_image includes image edits
pub fn effective_image(state: &OculanteState) -> Option<&DynamicImage> {
    if state.edit_state.result_pixel_op.width() > 0 {
        Some(&state.edit_state.result_pixel_op)
    } else {
        state.current_image.as_deref()
    }
}

pub fn clipboard_copy(img: &DynamicImage) {
    if let Ok(clipboard) = &mut Clipboard::new() {
        let _ = clipboard.set_image(arboard::ImageData {
            width: img.width() as usize,
            height: img.height() as usize,
            bytes: std::borrow::Cow::Borrowed(img.to_rgba8().as_bytes()),
        });
    }
}

/// 把圖放進剪貼簿，失敗時說為什麼
pub fn clipboard_set_image(img: &DynamicImage) -> anyhow::Result<()> {
    let rgba = img.to_rgba8();
    Clipboard::new()?.set_image(arboard::ImageData {
        width: img.width() as usize,
        height: img.height() as usize,
        bytes: std::borrow::Cow::Borrowed(rgba.as_raw()),
    })?;
    Ok(())
}

pub fn clipboard_copy_path(path: &Path) {
    if let Ok(clipboard) = &mut Clipboard::new() {
        let _ = clipboard.set_text(path.display().to_string());
    }
}

pub fn last_image(state: &mut OculanteState) {
    if let Some(img_location) = state.current_path.clone() {
        let last = state.scrubber.len().saturating_sub(1);
        let next_img = state.scrubber.set(last);
        // prevent reload if at last or first
        if next_img != img_location {
            state.load(&next_img);
        }
    }
}

pub fn first_image(state: &mut OculanteState) {
    if let Some(img_location) = state.current_path.clone() {
        let next_img = state.scrubber.set(0);
        // prevent reload if at last or first
        if next_img != img_location {
            state.load(&next_img);
        }
    }
}

/// 畫面上那張圖的大小：有編輯結果就是結果（動畫的格子不套編輯），否則是原圖
pub fn shown_dimensions(
    current: Option<&DynamicImage>,
    edit_result: &DynamicImage,
    animation: bool,
) -> Option<(u32, u32)> {
    if edit_result.width() > 0 && !animation {
        Some(edit_result.dimensions())
    } else {
        current.map(|img| img.dimensions())
    }
}

/// 關閉目前的圖片，畫面清空。不刪檔案，也不關程式。
pub fn close_image(state: &mut OculanteState) {
    state.player.stop();
    state.current_image = None;
    state.current_path = None;
    state.shown_path = None;
    state.image_metadata = None;
    state.edit_state = Default::default();
    state.scrubber = Default::default();
    state.sequence = None;
    state.animated = false;
    state.is_loaded = true;
    state.close_requested = true;
}

/// clear the current image
pub fn clear_image(state: &mut OculanteState) {
    let next_img = state.scrubber.remove_current();
    debug!("Clearing image. Next is {}", next_img.display());
    if state.scrubber.entries.is_empty() {
        state.player.stop();
        state.current_image = None;
        state.current_path = None;
        state.image_metadata = None;
        // 播放中的動畫也停掉，跟 close_image 一樣
        state.close_requested = true;
        return;
    }
    // prevent reload if at last or first
    if Some(&next_img) != state.current_path.as_ref() {
        state.load(&next_img);
    }
}

/// Show the next image of the compare list at the position stored for it.
pub fn compare_next(state: &mut OculanteState) {
    if let Some(item) = state.compare_list.next() {
        let (path, item, geometry) = (item.path.clone(), item.item, item.geometry);
        compare_show(state, &path, item, geometry);
    }
}

/// Show an image of the compare list at the position stored for it.
pub fn compare_show(state: &mut OculanteState, path: &Path, item: usize, geometry: ImageGeometry) {
    state.is_loaded = false;
    state.current_path = Some(path.to_owned());
    state.set_item(path, item, None);
    state.player.load_advanced(
        path,
        item,
        Some(Frame::CompareResult(Default::default(), geometry)),
    );
}

/// Turn a command line argument into a path. Desktop launchers using `%U`
/// pass `file://` URIs, which are decoded here; anything else is a plain path.
pub fn path_from_arg(arg: &str) -> PathBuf {
    let Some(rest) = arg.strip_prefix("file://") else {
        return PathBuf::from(arg);
    };
    // Skip an optional host, such as `localhost`
    let rest = &rest[rest.find('/').unwrap_or(rest.len())..];
    let decoded = percent_encoding::percent_decode_str(rest);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(OsStr::from_bytes(&decoded.collect::<Vec<u8>>()))
    }
    #[cfg(not(unix))]
    {
        let decoded = decoded.decode_utf8_lossy();
        // `file:///C:/x` names `C:/x` on Windows
        PathBuf::from(decoded.strip_prefix('/').unwrap_or(&decoded))
    }
}

/// Open the images or folders the app was started with.
pub fn open_paths(state: &mut OculanteState, paths_to_open: Vec<PathBuf>) {
    debug!("Image is: {:?}", paths_to_open);

    if paths_to_open.len() == 1 {
        let location = paths_to_open.into_iter().next().unwrap();
        if location.is_dir() {
            if let Ok(first) =
                find_first_image_in_directory(&location, state.volatile_settings.file_sort)
            {
                state.load(&first);
            }
        } else {
            state.load(&location);
        }
    } else if paths_to_open.len() > 1 {
        let location = paths_to_open.first().unwrap();
        if location.is_dir() {
            if let Ok(first) =
                find_first_image_in_directory(location, state.volatile_settings.file_sort)
            {
                state.load(&first);
            }
        } else {
            state.load(location);
        }
        state.scrubber.fixed_paths = paths_to_open.iter().all(|p| p.is_file());
        state.scrubber.entries = paths_to_open;
        state.scrubber.wrap = state.persistent_settings.wrap_folder;
        state.scrubber.sort = state.volatile_settings.file_sort;
    }
}

pub fn next_image(state: &mut OculanteState) {
    let next_img = state.scrubber.next();
    // prevent reload if at last or first
    if Some(&next_img) != state.current_path.as_ref() {
        state.load(&next_img);
    }
}

pub fn prev_image(state: &mut OculanteState) {
    let prev_img = state.scrubber.prev();
    // prevent reload if at last or first
    if Some(&prev_img) != state.current_path.as_ref() {
        state.load(&prev_img);
    }
}

/// 顯示給人看的程式名稱（視窗標題、Windows「開啟檔案」清單）。
/// 設定資料夾、Release 倉庫都還叫 oculante，不跟著改。
pub const APP_NAME: &str = "阿梓看圖";

// Oculante's version, in release builds it shows as a version number, in debug builds it shows dev hash
pub fn app_version() -> String {
    if cfg!(debug_assertions) {
        format!("dev ({})", env!("GIT_HASH"))
    } else {
        env!("CARGO_PKG_VERSION").into()
    }
}

// For debug section in preferences.
pub fn detailed_version() -> String {
    if cfg!(debug_assertions) {
        app_version()
    } else {
        format!("{} ({})", env!("CARGO_PKG_VERSION"), env!("GIT_HASH"))
    }
}

/// Set the window title
pub fn set_title(ctx: &egui::Context, state: &mut OculanteState) {
    let p = state.current_path.clone().unwrap_or_default();

    let mut title_string = state
        .persistent_settings
        .title_format
        .replacen("{APP}", APP_NAME, 10)
        .replacen("{VERSION}", &app_version(), 10)
        .replacen("{FULLPATH}", &format!("{}", p.display()), 10)
        .replacen(
            "{NUM}",
            &state.folder_position().map(|(index, total)| format!("{index}/{total}"))
                .unwrap_or_default(),
            10,
        )
        .replacen(
            "{FILENAME}",
            &p.file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default(),
            10,
        )
        .replacen(
            "{RES}",
            &format!(
                "{}x{}",
                state.image_geometry.dimensions.0, state.image_geometry.dimensions.1
            ),
            10,
        );

    if let Some(sequence) = state.sequence() {
        title_string.push_str(&format!(" [{}/{}]", sequence.current + 1, sequence.count));
    }

    if state.persistent_settings.zen_mode {
        title_string.push_str(&format!(
            "          '{}' to disable zen mode",
            lookup(&state.persistent_settings.shortcuts, &InputEvent::ZenMode)
        ));
    }

    ctx.send_viewport_cmd(egui::ViewportCommand::Title(title_string));
}

pub fn fit(oldvalue: f32, oldmin: f32, oldmax: f32, newmin: f32, newmax: f32) -> f32 {
    (((oldvalue - oldmin) * (newmax - newmin)) / (oldmax - oldmin)) + newmin
}

pub fn toggle_zen_mode(state: &mut OculanteState, ctx: &egui::Context) {
    state.persistent_settings.zen_mode = !state.persistent_settings.zen_mode;
    if state.persistent_settings.zen_mode && state.persistent_settings.show_zen_mode_notification {
        _ = state.message_channel.0.send(Message::Info(format!(
            "已開專注模式，按「{}」可以切換",
            lookup(&state.persistent_settings.shortcuts, &InputEvent::ZenMode)
        )));
    }
    set_title(ctx, state);
}

/// Fix missing exif by re-applying exif to saved files
/// The channel for the numbers of the info panel, with the version of the image
pub type ExtendedInfoChannel = (
    Sender<(InfoVersion, ExtendedImageInfo)>,
    Receiver<(InfoVersion, ExtendedImageInfo)>,
);

/// The EXIF data of a file, to write into a copy of the image that is saved.
/// Only what is about the photo goes along, not what is about the file: the
/// copy is saved upright and maybe smaller, the thumbnail would be the old one,
/// a maker note points into the old file. A TIFF or RAW file is its own EXIF
/// block, pixels and all, which made a JPEG copy panic and a PNG copy as big as
/// the RAW.
pub fn raw_exif(path: &Path) -> Option<Bytes> {
    use exif::{In, Tag};
    let mut reader = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let exif = exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut reader)
        .or_else(|e| {
            e.distill_partial_result(|errors| debug!("EXIF of {}: {errors:?}", path.display()))
        })
        .ok()?;
    let about_the_photo = |field: &&exif::Field| {
        field.ifd_num == In::PRIMARY
            && field.tag.description().is_some()
            && !matches!(field.value, exif::Value::Unknown(..))
            && match field.tag {
                Tag::Orientation | Tag::PixelXDimension | Tag::PixelYDimension | Tag::MakerNote => {
                    false
                }
                Tag(exif::Context::Tiff, _) => matches!(
                    field.tag,
                    Tag::ImageDescription
                        | Tag::Make
                        | Tag::Model
                        | Tag::Software
                        | Tag::DateTime
                        | Tag::Artist
                        | Tag::Copyright
                ),
                Tag(exif::Context::Exif | exif::Context::Gps, _) => true,
                _ => false,
            }
    };
    let mut fields = exif.fields().filter(about_the_photo).peekable();
    fields.peek()?;
    let mut writer = exif::experimental::Writer::new();
    fields.for_each(|field| writer.push_field(field));
    let mut buf = Cursor::new(Vec::new());
    if let Err(e) = writer.write(&mut buf, exif.little_endian()) {
        debug!("EXIF of {} not kept: {e}", path.display());
        return None;
    }
    Some(buf.into_inner().into())
}

pub fn fix_exif(p: &Path, exif: Option<Bytes>) -> Result<()> {
    if let Some(output) = with_exif(p, exif)? {
        std::fs::write(p, output)?;
    }
    Ok(())
}

/// 檔案 `p` 換上 `exif` 之後的內容，只在記憶體裡做，不寫檔。`None` 是不用改
/// （EXIF 太大放不進 JPEG）。出錯表示 EXIF 帶不上，檔案本身沒動過。
pub fn with_exif(p: &Path, exif: Option<Bytes>) -> Result<Option<Vec<u8>>> {
    let input = std::fs::read(p)?;
    let mut dynimage = DynImage::from_bytes(input.into())?.context("Unsupported EXIF format")?;
    // A JPEG holds it in one segment of up to 64 KB, img-parts panics on more
    if matches!(dynimage, DynImage::Jpeg(_)) && exif.as_ref().is_some_and(|e| e.len() > 65527) {
        info!("The EXIF data is too big for a JPEG, saved without it");
        return Ok(None);
    }
    dynimage.set_exif(exif);
    let mut output = Vec::new();
    dynimage.encoder().write_to(&mut output)?;
    Ok(Some(output))
}

pub fn clipboard_to_image() -> Result<DynamicImage> {
    let clipboard = &mut Clipboard::new().map_err(|e| anyhow::anyhow!("打不開剪貼簿（{e}）"))?;

    let imagedata = clipboard
        .get_image()
        .map_err(|e| anyhow::anyhow!("剪貼簿裡沒有圖片（{e}）"))?;
    let image = image::RgbaImage::from_raw(
        imagedata.width as u32,
        imagedata.height as u32,
        (imagedata.bytes).to_vec(),
    )
    .context("剪貼簿裡的圖片讀不出來")?;

    Ok(DynamicImage::ImageRgba8(image))
}

pub fn set_zoom(scale: f32, from_center: Option<Vector2<f32>>, state: &mut OculanteState) {
    let delta = scale - state.image_geometry.scale;
    let zoom_point = from_center.unwrap_or(state.cursor);
    state.image_geometry.offset -= scale_pt(
        state.image_geometry.offset,
        zoom_point,
        state.image_geometry.scale,
        delta,
    );
    state.image_geometry.scale = scale;
}

pub fn get_pixel_checked(img: &DynamicImage, x: u32, y: u32) -> Option<Rgba<u8>> {
    if img.in_bounds(x, y) {
        return Some(img.get_pixel(x, y));
    }
    None
}

/// DICOM files carry "DICM" after a preamble of 128 bytes. Files are told
/// apart by that, whatever their name.
fn is_dicom(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 132];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && &head[128..] == b"DICM"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Esc 只在全螢幕、沒有別的東西要用 Esc 時離開全螢幕
    #[test]
    fn escape_leaves_fullscreen_only_when_nothing_else_wants_it() {
        assert!(escape_leaves_fullscreen(true, true, false));
        // 不是全螢幕：Esc 不切換，免得反而進入全螢幕
        assert!(!escape_leaves_fullscreen(false, true, false));
        // 視窗、選單、拉框、標註開著：Esc 給它們
        assert!(!escape_leaves_fullscreen(true, true, true));
        assert!(!escape_leaves_fullscreen(true, false, false));
    }

    fn wheel(y: f32, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0., y),
            phase: egui::TouchPhase::Move,
            modifiers,
        }
    }

    /// Ctrl or Cmd and the wheel go through the images as in 0.9.6: down is the
    /// next one, one image a frame. egui leaves its scroll delta at zero then, so
    /// for a while they did nothing. A pinch zooms, the wheel alone does neither.
    #[test]
    fn ctrl_and_the_wheel_go_through_the_images() {
        let ctrl = egui::Modifiers::CTRL;
        // what egui-winit gives for Cmd on a Mac
        let cmd = egui::Modifiers {
            mac_cmd: true,
            command: true,
            ..Default::default()
        };
        let browse_and_pinch = |events: &[egui::Event]| browse_and_pinch(events, 0., None);
        assert_eq!(browse_and_pinch(&[wheel(-1., ctrl)]), (1, 1.));
        assert_eq!(browse_and_pinch(&[wheel(1., cmd)]), (-1, 1.));
        // X11 sends a notch in two events
        assert_eq!(browse_and_pinch(&[wheel(-1., ctrl), wheel(-1., ctrl)]).0, 1);
        assert_eq!(
            browse_and_pinch(&[wheel(-1., egui::Modifiers::NONE)]),
            (0, 1.)
        );
        assert_eq!(
            browse_and_pinch(&[wheel(-1., egui::Modifiers::SHIFT)]),
            (0, 1.)
        );
        let (browse, pinch) = browse_and_pinch(&[egui::Event::Zoom(1.25), egui::Event::Zoom(2.)]);
        assert_eq!((browse, pinch), (0, 2.5));
        assert_eq!(browse_and_pinch(&[]), (0, 1.));
        // a part of a notch goes through the images too, where a pinch does not come as the wheel
        assert_eq!(browse_and_pinch(&[wheel(0.25, ctrl)]), (-1, 1.));
    }

    /// On Windows a pinch on a touchpad comes as Ctrl and the wheel, in parts of a
    /// notch. It zoomed nowhere and went through the whole folder instead.
    #[test]
    fn a_pinch_as_ctrl_and_the_wheel_zooms() {
        let ctrl = egui::Modifiers::CTRL;
        let mut wheel_pinch = WheelPinch::default();
        let mut frame =
            |events: &[egui::Event], now| browse_and_pinch(events, now, Some(&mut wheel_pinch));
        // whole notches go through the images
        assert_eq!(frame(&[wheel(-1., ctrl)], 1.), (1, 1.));
        // fingers apart zoom in, together zoom out
        let (browse, pinch) = frame(&[wheel(0.1, ctrl), wheel(0.15, ctrl)], 2.);
        assert_eq!(browse, 0);
        assert!((pinch - 0.05f32.exp()).abs() < 1e-6, "{pinch}");
        let (browse, pinch) = frame(&[wheel(-0.4, ctrl)], 2.1);
        assert_eq!(browse, 0);
        assert!(pinch < 1., "{pinch}");
        // exactly a notch in the middle of a pinch zooms as well
        let (browse, pinch) = frame(&[wheel(1., ctrl)], 2.3);
        assert_eq!(browse, 0);
        assert!(pinch > 1., "{pinch}");
        // and when it is over, a notch goes to the next image again
        assert_eq!(frame(&[wheel(-1., ctrl)], 3.), (1, 1.));
        // the wheel alone still does neither
        assert_eq!(frame(&[wheel(0.2, egui::Modifiers::NONE)], 3.1), (0, 1.));
    }

    /// Two fingers on a touchscreen zoom by how far they spread, one finger does not.
    /// winit gives a trackpad pinch on macOS only, touches everywhere.
    #[test]
    fn two_fingers_zoom() {
        use egui::TouchPhase::*;
        let ctx = egui::Context::default();
        // what egui-winit sends: the touch, and for the first finger the pointer too,
        // egui starts a gesture only with one
        let touch = |id, phase, x| {
            let pos = egui::pos2(x, 100.);
            let mut events = vec![egui::Event::Touch {
                device_id: egui::TouchDeviceId(1),
                id: egui::TouchId(id),
                phase,
                pos,
                force: None,
            }];
            if id == 0 {
                events.push(egui::Event::PointerMoved(pos));
                if phase == Start {
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    });
                }
            }
            events
        };
        let zoom = |events| {
            let mut factor = 0.;
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| factor = ui.input(touch_zoom))
                .textures_delta
                .clear();
            factor
        };
        assert_eq!(zoom(touch(0, Start, 150.)), 1.);
        assert_eq!(zoom(touch(0, Move, 160.)), 1.);
        // the second finger down, then twice as far apart, then half as far
        assert_eq!(zoom(touch(1, Start, 260.)), 1.);
        assert!((zoom(touch(1, Move, 360.)) - 2.).abs() < 1e-5);
        assert!((zoom(touch(1, Move, 260.)) - 0.5).abs() < 1e-5);
        assert_eq!(zoom(touch(1, End, 260.)), 1.);
        assert_eq!(zoom(touch(0, Move, 300.)), 1.);
    }

    /// Two fingers on a trackpad move the image, the wheel of a mouse does not, and
    /// neither does a trackpad with Ctrl or Cmd held
    #[test]
    fn two_fingers_on_a_trackpad_pan() {
        let wheel = |unit, x, y, modifiers| egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(x, y),
            phase: egui::TouchPhase::Move,
            modifiers,
        };
        let none = egui::Modifiers::NONE;
        let (points, lines) = (egui::MouseWheelUnit::Point, egui::MouseWheelUnit::Line);
        let mut trackpad = false;
        let pan = trackpad_pan(
            &[wheel(points, 3., -4., none), wheel(points, 1., -2., none)],
            &mut trackpad,
        );
        assert_eq!((pan, trackpad), (egui::vec2(4., -6.), true));
        // a frame without scrolling, where egui still smooths what came before
        assert_eq!(trackpad_pan(&[], &mut trackpad), egui::Vec2::ZERO);
        assert!(trackpad, "the trackpad scrolled last");
        // through the images
        for held in [egui::Modifiers::CTRL, egui::Modifiers::COMMAND] {
            let pan = trackpad_pan(&[wheel(points, 0., 5., held)], &mut trackpad);
            assert_eq!(pan, egui::Vec2::ZERO);
        }
        assert!(trackpad, "browsing leaves it");
        let pan = trackpad_pan(&[wheel(lines, 0., 1., none)], &mut trackpad);
        assert_eq!((pan, trackpad), (egui::Vec2::ZERO, false));
    }

    /// A notch of a mouse wheel zooms by about half as in 0.9.6, also on macOS,
    /// where it zoomed several times as much in the rc (#813)
    #[test]
    fn a_notch_of_the_wheel_zooms_by_half() {
        // egui makes a notch 40 points and spreads them over the next frames
        let notch = |points: f32, trackpad, multiplier| {
            let mut scale = 1.;
            for _ in 0..10 {
                scale += scroll_zoom(points / 10., trackpad, multiplier, scale);
            }
            scale
        };
        assert!((notch(40., false, 1.) - 1.48).abs() < 0.01);
        assert!((notch(-40., false, 1.) - 0.66).abs() < 0.01);
        // the multiplier of the settings
        assert!((notch(40., false, 0.5) - 1.22).abs() < 0.01);
        // a trackpad on macOS scrolls in fewer points
        assert!((notch(6., true, 1.) - 1.48).abs() < 0.01);
    }

    /// A wheel spun fast on macOS zooms a notch for each of its events, as in 0.9.6.
    /// macOS speeds it up and sends a notch as several lines then, in rc.3 that
    /// zoomed far too fast (#813).
    #[test]
    fn a_wheel_spun_fast_zooms_a_notch_an_event() {
        let none = egui::Modifiers::NONE;
        let notches = |events: &[egui::Event]| wheel_notches(events, 40.);
        assert_eq!(notches(&[wheel(1., none), wheel(-0.5, none)]), [40., -20.]);
        // sped up by macOS
        assert_eq!(notches(&[wheel(6., none), wheel(-12., none)]), [40., -40.]);
        // through the images
        assert!(
            notches(&[
                wheel(1., egui::Modifiers::CTRL),
                wheel(1., egui::Modifiers::COMMAND)
            ])
            .is_empty()
        );
        // a trackpad
        let trackpad = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., 30.),
            phase: egui::TouchPhase::Move,
            modifiers: none,
        };
        assert!(notches(&[trackpad]).is_empty());
        // five fast events zoom as much as five notches, about 1.4 times each
        let zoom = |notches: Vec<f32>| {
            let mut scale = 1.;
            for notch in notches {
                scale += scroll_zoom(notch, false, 1., scale);
            }
            scale
        };
        let fast = zoom(notches(&vec![wheel(6., none); 5]));
        assert!((fast - 1.4f32.powi(5)).abs() < 0.01, "{fast}");
        assert_eq!(fast, zoom(notches(&vec![wheel(1., none); 5])));
    }

    /// A pinch keeps the pixel under the cursor where it is
    #[test]
    fn zooming_keeps_the_pixel_under_the_cursor() {
        let mut state = OculanteState::default();
        state.image_geometry.scale = 1.;
        state.image_geometry.offset = Vector2::new(100., 50.);
        state.cursor = Vector2::new(300., 250.);
        let under = (state.cursor - state.image_geometry.offset) / state.image_geometry.scale;
        zoom_at_cursor(&mut state, 1.5);
        assert_eq!(state.image_geometry.scale, 2.5);
        let after = (state.cursor - state.image_geometry.offset) / state.image_geometry.scale;
        assert!((after - under).norm() < 1e-4, "{under} moved to {after}");
        // out of bounds it stays
        zoom_at_cursor(&mut state, 100.);
        assert_eq!(state.image_geometry.scale, 2.5);
    }

    /// A file that can not be deleted is reported as such and stays on screen.
    /// Before, the app said it was deleted and moved on.
    #[test]
    fn failed_delete_is_reported() {
        let mut state = OculanteState::default();
        let missing = std::env::temp_dir().join("oculante_test_not_there/missing.png");
        state.current_path = Some(missing.clone());
        delete_file(&mut state);
        let messages: Vec<Message> = state.message_channel.1.try_iter().collect();
        assert!(
            matches!(messages.as_slice(), [Message::Error(e)] if e.contains("missing.png")),
            "expected one error, got {messages:?}"
        );
        assert_eq!(state.current_path, Some(missing));
    }

    /// On NetBSD and FreeBSD the file is removed for good, the question said it went to the trash
    #[test]
    fn the_delete_question_says_where_the_file_goes() {
        assert_eq!(
            delete_question("a.png", true),
            "要把「a.png」移到資源回收筒嗎？
之後可以從資源回收筒還原。"
        );
        let removed = delete_question("a.png", false);
        assert!(!removed.contains("資源回收筒"), "{removed}");
        assert!(removed.contains("救不回來"), "{removed}");
        assert_eq!(
            DELETE_TO_TRASH,
            !cfg!(any(target_os = "netbsd", target_os = "freebsd"))
        );
    }

    /// Saving over an animation keeps only the frame shown, the question says so.
    /// Only formats Oculante writes are saved over, any other file became a PNG
    /// under its old name, a camera RAW file too (#821).
    #[test]
    fn overwrite_says_what_is_lost_and_only_where_it_can_write() {
        assert_eq!(overwrite_question(false), "要覆蓋原檔嗎？");
        assert!(overwrite_question(true).contains("動畫的其他格會不見"));
        let encoders = crate::file_encoder::FileEncoder::all();
        let writes = |name: &str| {
            crate::file_encoder::FileEncoder::for_path(Path::new(name), &encoders).map(|e| e.ext())
        };
        assert_eq!(writes("a.jpg").as_deref(), Some("jpg"));
        assert_eq!(writes("A.JPEG").as_deref(), Some("jpg"));
        for name in ["a.png", "a.webp", "a.bmp", "a.avif"] {
            assert!(writes(name).is_some(), "{name}");
        }
        for name in [
            "a.gif", "a.tif", "a.heic", "a.cr3", "a.nef", "a.dcm", "a.exr", "a",
        ] {
            assert_eq!(writes(name), None, "{name}");
        }
    }

    /// Only DICOM files are read as DICOM. Every image was tried before.
    #[test]
    fn dicom_is_recognised_by_content() {
        let dir = std::env::temp_dir();
        let dicom = dir.join("oculante_test_is_dicom.png");
        let mut bytes = vec![0u8; 128];
        bytes.extend_from_slice(b"DICM");
        std::fs::write(&dicom, &bytes).unwrap();
        let short = dir.join("oculante_test_is_dicom_short.dcm");
        std::fs::write(&short, b"DICM").unwrap();
        assert!(is_dicom(&dicom), "a DICOM file with the extension of a PNG");
        assert!(!is_dicom(&short), "a file too short to be DICOM");
        assert!(!is_dicom(Path::new("res/tests/test.png")));
        _ = std::fs::remove_file(dicom);
        _ = std::fs::remove_file(short);
    }

    #[test]
    fn image_info_does_not_depend_on_the_layout() {
        // high enough for several bands of rows, counted in parallel
        let (w, h) = (37, 150);
        let rgba = RgbaImage::from_fn(w, h, |x, y| {
            let v = (x * 7 + y * 13) as u8;
            image::Rgba([
                v,
                v.wrapping_mul(3),
                (x * y) as u8,
                if x % 5 == 0 { 0 } else { 255 },
            ])
        });
        let base = DynamicImage::ImageRgba8(rgba);
        let images = [
            DynamicImage::ImageLuma8(base.to_luma8()),
            DynamicImage::ImageLumaA8(base.to_luma_alpha8()),
            DynamicImage::ImageRgb8(base.to_rgb8()),
            base.clone(),
            DynamicImage::ImageLuma16(base.to_luma16()),
            DynamicImage::ImageRgb16(base.to_rgb16()),
            DynamicImage::ImageRgba16(base.to_rgba16()),
            DynamicImage::ImageRgb32F(base.to_rgb32f()),
            DynamicImage::ImageRgba32F(base.to_rgba32f()),
        ];
        for img in images {
            // counted the simple way, from the image converted to RGBA
            let pixels: Vec<[u8; 4]> = img.to_rgba8().pixels().map(|p| p.0).collect();
            let colors: std::collections::HashSet<[u8; 3]> =
                pixels.iter().map(|p| [p[0], p[1], p[2]]).collect();
            let histogram = |c: usize| -> Vec<(i32, u64)> {
                (0..256)
                    .map(|v| {
                        (
                            v as i32,
                            pixels.iter().filter(|p| p[c] as usize == v).count() as u64,
                        )
                    })
                    .collect()
            };
            let info = ExtendedImageInfo::from_dynamic_image(&img);
            let layout = img.color();
            assert_eq!(info.num_pixels, (w * h) as usize, "{layout:?}");
            assert_eq!(info.num_colors, colors.len(), "{layout:?}");
            assert_eq!(
                info.num_transparent_pixels,
                pixels.iter().filter(|p| **p == [0, 0, 0, 0]).count(),
                "{layout:?}"
            );
            assert_eq!(info.red_histogram, histogram(0), "{layout:?}");
            assert_eq!(info.green_histogram, histogram(1), "{layout:?}");
            assert_eq!(info.blue_histogram, histogram(2), "{layout:?}");
        }
    }
}

fn single_item(path: &std::path::Path) -> bool {
    const EXT: [&str; 6] = ["jpg", "jpeg", "png", "webp", "bmp", "gif"];
    path.extension().and_then(|e| e.to_str())
        .is_some_and(|e| EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

#[test]
fn quick_browse_keeps_container_counting_and_animation_handling() {
    for name in ["a.JpG", "b.png", "c.gif", "d.WEBP", "e.bmp", "f.jpeg"] {
        let path = std::path::Path::new(name);
        assert!(single_item(path));
        assert_eq!(crate::image_loader::image_count(path), 1);
    }
    for name in ["a.JPG.tif", "a.tiff", "f.ktx2", "a.HeIc", "b.hif", "a.dcm", "a.ima", "hidden"] {
        assert!(!single_item(std::path::Path::new(name)));
    }
}

#[test]
fn load_error_tells_a_deleted_file_from_an_offline_folder() {
    let dir = std::env::temp_dir().join(format!("oculante-load-error-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let broken = dir.join("broken.jpg");
    std::fs::write(&broken, b"not a picture").unwrap();
    // 這兩種解碼失敗時沒有回報錯誤，只是一格都沒送
    let broken_jxl = dir.join("broken.jxl");
    std::fs::write(&broken_jxl, b"not a picture").unwrap();
    let broken_gif = dir.join("broken.gif");
    std::fs::write(&broken_gif, b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff\x77").unwrap();
    for (path, expected) in [
        (dir.join("deleted.jpg"), true),
        (dir.join("offline").join("a.jpg"), false),
        (broken, false),
        (broken_jxl, false),
        (broken_gif, false),
    ] {
        let (image_sender, _images) = mpsc::channel();
        let (message_sender, messages) = mpsc::channel();
        let (_stop, stop_receiver) = mpsc::channel();
        send_image_threaded(&path, 0, 7, image_sender, message_sender, stop_receiver, None,
            DecoderSettings::default());
        let error = loop {
            match messages.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                Message::LoadError { load, path, missing, .. } => break (load, path, missing),
                _ => continue,
            }
        };
        assert_eq!(error, (7, path, expected));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 停止後，那次載入已經送出或晚到的結果都不算數
#[test]
fn stop_drops_the_results_of_the_load_it_stopped() {
    let (image_sender, images) = mpsc::channel();
    let (message_sender, _messages) = mpsc::channel();
    let mut player = Player::new(image_sender, 4, message_sender, DecoderSettings::default());
    player.load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("res/tests/moss.jpg"));
    let frame = loop {
        let frame = images.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        if matches!(frame, Frame::Loaded { .. }) {
            break frame;
        }
    };
    assert!(current_frame(frame.clone(), player.current_load()).is_some());
    player.stop();
    assert!(current_frame(frame, player.current_load()).is_none());
}
