// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::{
    animation::{Ease, Track},
    project::Project,
};
use image::Rgba;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(crate) struct Temp(pub(crate) PathBuf);
impl Temp {
    pub(crate) fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "OreoFX-参考-{}-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_micros()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn load(path: PathBuf) -> Res<Clip> {
    Clip::load(
        Input::select(vec![path], None, false)?,
        LoadOptions::default(),
        |_, _| true,
    )
}
fn near(x: f32, y: f32) {
    assert!((x - y).abs() < 0.0001, "{x} != {y}")
}
fn solid(size: [u32; 2], color: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(size[0], size[1], Rgba(color))
}

#[test]
fn alpha_weighted_pixels_are_measured_before_scaling() {
    let dir = Temp::new();
    let mut img = solid([8, 4], [0, 255, 0, 0]);
    img.put_pixel(0, 1, Rgba([255, 255, 255, 3]));
    img.put_pixel(2, 1, Rgba([100, 50, 0, 200]));
    img.put_pixel(5, 2, Rgba([100, 50, 0, 100]));
    let path = dir.path("球体57.png");
    img.save(&path).unwrap();
    let opts = LoadOptions {
        preview: 4,
        ..Default::default()
    };
    let clip = Clip::load(
        Input::select(vec![path], None, false).unwrap(),
        opts,
        |_, _| true,
    )
    .unwrap();
    let sample = clip.samples[0];
    assert_eq!(sample.source_number, 57);
    assert_eq!(clip.pixels[0].dimensions(), (4, 2));
    assert_eq!(sample.stats.bounds, Some([2, 1, 4, 2]));
    assert_eq!(sample.stats.mean_rgb, [100, 50, 0]);
    assert_eq!(clip.profile.gradient, [[100, 50, 0]; 5]);
    assert!(!sample.stats.clipped);
    let [cx, cy] = sample.stats.center.unwrap();
    near(cx, 3.5);
    near(cy, 1.5 + 1. / 3.);
    near(sample.stats.coverage, 300. / (8. * 4. * 255.));
    near(sample.stats.radius, 2.);
    let normalized = sample.stats.square(clip.profile.size);
    near(normalized.coverage, sample.stats.coverage * 0.5);
    near(normalized.center.unwrap()[1], (cy + 2.) / 8.);
    for pixel in clip.square(0, 16).unwrap().pixels().filter(|p| p[3] > 12) {
        assert!(pixel[1] < 80, "transparent green leaked into the edge");
    }
}

#[test]
fn empty_and_black_matte_images_do_not_contaminate_the_palette() {
    let dir = Temp::new();
    let path = dir.path("单像素.png");
    let mut img = solid([4, 4], [0, 0, 0, 255]);
    img.save(&path).unwrap();
    let opts = LoadOptions {
        matte: Some([0; 3]),
        ..Default::default()
    };
    let input = Input::select(vec![path.clone()], None, false).unwrap();
    let clip = Clip::load(input.clone(), opts, |_, _| true).unwrap();
    assert_eq!(clip.profile.peak_frame, None);
    assert_eq!(clip.samples[0].stats.center, None);
    assert_eq!(clip.samples[0].stats.bounds, None);
    img.put_pixel(3, 1, Rgba([0, 4, 2, 255]));
    img.save(&path).unwrap();
    let clip = Clip::load(input, opts, |_, _| true).unwrap();
    assert_eq!(clip.pixels[0].get_pixel(3, 1).0, [0, 255, 128, 4]);
    assert_eq!(clip.profile.gradient, [[0, 255, 128]; 5]);
    assert!(clip.samples[0].stats.clipped);
    let mut p = Project::default();
    p.stack.base.locked = true;
    assert!(
        Fit::default()
            .apply(&mut p, &clip, Timing::default(), Mode::Clip, &[])
            .err()
            .unwrap()
            .contains("解锁")
    );
}

