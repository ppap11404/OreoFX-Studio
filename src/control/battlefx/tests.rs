// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use image::{Rgba, RgbaImage};
struct Temp {
    dir: PathBuf,
    h: Host,
}
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(storage::fresh_id("oreofx-atlas"));
        fs::create_dir(&dir).unwrap();
        let h = Host::new(&dir, false, None).unwrap();
        Self { dir, h }
    }
    fn sequence(&self, name: &str, first: u32, num: u32, rect: [u32; 2]) {
        let base = self.dir.join(name);
        fs::create_dir(&base).unwrap();
        for i in first..first + num {
            let image = RgbaImage::from_fn(rect[0], rect[1], |x, y| {
                if (3..10).contains(&x) && (7..15).contains(&y) {
                    Rgba([
                        (i % 255) as u8,
                        20,
                        170,
                        if i == first + 9 { 255 } else { 147 },
                    ])
                } else {
                    Rgba([255, 79, 255, 0])
                }
            });
            image.save(base.join(format!("Map_{i:04}.png"))).unwrap()
        }
    }
    fn run(&self, options: Value) -> Res<Value> {
        let plan = source::plan(&self.h, read(&options)?, &Project::default())?;
        bundle::bake(&self.h, self.h.0.root.join("Output"), plan, options)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if self.dir.parent() == Some(std::env::temp_dir().as_path())
            && self
                .dir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("oreofx-atlas-")
        {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

#[test]
fn synchronized_global_clock_and_subpixel_anchor() {
    let tmp = Temp::new();
    tmp.sequence("Head", 42, 73, [32, 24]);
    tmp.sequence("Shock", 46, 3, [40, 26]);
    storage::new_json(
        &tmp.dir.join("motion.json"),
        &json!({
            "space":"Head","rate":30,"impact":44,"origin":[16,17],"loop":[50,60],
            "columns":["frame","gain"],"rings":[[42,0],[43,1],[44,3],[45,0]]
        }),
    )
    .unwrap();
    let options = json!({"motion":"motion.json","layers":[{"directory":"Head","name":"Head","scale":0.5},
        {"directory":"Shock","name":"Shock","stage":"ground","anchor":[20,13]}],
        "effect":"Blast","binding":{"event":"detonate","name":"NUKE"},"keep":[90,91],"tiers":["high","low"]});
    let before = tmp.h.call("battlefx_plan", &options).unwrap().0;
    assert_eq!(before["clock"]["duration"], 110);
    assert_eq!(before["clock"]["first"], 42);
    assert_eq!(before["clock"]["last"], 114);
    assert_eq!(before["impact_tick"], 3.013698630136986);
    let out = tmp.run(options).unwrap();
    assert_eq!(out["verified"], true);
    assert_eq!(out["sources"][0]["peak_coverage"], 51);
    let root = tmp.dir.join("Output");
    let report: bundle::Report = storage::load(&root.join("Bake.json"), 8 << 20).unwrap();
    let high = &report.tiers["high"].layers[0];
    assert_eq!(high.crop, [1, 5, 11, 12]);
    assert_eq!(high.offset(), [-4.75, -3.]);
    assert_eq!(high.selected.len(), 73);
    assert!(high.pages.len() >= 3);
    let low = &report.tiers["low"].layers[0];
    assert_eq!(low.selected.len(), 40);
    for id in [42, 43, 44, 45, 46, 51, 90, 91, 114] {
        assert!(low.selected.contains(&id));
    }
    assert_eq!(low.offset(), high.offset());
    assert_eq!(low.size(7.), high.size(7.));
    let manifest = bundle::spec(&report, &report.tiers["high"]);
    assert_eq!(manifest["bindings"][0]["effect"], "Blast");
    let keys = manifest["effects"]["Blast"]["layers"].as_array().unwrap();
    assert_eq!(keys.last().unwrap()["start"], 4. / 73.);
    for (page, entry) in high.pages.iter().zip(keys) {
        let start = entry["start"].as_f64().unwrap();
        let span = entry["span"].as_f64().unwrap();
        let frames = page.ids.len() as f64;
        for ((&id, [u, t]), index) in page.ids.iter().zip(page.keys()).zip(0..) {
            assert!((start + span * u - (id - 42) as f64 / 73.).abs() < 2e-7);
            assert!((t * frames - index as f64).abs() < 1e-8);
        }
    }
    let at = high.pages[0].end;
    let (preview, image) = tmp
        .h
        .call(
            "battlefx_frame",
            &json!({"path":"Output","tier":"high","frame":at,"width":128}),
        )
        .unwrap();
    assert_eq!(preview["visible"], true);
    assert_eq!(preview["samples"][0]["source"][0], at);
    assert!(!image.unwrap().is_empty());
    let check = tmp
        .h
        .call(
            "battlefx_check",
            &json!({"path":"Output","verify_sources":true}),
        )
        .unwrap()
        .0;
    assert_eq!(check["sources_checked"], 76);
    let motion: Value = storage::load(&root.join("Motion.json"), 8192).unwrap();
    assert_eq!(motion["channels"]["gain"]["keys"][2][1], 3.);
}

#[test]
fn subframe_blend_is_alpha_aware_and_static_time_is_exact() {
    let tmp = Temp::new();
    tmp.sequence("Single", 100, 1, [32, 24]);
    let options = json!({"layers":[{"directory":"Single"}],"first":96,"last":103,"tiers":["low"]});
    tmp.run(options).unwrap();
    for (f, v) in [(99.99, false), (100., true), (100.9, true), (101., false)] {
        let preview = tmp
            .h
            .call(
                "battlefx_frame",
                &json!({"path":"Output","frame":f,"width":96}),
            )
            .unwrap()
            .0;
        assert_eq!(preview["visible"], v);
    }
    let mixed = RgbaImage::from_fn(2, 2, |x, _y| {
        if x == 0 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 255, 255, 0])
        }
    });
    let small = pixels::resize(&mixed, [0, 0, 2, 2], [1, 1]);
    let c = small.get_pixel(0, 0);
    assert_eq!([c[0], c[1], c[2]], [255, 0, 0]);
    assert!(c[3].abs_diff(128) <= 1);
    let full = pixels::resize(&mixed, [0, 0, 2, 2], [2, 2]);
    assert_eq!(full.get_pixel(1, 0).0, [255, 0, 0, 0]);
    let bw = RgbaImage::from_fn(2, 1, |x, _| {
        if x == 0 {
            Rgba([0, 0, 0, 255])
        } else {
            Rgba([255; 4])
        }
    });
    assert!(pixels::resize(&bw, [0, 0, 2, 1], [1, 1]).get_pixel(0, 0)[0].abs_diff(188) <= 1);
}

