//! Private GPU staging slot. Operations must run on the viewer's GL thread.
//! Identity is the immutable, already oriented and colour-corrected allocation.
//! A filename never authorizes displaying a texture.
use super::*;
use image::DynamicImage;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

const MIB: usize = 1024 * 1024;
const SLICE: usize = 4 * MIB;
const MAX_BYTES: usize = 128 * MIB;
const IDLE: Duration = Duration::from_millis(110);
const WAIT: Duration = Duration::from_secs(3);
const EXPIRE: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Options {
    pub filter: TexFilter,
    pub color: bool,
}

struct Target {
    path: PathBuf,
    load: usize,
    options: Options,
    started: Instant,
}
struct Upload {
    owner: Weak<DynamicImage>,
    format: TexFormat,
    tiles: Vec<GlowTile>,
    rows: u32,
    complete: bool,
}
#[derive(Default)]
pub(crate) struct Stage {
    target: Option<Target>,
    upload: Option<Upload>,
}

/// Conservative estimate including mipmaps and the common RGB8 to RGBA8 padding.
/// Skip conversion, transparency, very small images and thin pathological shapes.
fn eligible(img: &DynamicImage, budget: usize) -> Option<TexFormat> {
    let (w, h) = (img.width(), img.height());
    if w.min(h) < 128 || w.max(h) > 16384 {
        return None;
    }
    let n = w as u64 * h as u64;
    let format = match img.color() {
        image::ColorType::Rgb8 => TexFormat::Rgb8,
        image::ColorType::L8 => TexFormat::R8,
        _ => return None,
    };
    let cost = n * (if format == TexFormat::R8 { 1 } else { 4 });
    (cost >= MIB as u64 && cost + cost / 3 + MIB as u64 <= budget.min(MAX_BYTES) as u64)
        .then_some(format)
}
fn rows_per_slice(width: u32, format: TexFormat, remaining: u32) -> u32 {
    ((SLICE / (width.max(1) as usize * bytes_per_pixel(format))).max(1) as u32).min(remaining)
}
impl Target {
    fn matches(&self, load: usize, path: &Path, options: Options) -> bool {
        self.load.checked_add(1) == Some(load) && self.path == path && self.options == options
    }
}
impl Upload {
    fn owns(&self, img: &Arc<DynamicImage>) -> bool {
        self.owner.ptr_eq(&Arc::downgrade(img))
    }

    /// Allocate at most one tile and upload at most one strip in a pass.
    /// Apply the normal filtering exactly once, after its last row.
    fn strip(
        &mut self,
        gl: &glow::Context,
        r: &GlowRenderer,
        img: &DynamicImage,
        filter: TexFilter,
    ) -> bool {
        let cap = r.tile_size();
        let cols = img.width().div_ceil(cap);
        let count = cols * img.height().div_ceil(cap);
        if count > 16 || !r.texture_storage || self.complete {
            return false;
        }
        let (internal, fmt, ty) = gl_format(self.format);
        // SAFETY: called only by the active GL context. The source is an immutable
        // 8-bit image, and the region is checked against its original stride.
        unsafe {
            if gl.get_error() != glow::NO_ERROR {
                return false;
            }
            if self.rows == 0 {
                let index = self.tiles.len() as u32;
                if index >= count {
                    return false;
                }
                let x = index % cols * cap;
                let y = index / cols * cap;
                let width = cap.min(img.width() - x);
                let height = cap.min(img.height() - y);
                let Ok(texture) = gl.create_texture() else {
                    return false;
                };
                self.tiles.push(GlowTile {
                    x,
                    y,
                    texture: GlowTexture {
                        texture,
                        width,
                        height,
                        format: self.format,
                        fixed_mipmaps: Some(filter.mipmaps),
                        premultiplied: false,
                    },
                });
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                let levels = if filter.mipmaps {
                    32 - width.max(height).leading_zeros()
                } else {
                    1
                };
                gl.tex_storage_2d(
                    glow::TEXTURE_2D,
                    levels as i32,
                    internal,
                    width as i32,
                    height as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_S,
                    glow::CLAMP_TO_EDGE as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_T,
                    glow::CLAMP_TO_EDGE as i32,
                );
                if gl.get_error() != glow::NO_ERROR {
                    gl.bind_texture(glow::TEXTURE_2D, None);
                    return false;
                }
            }
            let Some(tile) = self.tiles.last() else {
                return false;
            };
            let tex = &tile.texture;
            let n = rows_per_slice(tex.width, self.format, tex.height - self.rows);
            let region = Region {
                row_length: img.width(),
                x: tile.x,
                y: tile.y + self.rows,
            };
            region.assert_inside(img.as_bytes(), tex.width, n, self.format);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex.texture));
            set_unpack_region(gl, Some(region));
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                self.rows as i32,
                tex.width as i32,
                n as i32,
                fmt,
                ty,
                glow::PixelUnpackData::Slice(Some(img.as_bytes())),
            );
            set_unpack_region(gl, None);
            self.rows += n;
            if self.rows == tex.height {
                apply_filter(gl, filter);
                self.rows = 0;
                self.complete = self.tiles.len() == count as usize;
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.get_error() == glow::NO_ERROR
        }
    }
}