#[test]
fn palette_dither_at_the_corners_does_not_create_a_full_canvas_silhouette() {
    let dir = Temp::new();
    let path = dir.path("近似底色.png");
    let mut img = RgbaImage::from_fn(8, 8, |x, y| {
        let k = ((x + y) % 2) as u8;
        Rgba([11 - k, 19 - k, 31 - k, 255])
    });
    img.put_pixel(3, 4, Rgba([124, 190, 233, 255]));
    img.save(&path).unwrap();
    let clip = load(path.clone()).unwrap();
    assert_eq!(clip.profile.corner_matte, Some([11, 19, 31]));
    let settings = LoadOptions {
        matte: clip.profile.corner_matte,
        ..Default::default()
    };
    let keyed = Clip::load(
        Input::select(vec![path], None, false).unwrap(),
        settings,
        |_, _| true,
    )
    .unwrap();
    assert_eq!(keyed.samples[0].stats.bounds, Some([3, 4, 1, 1]));
    assert!(!keyed.samples[0].stats.clipped);
}

#[test]
fn numbered_pngs_are_ordered_checked_and_exportable() {
    let dir = Temp::new();
    for i in [10, 9, 11] {
        solid([2, 3], [i, 22, 33, 255])
            .save(dir.path(&format!("爆炸_{i}.png")))
            .unwrap();
    }
    let clip = load(dir.0.clone()).unwrap();
    assert_eq!(clip.profile.frame_count, 3);
    assert_eq!(clip.samples[0].source_number, 9);
    assert_eq!(clip.samples[1].stats.mean_rgb, [10, 22, 33]);
    assert_eq!(clip.page(0, 2).unwrap()["next_start"], 2);
    assert_eq!(
        clip.page(2, 1).unwrap()["next_start"],
        serde_json::Value::Null
    );
    assert!(clip.page(3, 1).is_err() && clip.page(0, 513).is_err());
    clip.export(&dir.path("out.json")).unwrap();
    assert!(clip.export(&dir.path("out.json")).is_err());
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path("out.json")).unwrap()).unwrap();
    assert_eq!(json["frames"][2]["source_number"], 11);
    clip.export(&dir.path("out.csv")).unwrap();
    let csv = fs::read_to_string(dir.path("out.csv")).unwrap();
    assert_eq!(csv.lines().count(), 4);
    assert!(csv.lines().all(|r| r.split(',').count() == 24));
    solid([2, 3], [4; 4]).save(dir.path("无关1.png")).unwrap();
    assert!(load(dir.0.clone()).is_err());
    let peers = Input::select(vec![dir.path("爆炸_9.png")], None, true).unwrap();
    assert_eq!(peers.files.len(), 3);
    assert!(Clip::load(peers.clone(), LoadOptions::default(), |_, _| false).is_err());
    solid([3, 3], [4; 4]).save(dir.path("爆炸_11.png")).unwrap();
    assert!(Clip::load(peers.clone(), LoadOptions::default(), |_, _| true).is_err());
    assert!(
        Input::select(
            vec![peers.files[0].clone(), peers.files[2].clone()],
            None,
            false
        )
        .is_err()
    );
    assert!(Input::select(vec![peers.files[0].clone(); 2], None, false).is_err());
}

