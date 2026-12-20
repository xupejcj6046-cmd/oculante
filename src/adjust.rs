//! 簡單編輯用的新運算：色溫、暗角、拉直、一鍵濾鏡、銳利度。
//!
//! 官方沒有的才放這裡，`ImageOperation` 只多幾個變體，實際算法都在這個檔，
//! 跟官方合併時衝突少。能用官方現成運算的（對比、飽和度、去飽和、3×3 濾鏡…）
//! 就直接組合官方的。

use image::Pixel;
use nalgebra::Vector4;
use rayon::{iter::IndexedParallelIterator, iter::ParallelIterator, slice::ParallelSliceMut};
use serde::{Deserialize, Serialize};

use crate::image_editing::ImageOperation;
use crate::paint::{Pixels, channels};

// ===== 色溫 =====

/// 色溫：正的偏暖（紅多藍少），負的偏冷。-100 到 100。
pub fn temperature(p: &mut Vector4<f32>, amount: i32) {
    let k = amount.clamp(-100, 100) as f32 / 100.;
    p[0] *= 1. + 0.18 * k;
    p[1] *= 1. + 0.04 * k;
    p[2] *= 1. - 0.18 * k;
}

// ===== 暗角 =====

/// 暗角：正的四周變暗，負的四周變亮。-100 到 100。中間一圈不動，越往角落越明顯。
pub fn vignette<P: Pixel<Subpixel = u8>>(img: &mut Pixels<P>, amount: i32) {
    let k = amount.clamp(-100, 100) as f32 / 100.;
    if k == 0. {
        return;
    }
    let n = channels::<P>();
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return;
    }
    let (cx, cy) = (w as f32 / 2., h as f32 / 2.);
    img.par_chunks_mut(w * n).enumerate().for_each(|(y, row)| {
        let dy = (y as f32 + 0.5 - cy) / cy;
        for (x, px) in row.chunks_mut(n).enumerate() {
            let dx = (x as f32 + 0.5 - cx) / cx;
            let f = vignette_factor(dx, dy, k);
            for c in px.iter_mut().take(3) {
                let v = *c as f32 / 255.;
                let out = if k > 0. { v * f } else { v + (1. - v) * f };
                *c = (out * 255.).round().clamp(0., 255.) as u8;
            }
        }
    });
}

/// 暗角在 (dx, dy) 的強度，座標以中心為 0、邊為 ±1。變暗時回傳要乘的倍數（1 是不變），
/// 變亮時回傳往白色拉多少（0 是不變）。
pub fn vignette_factor(dx: f32, dy: f32, k: f32) -> f32 {
    // 角落是 1，中間是 0
    let d = ((dx * dx + dy * dy) / 2.).sqrt();
    let t = ((d - 0.3) / 0.7).clamp(0., 1.);
    let edge = t * t * (3. - 2. * t);
    if k > 0. {
        1. - 0.85 * k * edge
    } else {
        0.6 * -k * edge
    }
}

// ===== 拉直 =====

/// 拉直的角度存成百分之一度，順時針為正
pub const STRAIGHTEN_SCALE: f32 = 100.;
/// 最多轉幾度
pub const STRAIGHTEN_MAX: f32 = 45.;

/// 轉 `degrees` 度、裁掉黑角後的大小：跟原圖同比例、整個在轉過的圖裡面最大的那個框
pub fn straighten_size(dims: (u32, u32), degrees: f32) -> (u32, u32) {
    if degrees == 0. || dims.0 == 0 || dims.1 == 0 {
        return dims;
    }
    let (w, h) = (dims.0 as f64, dims.1 as f64);
    let t = (degrees as f64).to_radians();
    let (c, s) = (t.cos().abs(), t.sin().abs());
    let k = (w / (w * c + h * s)).min(h / (w * s + h * c));
    (
        ((w * k).floor() as u32).clamp(1, dims.0),
        ((h * k).floor() as u32).clamp(1, dims.1),
    )
}

/// 圖上一點拉直後在哪裡（座標以像素邊為整數），給標註跟著走
pub fn straighten_transform(dims: (u32, u32), degrees: f32) -> tiny_skia::Transform {
    let out = straighten_size(dims, degrees);
    tiny_skia::Transform::from_translate(-(dims.0 as f32) / 2., -(dims.1 as f32) / 2.)
        .post_rotate(degrees)
        .post_translate(out.0 as f32 / 2., out.1 as f32 / 2.)
}

