//! Prepare one adjacent still in the background. Only a subsequent ordinary
//! load may claim it. No messages, UI changes or cache writes from the worker.
use crate::{
    image_loader::{open_image_item, rotate_dynimage},
    scrubber::{Direction, Scrubber},
    settings::DecoderSettings,
    utils::Frame,
};
use image::{DynamicImage, ImageDecoder, ImageFormat};
use std::{
    fs::File,
    io::{BufReader, Read, Seek},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

const MB: usize = 1024 * 1024;
const MAX_FILE: u64 = 24 * 1024 * 1024;
pub(crate) const MAX_DECODED: usize = 96 * MB;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    /// 存檔會把上面兩個時間寫回去，這個由檔案系統自己記，內容一換就會變
    #[cfg(windows)]
    changed: i64,
}

/// The time of the last change to the file or its attributes. `None` where the
/// file system does not keep it (FAT, exFAT): those files are not predicted.
#[cfg(windows)]
fn change_time(path: &Path) -> Option<i64> {
    use std::os::windows::io::AsRawHandle;
    // FILE_BASIC_INFO, class 0 of GetFileInformationByHandleEx
    #[repr(C)]
    #[derive(Default)]
    struct BasicInfo {
        creation: i64,
        access: i64,
        write: i64,
        change: i64,
        attributes: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: std::os::windows::io::RawHandle,
            class: i32,
            info: *mut BasicInfo,
            size: u32,
        ) -> i32;
    }
    let file = File::open(path).ok()?;
    let mut info = BasicInfo::default();
    // SAFETY: the handle is open for the whole call, info is writable and its
    // layout and size are those of FILE_BASIC_INFO.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            0,
            &mut info,
            std::mem::size_of::<BasicInfo>() as u32,
        )
    };
    (ok != 0 && info.change != 0).then_some(info.change)
}

/// The change time of a file on a disk of this machine. `None` elsewhere, asking
/// a network share that is gone would block the window.
pub(crate) fn content_version(path: &Path) -> Option<i64> {
    #[cfg(windows)]
    if let Ok(path) = std::path::absolute(path)
        && local(&path)
    {
        return change_time(&path);
    }
    _ = path;
    None
}

#[cfg(windows)]
fn on_disk(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // Reparse point, offline, recall on open, recall on data access.
    m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) == 0
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() || m.len() == 0 || m.len() > MAX_FILE {
        return None;
    }
    #[cfg(windows)]
    if !on_disk(&m) {
        return None;
    }
    Some(Stamp {
        size: m.len(),
        modified: m.modified().ok()?,
        created: m.created().ok(),
        #[cfg(windows)]
        changed: change_time(path)?,
    })
}

fn format(path: &Path) -> Option<ImageFormat> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "png" => Some(ImageFormat::Png),
        "webp" => Some(ImageFormat::WebP),
        _ => None,
    }
}

#[cfg(windows)]
fn local(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute() {
        return false;
    }
    let root = [drive as u16, 58, 92, 0];
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    // SAFETY: root is a valid NUL-terminated, stack-owned UTF-16 drive root.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
        return false;
    }
    let mut current = PathBuf::new();
    for c in path.components() {
        current.push(c);
        if matches!(c, Component::ParentDir) {
            return false;
        }
        if matches!(c, Component::Normal(_))
            && !current.symlink_metadata().is_ok_and(|m| on_disk(&m))
        {
            return false;
        }
    }
    true
}

#[cfg(not(windows))]
fn local(_: &Path) -> bool {
    false
}

fn fits(w: u32, h: u32, bpp: u64, cap: usize) -> bool {
    w > 0 && h > 0 && w <= 16384 && h <= 16384
        && u64::from(w) * u64::from(h) * bpp.max(3) <= cap.min(MAX_DECODED) as u64
}