#[test]
fn apng_combines_subframes_disposal_poster_and_variable_delay() {
    let dir = Temp::new();
    let path = dir.path("动画.png");
    let mut enc = png::Encoder::new(fs::File::create(&path).unwrap(), 3, 2);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_animated(4, 0).unwrap();
    enc.set_sep_def_img(true).unwrap();
    let mut w = enc.write_header().unwrap();
    w.write_image_data(&[255; 24]).unwrap();
    w.set_frame_delay(1, 10).unwrap();
    w.write_image_data(solid([3, 2], [255, 0, 0, 255]).as_raw())
        .unwrap();
    w.set_frame_dimension(1, 1).unwrap();
    w.set_frame_position(1, 1).unwrap();
    w.set_frame_delay(1, 5).unwrap();
    w.set_dispose_op(png::DisposeOp::Previous).unwrap();
    w.set_blend_op(png::BlendOp::Over).unwrap();
    w.write_image_data(&[0, 0, 255, 128]).unwrap();
    w.set_frame_position(0, 0).unwrap();
    w.set_frame_delay(1, 20).unwrap();
    w.set_dispose_op(png::DisposeOp::Background).unwrap();
    w.write_image_data(&[0, 255, 0, 255]).unwrap();
    w.set_frame_position(2, 1).unwrap();
    w.write_image_data(&[10, 20, 30, 255]).unwrap();
    w.finish().unwrap();
    let clip = load(path.clone()).unwrap();
    assert_eq!(clip.profile.format, "APNG");
    assert_eq!(clip.samples.len(), 4);
    assert_eq!(clip.profile.duration_ms, 400.);
    assert_eq!(clip.pixels[0].get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(clip.pixels[1].get_pixel(1, 1).0, [127, 0, 128, 255]);
    assert_eq!(clip.pixels[2].get_pixel(1, 1).0, [255, 0, 0, 255]);
    assert_eq!(clip.pixels[3].get_pixel(0, 0).0, [0; 4]);
    let mut p = Project::default();
    p.fps = 20;
    p.first = 2;
    p.last = 10;
    let timing = Timing {
        sync: Sync::Time,
        offset: 0,
        looping: true,
    };
    assert_eq!(
        (2..=10)
            .map(|f| timing.index(&clip, &p, f))
            .collect::<Vec<_>>(),
        [0, 0, 1, 1, 1, 1, 2, 3, 0]
    );
    let mut bad = fs::read(&path).unwrap();
    bad.truncate(bad.len() - 8);
    fs::write(&path, bad).unwrap();
    assert!(load(path).is_err());
}

#[test]
fn gif_delay_and_index_mapping() {
    let dir = Temp::new();
    let path = dir.path("参考.gif");
    let mut encoder = image::codecs::gif::GifEncoder::new(fs::File::create(&path).unwrap());
    for (i, ms) in [50, 100, 150].into_iter().enumerate() {
        encoder
            .encode_frame(image::Frame::from_parts(
                solid([6, 4], [0, 255, 0, if i == 0 { 0 } else { 255 }]),
                0,
                0,
                image::Delay::from_numer_denom_ms(ms, 1),
            ))
            .unwrap();
    }
    drop(encoder);
    let c = load(path).unwrap();
    assert_eq!(c.profile.duration_ms, 300.);
    assert_eq!(c.profile.first_visible, Some(1));
    let mut p = Project::default();
    p.first = 3;
    p.last = 7;
    let mut timing = Timing::default();
    assert_eq!(timing.index(&c, &p, p.first), 0);
    assert_eq!(timing.index(&c, &p, p.last), 2);
    timing.sync = Sync::Index;
    timing.offset = -1;
    assert_eq!(timing.index(&c, &p, 3), 0);
    timing.looping = true;
    assert_eq!(timing.index(&c, &p, 3), 2);
    assert_eq!(timing.index(&c, &p, 7), 0);
}

#[test]
fn shp_crop_run_length_and_palette() {
    let dir = Temp::new();
    let path = dir.path("爆炸.shp");
    let mut pal = [0; 768];
    pal[3..9].copy_from_slice(&[63, 8, 0, 0, 44, 17]);
    fs::write(path.with_extension("pal"), pal).unwrap();
    let mut bytes = vec![0; 80];
    bytes[2..8].copy_from_slice(&[5, 0, 4, 0, 3, 0]);
    // A raw 3×1 frame, a 3×1 zero-run compressed frame, a blank frame.
    for (i, flags, start) in [(8, 1, 80u32), (32, 3, 83u32)] {
        bytes[i..i + 9].copy_from_slice(&[1, 0, 2, 0, 3, 0, 1, 0, flags]);
        bytes[i + 20..i + 24].copy_from_slice(&start.to_le_bytes());
    }
    bytes.extend_from_slice(&[1, 0, 2, 6, 0, 1, 0, 1, 2]);
    fs::write(&path, &bytes).unwrap();
    let clip = load(path.clone()).unwrap();
    assert_eq!(clip.profile.format, "SHP");
    assert_eq!(clip.pixels[0], clip.pixels[1]);
    assert_eq!(clip.samples[0].stats.bounds, Some([1, 2, 3, 1]));
    assert_eq!(clip.pixels[0].get_pixel(3, 2).0, [0, 176, 68, 255]);
    assert_eq!(clip.pixels[0].get_pixel(2, 2).0, [0; 4]);
    assert!(clip.samples[2].stats.bounds.is_none());
    let mut bad = bytes.clone();
    bad[87] = 99;
    fs::write(&path, &bad).unwrap();
    assert_eq!(
        load(path.clone()).unwrap().samples[1].stats.bounds,
        Some([1, 2, 1, 1])
    );
    bad[87] = 0;
    fs::write(&path, &bad).unwrap();
    assert!(load(path.clone()).is_err());
    let mut bad = bytes.clone();
    bad[28] = 0;
    fs::write(&path, bad).unwrap();
    assert!(load(path.clone()).is_err());
    for n in [0, 2, 8, 79, 80, 83, 88] {
        fs::write(&path, &bytes[..n]).unwrap();
        assert!(load(path.clone()).is_err());
    }
    fs::write(&path, &bytes).unwrap();
    pal[0] = 64;
    fs::write(path.with_extension("pal"), pal).unwrap();
    assert!(load(path).is_err());
}

fn matching_case() -> (Clip, Project, Vec<(usize, Stats)>) {
    let dir = Temp::new();
    let mut observations = Vec::new();
    for i in 0..8 {
        let mut img = solid([20, 20], [0; 4]);
        let w = if i == 3 { 8 } else { 4 };
        for x in 12 - w / 2..12 + w / 2 {
            for y in 8..12 {
                img.put_pixel(x, y, Rgba([100, 80, 60, 255]))
            }
        }
        img.save(dir.path(&format!("帧{i}.png"))).unwrap();
        observations.push((
            i,
            Stats {
                center: Some([0.5, 0.5]),
                radius: 0.1,
                ..Default::default()
            },
        ));
    }
    let mut p = Project::default();
    p.resize(8);
    p.first = 0;
    p.last = 7;
    p.zoom = 1.;
    p.pan = 0.;
    p.offset = 0.;
    p.curves.fill(Track::default());
    assert!(p.valid());
    (load(dir.0.clone()).unwrap(), p, observations)
}

#[test]
fn camera_alignment_compensates_for_the_scaled_centroid() {
    let (clip, mut p, mut observations) = matching_case();
    observations[3].1.center = Some([0.45, 0.6]);
    let fit = Fit::default();
    let report = fit
        .apply(
            &mut p,
            &clip,
            Timing::default(),
            Mode::Frame,
            &observations[3..=3],
        )
        .unwrap();
    assert_eq!(report.matched, 1);
    near(p.zoom, 2.);
    near(p.pan, 0.4);
    near(p.offset, -0.4);
    assert!(p.curves.iter().all(|t| t.frames().count() == 0));
    let mut p2 = p.clone();
    let fit = Fit {
        strength: 0.,
        ..Default::default()
    };
    fit.apply(
        &mut p2,
        &clip,
        Timing::default(),
        Mode::Frame,
        &observations[3..=3],
    )
    .unwrap();
    assert!(p2 == p);
}

#[test]
fn clip_fit_preserves_outside_keys_and_keeps_a_single_frame_flash() {
    let (clip, mut p, observations) = matching_case();
    p.first = 1;
    p.last = 6;
    p.curves[12].set(0, 100, Ease::Hold);
    p.curves[12].set(7, 100, Ease::Linear);
    let fit = Fit {
        intensity: true,
        colors: true,
        target: Target::Fire,
        keys: 5,
        ..Default::default()
    };
    let timing = Timing {
        sync: Sync::Index,
        offset: 1,
        looping: false,
    };
    let report = fit
        .apply(&mut p, &clip, timing, Mode::Clip, &observations[1..7])
        .unwrap();
    assert_eq!(report.matched, 6);
    assert_eq!(p.curves[12].ease(0), Ease::Hold);
    assert_eq!(p.curves[12].percent(7), 100);
    assert_eq!(p.curves[12].percent(3), 200);
    assert_eq!(p.curves[0].percent(3), 100);
    assert_eq!(p.curves[0].percent(4), 50);
    assert_eq!(p.flame, [100, 80, 60]);
    near(p.evaluated(3).pan, 0.2);
    near(p.evaluated(3).offset, 0.);
    assert!(p.valid());
    assert!(p.curves[12].frames().count() <= 7);
}

#[test]
fn failures_leave_the_original_project_untouched() {
    let (clip, mut p, obs) = matching_case();
    p.fx.vapor = true;
    let before = p.clone();
    let fit = Fit {
        colors: true,
        target: Target::Wave,
        ..Default::default()
    };
    assert!(
        fit.apply(&mut p, &clip, Timing::default(), Mode::Clip, &obs)
            .is_err()
    );
    assert!(p == before);
    let fit = Fit::default();
    assert!(
        fit.apply(
            &mut p,
            &clip,
            Timing::default(),
            Mode::Frame,
            &[(2, Stats::default())]
        )
        .is_err()
    );
    assert!(p == before);
}

#[test]
fn reversed_output_and_trimmed_base_use_different_source_clocks() {
    let (clip, mut p, observations) = matching_case();
    p.stack.backwards = true;
    p.stack.base.start = 1;
    p.stack.base.trim = 2;
    p.stack.base.reverse = true;
    p.curves[0].set(7, 77, Ease::Hold);
    let fit = Fit {
        intensity: true,
        target: Target::Fire,
        ..Default::default()
    };
    fit.apply(&mut p, &clip, Timing::default(), Mode::Clip, &observations)
        .unwrap();
    // The flash occurs at displayed F3. The reversed camera sees F4. Its
    // active base strip sees source F2 after delay, trim and local reversal.
    assert_eq!(p.curves[12].percent(4), 200);
    assert_eq!(p.curves[0].percent(2), 100);
    assert_eq!(p.curves[0].percent(7), 77);
    assert_eq!(p.curves[0].ease(7), Ease::Hold);
    assert!(p.valid());
}

#[test]
fn a_frozen_strip_averages_repeated_observations_into_one_key() {
    let (clip, mut p, _) = matching_case();
    p.stack.base.speed = 0.;
    p.stack.base.trim = 3;
    let fit = Fit {
        scale: false,
        center: false,
        intensity: true,
        target: Target::Fire,
        ..Default::default()
    };
    let report = fit
        .apply(&mut p, &clip, Timing::default(), Mode::Clip, &[])
        .unwrap();
    assert_eq!(report.keys, 1);
    assert_eq!(p.curves[0].percent(3), 100);
    assert!(p.valid());
}

#[test]
#[ignore = "Long sequence smoke test. Set OREOFX_REFERENCE to exercise a local asset."]
fn real_reference() {
    let local = Temp::new();
    let path = if let Some(path) = std::env::var_os("OREOFX_REFERENCE") {
        PathBuf::from(path)
    } else {
        for f in 0_i32..85 {
            let radius = 40 - (42 - f).abs();
            let frame = RgbaImage::from_fn(128, 128, |x, y| {
                let d = (x as i32 - 64).pow(2) + (y as i32 - 64).pow(2);
                Rgba(if radius > 0 && d <= radius.pow(2) {
                    [80, 142, 255, 180]
                } else {
                    [0; 4]
                })
            });
            frame.save(local.path(&format!("wave{f}.png"))).unwrap();
        }
        local.0.clone()
    };
    let clip = load(path.clone()).unwrap();
    if path == local.0 {
        assert_eq!(clip.profile.frame_count, 85);
        assert_eq!(clip.profile.peak_frame, Some(42));
    }
    println!("{}", serde_json::to_string(&clip.profile).unwrap());
    assert_eq!(clip.profile.frame_count, clip.pixels.len());
    assert!(clip.profile.peak_frame.is_some());
    if let Some(rgb) = clip.profile.corner_matte
        && clip.samples[0].stats.coverage > 0.999
    {
        let settings = LoadOptions {
            preview: 0,
            matte: Some(rgb),
            ..Default::default()
        };
        let keyed = Clip::load(
            Input::select(vec![path], None, false).unwrap(),
            settings,
            |_, _| true,
        )
        .unwrap();
        println!(
            "Matte removed  {}",
            serde_json::to_string(&keyed.profile).unwrap()
        );
        assert!(keyed.samples[0].stats.coverage <= clip.samples[0].stats.coverage);
    }
}