impl Stage {
    pub(crate) fn clear(&mut self, gl: &glow::Context, r: &GlowRenderer) {
        self.target = None;
        if let Some(u) = self.upload.take() {
            r.delete_tiles(gl, u.tiles);
        }
    }
    pub(crate) fn plan(
        &mut self,
        gl: &glow::Context,
        r: &GlowRenderer,
        path: PathBuf,
        load: usize,
        options: Options,
    ) {
        self.clear(gl, r);
        if cfg!(windows) && r.texture_storage {
            self.target = Some(Target {
                path,
                load,
                options,
                started: Instant::now(),
            });
        }
    }
    pub(crate) fn take(
        &mut self,
        img: &Arc<DynamicImage>,
        load: usize,
        path: &Path,
        options: Options,
    ) -> Option<Vec<GlowTile>> {
        if !self.target.as_ref()?.matches(load, path, options) {
            return None;
        }
        let prepared = self.upload.as_ref()?;
        if !prepared.complete || !prepared.owns(img) {
            return None;
        }
        self.target = None;
        self.upload.take().map(|u| u.tiles)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step(
        &mut self,
        gl: &glow::Context,
        r: &GlowRenderer,
        ctx: &egui::Context,
        load: usize,
        options: Options,
        budget: usize,
        find: impl FnOnce(&Path) -> Option<Arc<DynamicImage>>,
    ) {
        let Some(t) = self.target.as_ref() else {
            return;
        };
        let age = t.started.elapsed();
        if t.load != load || t.options != options || age >= EXPIRE || budget < MIB {
            self.clear(gl, r);
            return;
        }
        if self.upload.as_ref().is_some_and(|u| u.complete) {
            if self
                .upload
                .as_ref()
                .is_some_and(|u| u.owner.strong_count() == 0)
            {
                self.clear(gl, r);
            } else {
                ctx.request_repaint_after(EXPIRE - age);
            }
            return;
        }
        if age >= WAIT {
            self.clear(gl, r);
            return;
        }
        if age < IDLE {
            ctx.request_repaint_after(IDLE - age);
            return;
        }
        if ctx.input(|i| {
            !i.events.is_empty()
                || i.pointer.any_down()
                || !i.focused
                || i.viewport().minimized == Some(true)
        }) {
            ctx.request_repaint_after(IDLE);
            return;
        }
        let Some(img) = find(&t.path) else {
            if self.upload.is_some() {
                self.clear(gl, r);
            } else if age < Duration::from_millis(1100) {
                ctx.request_repaint_after(Duration::from_millis(65));
            } else {
                self.clear(gl, r);
            }
            return;
        };
        let Some(format) = eligible(&img, budget) else {
            self.clear(gl, r);
            return;
        };
        let u = self.upload.get_or_insert_with(|| Upload {
            owner: Arc::downgrade(&img),
            format,
            tiles: Vec::new(),
            rows: 0,
            complete: false,
        });
        if !u.owns(&img) || !u.strip(gl, r, &img, options.filter) {
            self.clear(gl, r);
        } else if u.complete {
            ctx.request_repaint_after(EXPIRE - age);
        } else {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options() -> Options {
        Options {
            filter: TexFilter {
                linear_min: true,
                linear_mag: true,
                mipmaps: true,
            },
            color: true,
        }
    }
    fn rgb() -> Arc<DynamicImage> {
        Arc::new(DynamicImage::new_rgb8(768, 512))
    }
    fn setup(img: &Arc<DynamicImage>, complete: bool) -> Stage {
        Stage {
            target: Some(Target {
                path: "next.jpg".into(),
                load: 17,
                options: options(),
                started: Instant::now(),
            }),
            upload: Some(Upload {
                owner: Arc::downgrade(img),
                format: TexFormat::Rgb8,
                tiles: vec![],
                rows: 0,
                complete,
            }),
        }
    }
    #[test]
    fn complete_upload_can_only_be_used_once() {
        let i = rgb();
        let mut s = setup(&i, true);
        assert!(s.take(&i, 18, Path::new("next.jpg"), options()).is_some());
        assert!(s.take(&i, 18, Path::new("next.jpg"), options()).is_none());
    }
    /// 真的換一次圖，先上傳好的貼圖要用得上
    #[test]
    fn upload_staged_for_the_next_image_fits_the_load_that_shows_it() {
        let (images, _frames) = std::sync::mpsc::channel();
        let (messages, _messages) = std::sync::mpsc::channel();
        let mut player = crate::utils::Player::new(images, 4, messages, Default::default());
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("res/tests/test.png");
        player.load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("res/tests/moss.jpg"));
        let target = Target {
            path: p.clone(),
            load: player.current_load(),
            options: options(),
            started: Instant::now(),
        };
        player.load(&p);
        assert!(target.matches(player.current_load(), &p, options()));
    }
    #[test]
    fn rejects_incomplete_stale_and_replaced_pixels() {
        let i = rgb();
        let p = Path::new("next.jpg");
        let opt = options();
        assert!(setup(&i, false).take(&i, 18, p, opt).is_none());
        assert!(setup(&i, true).take(&rgb(), 18, p, opt).is_none());
        assert!(setup(&i, true).take(&i, 19, p, opt).is_none());
        assert!(
            setup(&i, true)
                .take(&i, 18, Path::new("other.png"), opt)
                .is_none()
        );
        let mut other = opt;
        other.color = false;
        assert!(setup(&i, true).take(&i, 18, p, other).is_none());
        other = opt;
        other.filter.mipmaps = false;
        assert!(setup(&i, true).take(&i, 18, p, other).is_none());
    }
    #[test]
    fn no_extra_pixel_cache_or_reuse_after_edit() {
        let mut i = rgb();
        let mut s = setup(&i, true);
        assert_eq!(Arc::strong_count(&i), 1);
        Arc::make_mut(&mut i).as_mut_rgb8().unwrap().as_mut()[0] = 123;
        assert!(s.take(&i, 18, Path::new("next.jpg"), options()).is_none());
    }
    #[test]
    fn skip_transparency_conversion_and_memory_pressure() {
        assert!(eligible(&rgb(), MAX_BYTES).is_some());
        assert!(eligible(&rgb(), MIB).is_none());
        assert!(eligible(&DynamicImage::new_rgba8(800, 800), MAX_BYTES).is_none());
        assert!(eligible(&DynamicImage::new_rgb16(800, 800), MAX_BYTES).is_none());
        assert!(eligible(&DynamicImage::new_luma8(32, 32), MAX_BYTES).is_none());
    }
    #[test]
    fn odd_sizes_and_tile_edges_cover_every_row() {
        for w in [1, 79, 4016, 4095, 4096] {
            for f in [TexFormat::R8, TexFormat::Rgb8] {
                let mut y = 0;
                while y < 4095 {
                    let n = rows_per_slice(w, f, 4095 - y);
                    assert!(n > 0 && n as usize * w as usize * bytes_per_pixel(f) <= SLICE);
                    y += n;
                }
                assert_eq!(y, 4095);
            }
        }
    }
}