fn permits(path: &Path, cap: usize) -> Option<()> {
    let mut reader = BufReader::new(File::open(path).ok()?);
    let mut head = [0u8; 16];
    reader.read_exact(&mut head).ok()?;
    let kind = format(path)?;
    if image::guess_format(&head).ok()? != kind {
        return None;
    }
    reader.rewind().ok()?;
    let (dims, bpp) = match kind {
        ImageFormat::Jpeg => {
            let dim = image::ImageReader::with_format(reader, kind).into_dimensions().ok()?;
            // TurboJPEG decodes to RGB8. Keep the ceiling in bytes, not pixels.
            (dim, 3)
        }
        ImageFormat::Png => {
            let d = image::codecs::png::PngDecoder::new(reader).ok()?;
            if d.is_apng().ok()? {
                return None;
            }
            (d.dimensions(), u64::from(d.color_type().bytes_per_pixel()).max(4))
        }
        ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(reader).ok()?;
            if d.has_animation() {
                return None;
            }
            (d.dimensions(), u64::from(d.color_type().bytes_per_pixel()))
        }
        _ => return None,
    };
    fits(dims.0, dims.1, bpp, cap).then_some(())
}

#[derive(Debug)]
struct Job {
    id: u64,
    path: PathBuf,
    opts: DecoderSettings,
    cap: usize,
}

#[derive(Debug)]
struct Ready {
    path: PathBuf,
    stamp: Stamp,
    image: Arc<DynamicImage>,
    color: bool,
}

#[derive(Debug, Default)]
struct Slot {
    generation: u64,
    running: bool,
    next: Option<Job>,
    ready: Option<Ready>,
    active: Option<Active>,
}

#[derive(Debug)]
struct Active {
    id: u64,
    path: PathBuf,
    color: bool,
    forward: Option<std::sync::mpsc::Sender<Ready>>,
}

pub(crate) enum Claim {
    Ready(Arc<DynamicImage>, SystemTime),
    Loading(Pending),
}

pub(crate) struct Pending {
    rx: std::sync::mpsc::Receiver<Ready>,
    cap: usize,
}

impl Pending {
    // Called only by a foreground decode worker, never the UI thread.
    pub(crate) fn receive(self, path: &Path, opts: DecoderSettings) -> Option<Arc<DynamicImage>> {
        let r = self.rx.recv_timeout(Duration::from_secs(2)).ok()?;
        r.validated(path, opts, self.cap).map(|(img, _)| img)
    }
}

impl Ready {
    fn validated(self, path: &Path, opts: DecoderSettings, cap: usize)
        -> Option<(Arc<DynamicImage>, SystemTime)>
    {
        if path != self.path || self.color != opts.color_management
            || self.image.as_bytes().len() > cap || stamp(path)? != self.stamp
        {
            return None;
        }
        Some((self.image, self.stamp.modified))
    }
}

impl Slot {
    fn begin(&mut self, job: &Job) -> bool {
        if job.id != self.generation {
            return false;
        }
        self.active = Some(Active {
            id: job.id,
            path: job.path.clone(),
            color: job.opts.color_management,
            forward: None,
        });
        true
    }

    fn live(&self, id: u64) -> bool {
        self.generation == id || self.active.as_ref()
            .is_some_and(|a| a.id == id && a.forward.is_some())
    }


    fn discard(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.ready = None;
        self.next = None;
    }