#[test]
fn tamper_evidence_and_read_only_access() {
    let tmp = Temp::new();
    tmp.sequence("A", 3, 5, [25, 28]);
    let opts = json!({"layers":[{"directory":"A","prefix":"Map_"}],"tiers":["low"]});
    tmp.run(opts.clone()).unwrap();
    let ro = Host::new(&tmp.dir, true, None).unwrap();
    assert!(ro.call("battlefx_plan", &opts).is_ok());
    assert!(ro.call("battlefx_bake", &json!({"path":"bad"})).is_err());
    assert!(!tmp.dir.join("bad").exists());
    assert!(
        tmp.h
            .call("battlefx_bake", &json!({"path":"Output"}))
            .is_err()
    );
    fs::write(tmp.dir.join("A/Map_0003.png"), b"edited").unwrap();
    assert!(ro.call("battlefx_check", &json!({"path":"Output"})).is_ok());
    assert!(
        ro.call(
            "battlefx_check",
            &json!({"path":"Output","verify_sources":true})
        )
        .is_err()
    );
    fs::write(tmp.dir.join("Output/low/B_Layer01_00.png"), b"truncated").unwrap();
    assert!(
        ro.call("battlefx_check", &json!({"path":"Output"}))
            .is_err()
    );
    assert!(
        ro.call("battlefx_frame", &json!({"path":"Output","frame":3}))
            .is_err()
    );
}