/// 把圖順時針轉 `degrees` 度，裁到沒有黑角
pub fn straighten<P>(img: &mut image::ImageBuffer<P, Vec<P::Subpixel>>, degrees: f32)
where
    P: Pixel + Send + Sync + 'static,
    P::Subpixel: imageproc::definitions::Clamp<f32> + Into<f32> + Send + Sync,
{
    use imageproc::geometric_transformations::{Border, Interpolation, Projection, warp_into};
    if degrees == 0. {
        return;
    }
    let dims = img.dimensions();
    let out_size = straighten_size(dims, degrees);
    // imageproc 的座標是像素中心為整數
    let center_in = ((dims.0 as f32 - 1.) / 2., (dims.1 as f32 - 1.) / 2.);
    let center_out = ((out_size.0 as f32 - 1.) / 2., (out_size.1 as f32 - 1.) / 2.);
    let projection = Projection::translate(-center_in.0, -center_in.1)
        .and_then(Projection::rotate(degrees.to_radians()))
        .and_then(Projection::translate(center_out.0, center_out.1));
    let mut out = image::ImageBuffer::<P, Vec<P::Subpixel>>::new(out_size.0, out_size.1);
    warp_into(
        img,
        projection,
        Interpolation::Bicubic,
        Border::Replicate,
        &mut out,
    );
    *img = out;
}

// ===== 銳利度 =====

/// 銳利度 0 到 100 換成官方 3×3 濾鏡：100 就是官方的「銳利化」
pub fn sharpen_kernel(amount: i32) -> [i32; 9] {
    let k = amount.clamp(0, 100);
    [0, -k, 0, -k, 100 + 4 * k, -k, 0, -k, 0]
}

/// 3×3 濾鏡是不是簡單面板的銳利度，是的話回傳多少
pub fn sharpen_amount(kernel: &[i32; 9]) -> Option<i32> {
    let k = -kernel[1];
    (k > 0 && *kernel == sharpen_kernel(k)).then_some(k)
}

// ===== 一鍵濾鏡 =====

/// 一鍵濾鏡，名字跟阿梓相簿一樣。每種都是調整運算的組合，套上後亮度、對比等滑桿還能再調。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Look {
    Vivid,
    Soft,
    Mono,
    Vintage,
    Cool,
    Warm,
    Film,
    Punch,
}

impl Look {
    pub const ALL: [Look; 8] = [
        Look::Vivid,
        Look::Soft,
        Look::Mono,
        Look::Vintage,
        Look::Cool,
        Look::Warm,
        Look::Film,
        Look::Punch,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Look::Vivid => "鮮豔",
            Look::Soft => "柔和",
            Look::Mono => "黑白",
            Look::Vintage => "復古",
            Look::Cool => "冷色",
            Look::Warm => "暖色",
            Look::Film => "底片",
            Look::Punch => "高對比",
        }
    }

    /// 由哪些調整組成，照順序做
    pub fn ops(self) -> Vec<ImageOperation> {
        use ImageOperation::{Add, Brightness, Contrast, Desaturate, HSV, Noise, Temperature};
        match self {
            Look::Vivid => vec![HSV((0, 140, 100)), Contrast(18)],
            Look::Soft => vec![Contrast(-30), Brightness(12), HSV((0, 85, 100))],
            Look::Mono => vec![Desaturate(100), Contrast(12)],
            Look::Vintage => vec![
                Temperature(40),
                HSV((0, 70, 100)),
                Contrast(-18),
                Add([20, 12, 0]),
            ],
            Look::Cool => vec![Temperature(-45), HSV((0, 105, 100))],
            Look::Warm => vec![Temperature(45), HSV((0, 105, 100))],
            Look::Film => vec![
                Contrast(-12),
                HSV((0, 82, 100)),
                Add([12, 12, 16]),
                Temperature(10),
                Noise {
                    amt: 8,
                    mono: true,
                    seed: 1,
                },
            ],
            Look::Punch => vec![Contrast(50), HSV((0, 112, 100))],
        }
    }
}