    fn publish(&mut self, id: u64, r: Option<Ready>) {
        // One worker. A matching interactive request takes precedence over
        // publishing to the speculative slot. On failure dropping the sender
        // wakes the normal decoder. No disk I/O or waiting under this lock.
        let tx = self.active.take_if(|a| a.id == id).and_then(|a| a.forward);
        if let Some(tx) = tx {
            if let Some(ready) = r {
                let _ = tx.send(ready);
            }
        } else if id == self.generation {
            self.ready = r;
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct LookAhead(Arc<Mutex<Slot>>);

impl Drop for LookAhead {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl LookAhead {
    pub fn cancel(&self) {
        if let Ok(mut s) = self.0.lock() {
            s.discard();
        }
    }

    pub fn plan(&self, path: &Path, opts: DecoderSettings, cap: usize) {
        if !cfg!(windows) || cap < MB || format(path).is_none() {
            self.cancel();
            return;
        }
        let Ok(mut s) = self.0.lock() else { return };
        s.discard();
        s.next = Some(Job {
            id: s.generation,
            path: path.to_path_buf(),
            opts,
            cap: cap.min(MAX_DECODED),
        });
        if s.running {
            return;
        }
        s.running = true;
        let inner = Arc::clone(&self.0);
        if std::thread::Builder::new()
            .name("oc-neighbour".into())
            .spawn(move || work(inner))
            .is_err()
        {
            s.running = false;
            s.discard();
        }
    }

    /// Observe decoded pixels for speculative GL work only. Never consume the
    /// slot here: claim() still checks timestamps and budget before display.
    pub(crate) fn peek(&self, path: &Path, color: bool) -> Option<Arc<DynamicImage>> {
        let slot = self.0.try_lock().ok()?;
        let ready = slot.ready.as_ref()?;
        (ready.path == path && ready.color == color).then(|| Arc::clone(&ready.image))
    }

    pub fn claim(
        &self,
        path: &Path,
        opts: DecoderSettings,
        cap: usize,
    ) -> Option<Claim> {
        let r = {
            let mut s = self.0.lock().ok()?;
            let id = s.generation;
            if cap >= MB && let Some(a) = &mut s.active
                && a.id == id && a.path == path && a.color == opts.color_management
                && a.forward.is_none()
            {
                let (tx, rx) = std::sync::mpsc::channel();
                a.forward = Some(tx);
                s.discard();
                return Some(Claim::Loading(Pending { rx, cap }));
            }
            let r = s.ready.take();
            s.discard();
            r?
        };
        r.validated(path, opts, cap).map(|(img, t)| Claim::Ready(img, t))
    }
}

fn work(slot: Arc<Mutex<Slot>>) {
    loop {
        let job = {
            let Ok(mut s) = slot.lock() else { return };
            let Some(j) = s.next.take() else {
                s.running = false;
                return;
            };
            j
        };
        // Skip intermediate requests in a burst. No I/O under the slot lock.
        std::thread::sleep(Duration::from_millis(85));
        // Do not wait out the 85 ms coalescing delay for a real key press.
        if !slot.lock().is_ok_and(|mut s| s.begin(&job)) {
            continue;
        }
        let live = || slot.lock().is_ok_and(|s| s.live(job.id));
        let result = std::panic::catch_unwind(|| prepare(&job, live)).ok().flatten();
        if let Ok(mut s) = slot.lock() {
            s.publish(job.id, result);
        }
    }
}

fn prepare(job: &Job, live: impl Fn() -> bool) -> Option<Ready> {
    let path = &job.path;
    if !local(path) {
        return None;
    }
    let before = stamp(path)?;
    permits(path, job.cap)?;
    if !live() || stamp(path)? != before {
        return None;
    }
    // Match the interactive decoder, color conversion and orientation.
    let mut frame = open_image_item(path, 0, None, Some(job.opts)).ok()?.recv().ok()?;
    let Frame::Still(ref mut img) = frame else { return None };
    if !live() || img.as_bytes().len() > job.cap {
        return None;
    }
    let _ = rotate_dynimage(Arc::make_mut(img), path);
    if !live() || stamp(path)? != before {
        return None;
    }
    Some(Ready {
        path: path.clone(),
        stamp: before,
        image: Arc::clone(img),
        color: job.opts.color_management,
    })
}

pub(crate) fn neighbour(list: &Scrubber, shown: &Path) -> Option<PathBuf> {
    if list.entries.len() < 2 || list.entries.get(list.index)?.as_path() != shown {
        return None;
    }
    let i = match list.direction {
        Direction::Forward => list.index.checked_add(1)?,
        Direction::Backward => list.index.checked_sub(1)?,
    };
    let p = list.entries.get(i)?;
    (p != shown && p.parent() == shown.parent() && format(p).is_some()).then(|| p.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cache::{Cache, CacheMemory}, scrubber::{Direction, Scrubber}};

    fn sample(f: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("res/tests").join(f)
    }

    #[test]
    fn matches_direction_and_only_same_directory() {
        let entries = ["x/a.JPG", "x/b.png", "x/c.webp", "y/d.jpg"].map(PathBuf::from);
        let mut list = Scrubber { entries: entries.to_vec(), index: 1, ..Default::default() };
        assert_eq!(neighbour(&list, &entries[1]).as_ref(), Some(&entries[2]));
        list.direction = Direction::Backward;
        assert_eq!(neighbour(&list, &entries[1]).as_ref(), Some(&entries[0]));
        assert_eq!(neighbour(&list, &entries[2]), None);
        list.index = 0;
        assert_eq!(neighbour(&list, &entries[0]), None);
        list.index = 2;
        list.direction = Direction::Forward;
        assert_eq!(neighbour(&list, &entries[2]), None);
        list.entries[3] = "x/d.gif".into();
        assert_eq!(neighbour(&list, &entries[2]), None);
    }

    #[test]
    fn refuses_animations_giant_images_and_short_budget() {
        for f in ["APNG_throbber.png", "Animated_PNG_example_bouncing_beach_ball.png",
                  "large_image.jpg", "ultrawide.png"] {
            assert!(permits(&sample(f), MAX_DECODED).is_none(), "{f}");
        }
        for f in ["moss.jpg","large.png","mohsen-karimi.webp","pngtest_16bit.png"] {
            assert!(permits(&sample(f), MAX_DECODED).is_some(), "{f}");
            assert!(permits(&sample(f), 128).is_none());
        }
        assert!(!fits(u32::MAX, 10, 4, usize::MAX));
        assert!(!fits(0, 1, 4, 512));
        assert!(!fits(10, 10, 8, 799));
        assert!(fits(10, 10, 8, 800));
    }

    #[test]
    fn late_worker_cannot_publish_after_cancel_or_replan() {
        let mut slot = Slot::default();
        let id = slot.generation;
        slot.discard();
        let file = sample("moss.jpg");
        let fake = || Some(Ready { stamp: stamp(&file).unwrap(), path: file.clone(),
            image: Arc::new(DynamicImage::new_rgb8(1, 1)), color: true });
        slot.publish(id, fake());
        assert!(slot.ready.is_none());
        slot.publish(slot.generation, fake());
        assert!(slot.ready.is_some());
        slot.discard();
        assert!(slot.ready.is_none());
    }

    #[test]
    fn budget_and_cache_reset_apply_to_speculation() {
        let mut c = Cache::new(1);
        assert_eq!(c.spare_bytes(), 0);
        c.cache_size = 3;
        c.set_memory(CacheMemory::Megabytes(2));
        c.insert(Path::new("a"), 0, Arc::new(DynamicImage::new_rgba8(512, 512)));
        assert_eq!(c.spare_bytes(), MB);
        let id = || c.ahead.0.lock().unwrap().generation;
        let start = id();
        c.set_memory(CacheMemory::Megabytes(1));
        assert_eq!(c.spare_bytes(), 0);
        c.remove(Path::new("a"));
        c.clear();
        assert_eq!(c.ahead.0.lock().unwrap().generation, start + 3);
    }

    #[cfg(windows)]
    #[test]
    fn skips_unc_remote_and_relative_inputs() {
        for p in [r"\\server\share\pic.jpg", r"\\?\UNC\server\share\pic.png", "relative.jpg", r"C:pic.png"] {
            assert!(!local(Path::new(p)));
        }
    }

    #[cfg(windows)]
    #[test]
    fn same_pixels_as_normal_load_including_profile_and_orientation() {
        for f in ["moss.jpg", "pngtest_16bit.png", "red-at-12-oclock-with-color-profile.jpg",
                  "red-at-12-oclock-with-color-profile.png", "mohsen-karimi.webp"] {
            let path = sample(f);
            let opts = DecoderSettings::default();
            let job = Job { id: 1, path, cap: MAX_DECODED, opts };
            let ready = prepare(&job, || true).unwrap_or_else(|| panic!("failed {f}"));
            let Frame::Still(mut expected) = open_image_item(&job.path, 0, None, Some(opts))
                .unwrap().recv().unwrap() else { panic!("expected a still") };
            let _ = rotate_dynimage(Arc::make_mut(&mut expected), &job.path);
            assert_eq!(ready.image.width(), expected.width(), "{f}");
            assert_eq!(ready.image.height(), expected.height(), "{f}");
            assert_eq!(ready.image.color(), expected.color(), "{f}");
            assert!(ready.image.as_bytes() == expected.as_bytes(), "{f}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn changed_file_wrong_target_or_settings_reject_the_prediction() {
        let d = std::env::temp_dir().join(format!("oc-lookahead-{}-{}",std::process::id(),
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&d).unwrap();
        let p = d.join("test.jpg");
        std::fs::copy(sample("moss.jpg"), &p).unwrap();
        let opts = DecoderSettings::default();
        let job = Job { id: 0, path: p.clone(), opts, cap: MAX_DECODED };
        let s = LookAhead::default();
        let fill = || s.0.lock().unwrap().ready = Some(prepare(&job, || true).unwrap());
        fill();
        assert!(s.claim(&p, opts, MAX_DECODED).is_some());
        assert!(s.claim(&p, opts, MAX_DECODED).is_none());
        fill();
        assert!(s.claim(&sample("moss.jpg"), opts, MAX_DECODED).is_none());
        fill();
        let changed = DecoderSettings { color_management: !opts.color_management, ..opts };
        assert!(s.claim(&p, changed, MAX_DECODED).is_none());
        fill();
        std::fs::copy(sample("test.jpg"), &p).unwrap();
        assert!(s.claim(&p, opts, MAX_DECODED).is_none());
        std::fs::remove_file(p).unwrap();
        std::fs::remove_dir(d).unwrap();
    }

    /// 換成另一張圖（後面補零），大小和三個時間都跟原來一樣
    #[cfg(windows)]
    fn replace_keeping_size_and_times(p: &Path) {
        use std::os::windows::fs::FileTimesExt;
        let before = std::fs::metadata(p).unwrap();
        let mut bytes = std::fs::read(sample("test.jpg")).unwrap();
        assert!(bytes.len() as u64 <= before.len());
        bytes.resize(before.len() as usize, 0);
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(p, &bytes).unwrap();
        File::options().write(true).open(p).unwrap().set_times(std::fs::FileTimes::new()
            .set_accessed(before.accessed().unwrap())
            .set_modified(before.modified().unwrap())
            .set_created(before.created().unwrap())).unwrap();
        let after = std::fs::metadata(p).unwrap();
        assert_eq!((before.len(), before.modified().unwrap(), before.created().unwrap()),
            (after.len(), after.modified().unwrap(), after.created().unwrap()));
    }

    /// 看過的圖在快取裡，檔案換掉後切回來要重讀；沒換就照用快取
    #[cfg(windows)]
    #[test]
    fn cached_image_of_a_replaced_file_is_read_again() {
        use crate::utils::{Player, current_frame};
        let p = std::env::temp_dir().join(format!("oc-cached-{}.jpg", std::process::id()));
        std::fs::copy(sample("moss.jpg"), &p).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (msg, _messages) = std::sync::mpsc::channel();
        let mut player = Player::new(tx, 12, msg, DecoderSettings::default());
        let shown = |player: &Player| loop {
            let f = rx.recv_timeout(Duration::from_secs(20)).unwrap();
            if let Some((Frame::Still(img), _)) = current_frame(f, player.current_load()) {
                break img;
            }
        };
        player.load(&p);
        let first = shown(&player);
        player.cache.insert(&p, 0, Arc::clone(&first));
        player.load(&sample("test.png"));
        player.load(&p);
        let unchanged = Arc::ptr_eq(&first, &shown(&player));
        player.load(&sample("test.png"));
        replace_keeping_size_and_times(&p);
        player.load(&p);
        let second = shown(&player);
        std::fs::remove_file(&p).unwrap();
        assert!(unchanged, "an unchanged file comes from the cache");
        let size = |img: &DynamicImage| (img.width(), img.height());
        let expected = image::image_dimensions(sample("test.jpg")).unwrap();
        assert_ne!(size(&first), expected);
        assert_eq!(size(&second), expected, "a replaced file is read again");
    }

    /// 內容換掉、大小和三個時間都還原：預讀好的舊圖不能拿來用
    #[cfg(windows)]
    #[test]
    fn replaced_file_with_the_same_size_and_times_rejects_the_prediction() {
        let p = std::env::temp_dir().join(format!("oc-same-times-{}.jpg", std::process::id()));
        std::fs::copy(sample("moss.jpg"), &p).unwrap();
        let opts = DecoderSettings::default();
        let job = Job { id: 0, path: p.clone(), opts, cap: MAX_DECODED };
        let s = LookAhead::default();
        s.0.lock().unwrap().ready = Some(prepare(&job, || true).unwrap());
        replace_keeping_size_and_times(&p);
        let claimed = s.claim(&p, opts, MAX_DECODED).is_some();
        std::fs::remove_file(&p).unwrap();
        assert!(!claimed);
    }

    #[cfg(windows)]
    #[test]
    fn rapid_navigation_uses_only_the_last_target_and_does_not_block() {
        use crate::utils::{current_frame, Player};
        use std::sync::mpsc::channel;
        let (images, rx) = channel();
        let (messages, _msg) = channel();
        let mut player = Player::new(images, 12, messages, DecoderSettings::default());
        let a = sample("moss.jpg");
        let b = sample("test.png");
        player.plan_neighbour(&a);
        player.plan_neighbour(&b);
        let ready = || player.cache.ahead.0.lock().unwrap().ready.is_some();
        let start = std::time::Instant::now();
        while !ready() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ready());
        player.load(&b);
        assert!(player.ready_load);
        player.cache.insert(&a, 0, Arc::new(DynamicImage::new_rgb8(1, 1)));
        player.cache.insert(&b, 0, Arc::new(DynamicImage::new_rgb8(2, 2)));
        for i in 0..101 {
            player.load(if i % 2 == 0 { &a } else { &b });
        }
        let frames = rx.try_iter().filter_map(|f| current_frame(f, player.current_load()))
            .filter_map(|(frame, p)| if let Frame::Still(im) = frame { Some((im.width(),p)) } else { None })
            .collect::<Vec<_>>();
        assert_eq!(frames, vec![(1,Some(a))]);
    }

    #[test]
    fn rgb_large_picture_budget_considers_actual_bytes() {
        assert!(fits(5120, 5120, 3, MAX_DECODED));
        assert!(!fits(5120, 5120, 4, MAX_DECODED));
        assert!(!fits(6000, 6000, 3, MAX_DECODED));
        assert!(!fits(5120, 5120, 3, 5120 * 5120 * 3 - 1));
    }

    #[test]
    fn rollover_frees_real_bytes_and_preserves_current() {
        let mut c = Cache::new(30);
        c.byte_budget = 3 * MB;
        for f in ["a", "b", "c"] {
            c.insert(Path::new(f), 0, Arc::new(DynamicImage::new_rgba8(512, 512)));
            std::thread::sleep(Duration::from_millis(2));
        }
        let shown = Path::new("c");
        assert_eq!(c.spare_bytes(), 0);
        c.reserve_neighbour(shown, Path::new("a"));
        assert_eq!(c.data.len(), 3);
        c.reserve_neighbour(shown, Path::new("d"));
        assert_eq!(c.spare_bytes(), MB);
        assert!(c.get(shown, 0).is_some());
        assert!(c.get(Path::new("a"), 0).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn pending_handoff_preserves_the_original_arc_and_load_id() {
        use crate::utils::{Player, current_frame};
        let (tx, rx) = std::sync::mpsc::channel();
        let (msg, _) = std::sync::mpsc::channel();
        let opts = DecoderSettings::default();
        let mut player = Player::new(tx, 4, msg, opts);
        let p = sample("moss.jpg");
        let job = Job { id: 0, path: p.clone(), opts, cap: MAX_DECODED };
        let result = prepare(&job, || true).unwrap();
        let original = Arc::clone(&result.image);
        assert!(player.cache.ahead.0.lock().unwrap().begin(&job));
        player.load(&p);
        // load already returned, before the result existed in the slot.
        {
            let mut slot = player.cache.ahead.0.lock().unwrap();
            assert!(slot.live(0));
            slot.publish(0, Some(result));
            assert!(!slot.live(0) && slot.ready.is_none());
        }
        let load = player.current_load();
        let (image, path) = loop {
            let f = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            if let Some((Frame::Still(img), path)) = current_frame(f, load) {
                break (img, path);
            }
        };
        assert_eq!(path, Some(p));
        assert!(Arc::ptr_eq(&original, &image));
    }

    #[cfg(windows)]
    #[test]
    fn pending_must_match_generation_path_settings_and_budget() {
        let s = LookAhead::default();
        let p = sample("moss.jpg");
        let opts = DecoderSettings::default();
        let job = Job { id: 0, path: p.clone(), opts, cap: MAX_DECODED };
        assert!(s.0.lock().unwrap().begin(&job));
        assert!(s.claim(&sample("test.png"), opts, MAX_DECODED).is_none());
        assert!(!s.0.lock().unwrap().live(0));
        assert!(s.claim(&p, opts, MAX_DECODED).is_none());
        let job = Job { id: 2, ..job };
        assert!(s.0.lock().unwrap().begin(&job));
        let wrong = DecoderSettings { color_management: !opts.color_management, ..opts };
        assert!(s.claim(&p, wrong, MAX_DECODED).is_none());
        let job = Job { id: 3, ..job };
        assert!(s.0.lock().unwrap().begin(&job));
        let Some(Claim::Loading(pending)) = s.claim(&p, opts, MB) else { panic!() };
        s.0.lock().unwrap().publish(3, prepare(&job, || true));
        assert!(pending.receive(&p, opts).is_none());
    }
}
