// SPDX-License-Identifier: GPL-3.0-only
//! Keep game textures in straight-alpha sRGB. Filtering happens on linear,
//! premultiplied pixels. Temporal blending uses Forge fx_smooth_image.
use super::*;
use image::{Rgba, Rgba32FImage, RgbaImage, imageops};
use std::sync::LazyLock;

static LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let v = i as f32 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    })
});
fn srgb(v: f32) -> u8 {
    let x = v.clamp(0., 1.);
    let y = if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    };
    (255. * y).round() as u8
}

/// Extend visible RGB into the adjacent transparent texels without adding
/// opacity. The hardware spatial sampler filters straight-alpha pixels
/// before the fragment shader gets to multiply them by alpha.
fn dilate(img: &mut RgbaImage) {
    let (w, h) = img.dimensions();
    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x, y)[3] != 0 {
                continue;
            }
            let mut sum = [0u32; 3];
            let mut alpha = 0;
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let p = img.get_pixel(xx, yy);
                    let a = p[3] as u32;
                    for i in 0..3 {
                        sum[i] += a * p[i] as u32
                    }
                    alpha += a;
                }
            }
            let p = img.get_pixel_mut(x, y);
            for i in 0..3 {
                p[i] = if alpha == 0 {
                    0
                } else {
                    ((sum[i] + alpha / 2) / alpha) as u8
                }
            }
        }
    }
}
pub(super) fn resize(img: &RgbaImage, [x, y, w, h]: [u32; 4], [tw, th]: [u32; 2]) -> RgbaImage {
    let mut out = if w == tw && h == th {
        imageops::crop_imm(img, x, y, w, h).to_image()
    } else {
        let linear = &*LINEAR;
        let work = Rgba32FImage::from_fn(w, h, |i, j| {
            let p = img.get_pixel(x + i, y + j);
            let a = p[3] as f32 / 255.;
            Rgba([
                linear[p[0] as usize] * a,
                linear[p[1] as usize] * a,
                linear[p[2] as usize] * a,
                a,
            ])
        });
        let scaled = imageops::resize(&work, tw, th, imageops::FilterType::CatmullRom);
        RgbaImage::from_fn(tw, th, |i, j| {
            let q = scaled.get_pixel(i, j);
            let a = (255. * q[3]).round() as u8;
            if a == 0 {
                return Rgba([0; 4]);
            }
            Rgba([srgb(q[0] / q[3]), srgb(q[1] / q[3]), srgb(q[2] / q[3]), a])
        })
    };
    dilate(&mut out);
    out
}
pub(super) fn encode(img: &RgbaImage) -> Res<Vec<u8>> {
    let mut bytes = vec![];
    let mut enc = png::Encoder::new(&mut bytes, img.width(), img.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Balanced);
    let mut writer = enc.write_header().map_err(err)?;
    writer.write_image_data(img.as_raw()).map_err(err)?;
    writer.finish().map_err(err)?;
    Ok(bytes)
}