/// 把一鍵濾鏡拆成它的調整，其他運算照舊。像素運算跑之前用。
pub fn expand_looks(ops: &[ImageOperation]) -> Vec<ImageOperation> {
    ops.iter()
        .flat_map(|op| match op {
            ImageOperation::Look(look) => look.ops(),
            other => vec![other.clone()],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgb, RgbImage, Rgba, RgbaImage};

    fn run_pixels(img: &DynamicImage, ops: Vec<ImageOperation>) -> DynamicImage {
        let mut out = img.clone();
        crate::image_editing::process_pixels(&mut out, &ops).unwrap();
        out
    }

    fn gray(v: u8) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(4, 4, Rgb([v, v, v])))
    }

    /// 色溫：正的紅比藍多，負的藍比紅多，0 不變
    #[test]
    fn temperature_warms_and_cools() {
        let img = gray(128);
        let warm = run_pixels(&img, vec![ImageOperation::Temperature(60)]).to_rgb8();
        let p = warm.get_pixel(0, 0);
        assert!(p[0] > 140 && p[2] < 116, "{p:?}");
        let cool = run_pixels(&img, vec![ImageOperation::Temperature(-60)]).to_rgb8();
        let p = cool.get_pixel(0, 0);
        assert!(p[2] > 140 && p[0] < 116, "{p:?}");
        let none = run_pixels(&img, vec![ImageOperation::Temperature(0)]);
        assert_eq!(none, img);
    }

    /// 暗角：角落變暗、中間不動；負的角落變亮；透明度不動
    #[test]
    fn vignette_darkens_the_corners_only() {
        let mut img = RgbaImage::from_pixel(101, 81, Rgba([200, 200, 200, 128]));
        vignette(&mut img, 80);
        assert_eq!(img.get_pixel(50, 40), &Rgba([200, 200, 200, 128]));
        let corner = img.get_pixel(0, 0);
        assert!(corner[0] < 100, "{corner:?}");
        assert_eq!(corner[3], 128);
        // 從中間往角落越來越暗
        let mid = img.get_pixel(25, 20)[0];
        assert!(mid <= 200 && mid > corner[0]);

        let mut light = RgbaImage::from_pixel(101, 81, Rgba([100, 100, 100, 255]));
        vignette(&mut light, -80);
        assert_eq!(light.get_pixel(50, 40)[0], 100);
        // 角落往白色拉了快一半，中間一圈不動
        let lit = light.get_pixel(100, 80)[0];
        assert!(lit > 160, "{lit}");
        assert!(lit > light.get_pixel(75, 60)[0]);
    }

    /// 拉直後的大小：0 度不變，有角度就變小、比例跟原圖一樣
    #[test]
    fn straighten_size_keeps_the_proportions() {
        assert_eq!(straighten_size((400, 300), 0.), (400, 300));
        let (w, h) = straighten_size((400, 300), 7.9);
        assert!(w < 400 && h < 300);
        assert!(((w as f32 / h as f32) - 4. / 3.).abs() < 0.02, "{w}x{h}");
        // 正負角度一樣大
        assert_eq!(straighten_size((400, 300), -7.9), (w, h));
    }

    /// 歪了 7.9 度的地平線，拉直 7.9 度後變水平，而且四個角沒有黑角
    #[test]
    fn a_tilted_horizon_becomes_level_without_black_corners() {
        let (w, h) = (400u32, 300u32);
        let tilt = -7.9f32;
        // 白底，地平線以下是藍色；地平線往右上斜 7.9 度（逆時針）
        let slope = tilt.to_radians().tan();
        let img = RgbImage::from_fn(w, h, |x, y| {
            let horizon = h as f32 / 2. + (x as f32 + 0.5 - w as f32 / 2.) * slope;
            if y as f32 + 0.5 > horizon {
                Rgb([0, 0, 255])
            } else {
                Rgb([255, 255, 255])
            }
        });
        let mut out = img.clone();
        straighten(&mut out, -tilt);
        let (ow, oh) = out.dimensions();
        // 每一行從上往下找到藍色開始的地方，應該都差不多高
        let edges: Vec<u32> = (0..ow)
            .step_by(10)
            .map(|x| {
                (0..oh)
                    .find(|&y| out.get_pixel(x, y)[0] < 128)
                    .unwrap_or(oh)
            })
            .collect();
        let (min, max) = (edges.iter().min().unwrap(), edges.iter().max().unwrap());
        assert!(max - min <= 2, "地平線還是斜的：{edges:?}");
        // 沒有黑角：四個角落都是白或藍，不是黑
        for (x, y) in [(0, 0), (ow - 1, 0), (0, oh - 1), (ow - 1, oh - 1)] {
            let p = out.get_pixel(x, y);
            assert!(p[0] > 200 || p[2] > 200, "({x}, {y}) 是 {p:?}");
        }
    }

    /// 16 位元、浮點的圖也能拉直，大小跟 8 位元一樣（標註和存檔大小照這個算）
    #[test]
    fn every_color_type_can_be_straightened() {
        use crate::image_editing::ImageOperation;
        let op = ImageOperation::Straighten(790);
        for img in [
            DynamicImage::ImageRgb16(image::ImageBuffer::new(400, 300)),
            DynamicImage::ImageLuma8(image::ImageBuffer::new(400, 300)),
            DynamicImage::ImageRgba32F(image::ImageBuffer::new(400, 300)),
        ] {
            use image::GenericImageView;
            let mut img = img;
            let color = img.color();
            op.process_image(&mut img).unwrap();
            assert_eq!(img.dimensions(), straighten_size((400, 300), 7.9));
            assert_eq!(img.color(), color);
        }
    }

    /// 標註跟著拉直走：原圖一點拉直後的位置，跟像素實際移到的地方一樣
    #[test]
    fn annotations_follow_the_straightening() {
        let dims = (200u32, 100u32);
        // 一個紅點在 (150, 30)
        let mut img = RgbImage::from_pixel(dims.0, dims.1, Rgb([0, 0, 0]));
        for y in 28..33 {
            for x in 148..153 {
                img.put_pixel(x, y, Rgb([255, 0, 0]));
            }
        }
        let degrees = 10.;
        let mut out = img.clone();
        straighten(&mut out, degrees);
        let mut p = tiny_skia::Point::from_xy(150.5, 30.5);
        straighten_transform(dims, degrees).map_point(&mut p);
        let (x, y) = (p.x.floor() as u32, p.y.floor() as u32);
        assert!(out.get_pixel(x, y)[0] > 200, "({x}, {y})");
    }

    /// 銳利度 100 就是官方的銳利化；認得出簡單面板的，不認別的 3×3
    #[test]
    fn sharpen_matches_the_official_kernel() {
        assert_eq!(sharpen_kernel(100), [0, -100, 0, -100, 500, -100, 0, -100, 0]);
        assert_eq!(sharpen_amount(&sharpen_kernel(35)), Some(35));
        assert_eq!(sharpen_amount(&[6, 12, 6, 12, 25, 12, 6, 12, 6]), None);
        assert_eq!(sharpen_amount(&[0, 0, 0, 0, 100, 0, 0, 0, 0]), None);
    }

    /// 每種濾鏡都會改變彩色的圖，黑白真的沒有顏色，冷暖方向對
    #[test]
    fn every_look_changes_the_image() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(16, 16, |x, y| {
            Rgb([(x * 16) as u8, (y * 16) as u8, 120])
        }));
        for look in Look::ALL {
            let out = run_pixels(&img, vec![ImageOperation::Look(look)]);
            assert_ne!(out, img, "{} 沒有改變", look.name());
            // 跟拆開來一個一個做一樣
            assert_eq!(out, run_pixels(&img, look.ops()), "{}", look.name());
        }
        let mono = run_pixels(&img, vec![ImageOperation::Look(Look::Mono)]).to_rgb8();
        assert!(mono.pixels().all(|p| p[0] == p[1] && p[1] == p[2]));
        let g = gray(128);
        let warm = run_pixels(&g, vec![ImageOperation::Look(Look::Warm)]).to_rgb8();
        let cool = run_pixels(&g, vec![ImageOperation::Look(Look::Cool)]).to_rgb8();
        assert!(warm.get_pixel(0, 0)[0] > cool.get_pixel(0, 0)[0]);
        assert!(warm.get_pixel(0, 0)[2] < cool.get_pixel(0, 0)[2]);
        // 名字不重複
        let mut names: Vec<_> = Look::ALL.iter().map(|l| l.name()).collect();
        names.dedup();
        assert_eq!(names.len(), 8);
    }

    /// 濾鏡後面的滑桿照樣有作用：套黑白後再調亮度，比只套黑白亮
    #[test]
    fn sliders_still_work_after_a_look() {
        let img = gray(100);
        let mono = run_pixels(&img, vec![ImageOperation::Look(Look::Mono)]).to_rgb8();
        let brighter = run_pixels(
            &img,
            vec![ImageOperation::Look(Look::Mono), ImageOperation::Brightness(30)],
        )
        .to_rgb8();
        assert!(brighter.get_pixel(0, 0)[0] > mono.get_pixel(0, 0)[0]);
    }
}