#[test]
fn reject_ambiguous_sources_and_unsafe_targets() {
    let tmp = Temp::new();
    tmp.sequence("A", 10, 4, [25, 28]);
    for bad in [
        json!({"layers":[{"directory":".."}]}),
        json!({"layers":[{"directory":"A","name":"B/../"}]}),
        json!({"layers":[{"directory":"A","anchor":[1]}]}),
        json!({"layers":[{"directory":"A","weight":0}]}),
        json!({"layers":[{"directory":"A","name":"Rain"},{"directory":"A","name":"rain"}]}),
        json!({"layers":[{"directory":"A"}],"first":15}),
        json!({"layers":[{"directory":"A"}],"keep":[15]}),
        json!({"tiers":["low","low"]}),
        json!({"budgets":{"high":{"pixels":25165825}}}),
        json!({"budgets":{"x":{"frames":3}}}),
        json!({"binding":{"event":"start"}}),
        json!({"binding":{"event":"signal","cell":[1,2]}}),
        json!({"binding":{"event":"detonate","replaceNative":true}}),
        json!({"binding":{"event":"animation"}}),
        json!({"effect":"unsafe/x"}),
        json!({"binding":{"event":"launch","unknown":true}}),
        json!({"layers":[{"directory":"A","stage":"ground"}],"binding":{"event":"animation","name":"NUKEANIM","replaceNative":true}}),
    ] {
        assert!(tmp.h.call("battlefx_plan", &bad).is_err(), "accepted {bad}")
    }
    fs::rename(
        tmp.dir.join("A/Map_0011.png"),
        tmp.dir.join("A/Map_0014.png"),
    )
    .unwrap();
    assert!(
        tmp.h
            .call("battlefx_plan", &json!({"layers":[{"directory":"A"}]}))
            .is_err()
    );
}

#[test]
fn sampled_motion_keeps_busy_interval_and_budget() {
    let tmp = Temp::new();
    tmp.sequence("A", 0, 200, [32, 24]);
    let p = source::plan(
        &tmp.h,
        read(&json!({"layers":[{"directory":"A"}]})).unwrap(),
        &Project::default(),
    )
    .unwrap();
    let mut s = atlas::analyze(&p.layers[0], |_| Ok(())).unwrap();
    s.cost = (0..200)
        .map(|i| i as f64 + 10. * (i as f64 - 60.).clamp(0., 39.))
        .collect();
    let budget = Budget {
        pixels: 4096,
        frames: 24,
        edge: 512,
        impact_frames: 0,
    };
    let quads = atlas::arrange(&p, &[s], budget).unwrap();
    let ids = &quads[0].selected;
    assert_eq!(ids.len(), 24);
    assert!(ids.iter().filter(|i| (60..100).contains(*i)).count() > 9);
    assert!(quads[0].pixels() <= 4096);
}

#[test]
fn impact_window_crosses_layers_and_alpha_onsets_are_protected() {
    let tmp = Temp::new();
    tmp.sequence("Head", 0, 21, [32, 24]);
    tmp.sequence("Late", 11, 49, [32, 24]);
    let blank = RgbaImage::new(32, 24);
    for i in (0..8).chain(17..21) {
        blank
            .save(tmp.dir.join(format!("Head/Map_{i:04}.png")))
            .unwrap();
    }
    let req = json!({"layers":[{"directory":"Head"},{"directory":"Late"}],
        "impact":10,"tiers":["high"],"budgets":{"high":{"frames":2,"impact_frames":5}}});
    tmp.run(req).unwrap();
    let r: bundle::Report = storage::load(&tmp.dir.join("Output/Bake.json"), 8 << 20).unwrap();
    let layers = &r.tiers["high"].layers;
    assert_eq!(
        layers[0].selected,
        [0, 7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 20]
    );
    assert_eq!(layers[1].selected, [11, 12, 13, 14, 20, 59]);
}

#[test]
fn adjacent_pages_have_one_active_layer_per_normalized_f32_boundary() {
    let tmp = Temp::new();
    tmp.sequence("Sheet", 0, 271, [32, 24]);
    tmp.run(json!({"layers":[{"directory":"Sheet"}],"tiers":["high"]}))
        .unwrap();
    let r: bundle::Report = storage::load(&tmp.dir.join("Output/Bake.json"), 8 << 20).unwrap();
    let t = &r.tiers["high"];
    let data = bundle::spec(&r, t);
    let layers = data["effects"][&r.effect]["layers"].as_array().unwrap();
    assert!(layers.len() >= 4);
    for next in layers.iter().skip(1) {
        let tick = next["start"].as_f64().unwrap() as f32;
        let visible = layers
            .iter()
            .filter(|l| {
                let x = (tick - l["start"].as_f64().unwrap() as f32)
                    / l["span"].as_f64().unwrap() as f32;
                (0.0..1.0).contains(&x)
            })
            .count();
        assert_eq!(visible, 1, "At normalized time {tick}");
    }
}
