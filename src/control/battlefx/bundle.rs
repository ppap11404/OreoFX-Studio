// SPDX-License-Identifier: GPL-3.0-only
//! Emit fully independent Forge projects. Nothing writes to an existing mod.
use super::{
    atlas::{self, Analysis, Layout},
    source::hash_bytes,
    *,
};
use image::{GenericImage, RgbaImage};
use std::io::Write;

pub(super) const REPORT: &str = "Bake.json";
pub(super) const SHADER: &str = "Baked.fx.wgsl";
pub(super) const PLUGIN: &str = "Plugins/BakedFX";
const PROGRAM: &str = "// Straight-alpha sRGB. Adjacent frames are blended in premultiplied form.\nfn shade(f: Fx) -> vec4f {\n    let v = fx_smooth_image(f, f.uv);\n    return vec4f(v.rgb, v.a * f.strength);\n}\n";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct FileInfo {
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Tier {
    pub budget: Budget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<detail::Spec>,
    pub pixels: u32,
    pub layers: Vec<Layout>,
    pub files: BTreeMap<String, FileInfo>,
}
#[derive(Serialize, Deserialize, Debug)]
pub(super) struct Report {
    pub schema: String,
    pub version: String,
    pub clock: Clock,
    pub radius: f64,
    pub effect: String,
    pub binding: Value,
    pub sources: Vec<Value>,
    pub warnings: Vec<String>,
    pub tiers: BTreeMap<String, Tier>,
    pub render_audit: Value,
    pub source_files: BTreeMap<String, FileInfo>,
}
impl Tier {
    pub fn summary(&self) -> Value {
        let clips: Vec<_> = self
            .layers
            .iter()
            .map(|l| {
                json!({"name":l.name,"crop":l.crop,"tile":l.tile,"frames":l.selected.len(),
            "pages":l.pages.len(),"pixels":l.pixels(),"offset":l.offset()})
            })
            .collect();
        let mut result = json!({"layers":clips,"pixels":self.pixels,"rgba_bytes":self.pixels*4,
            "encoded_bytes":self.files.values().map(|f|f.bytes).sum::<u64>(),
            "pages":self.layers.iter().map(|l|l.pages.len()).sum::<usize>(),
            "spare_pixels":self.budget.pixels-self.pixels});
        if let Some(spec) = &self.detail {
            let (pages, pixels) = detail::totals(self);
            let tiles = self
                .layers
                .iter()
                .filter_map(|l| {
                    let d = l.pages[0].detail.as_ref()?;
                    let unique = l
                        .pages
                        .iter()
                        .filter_map(|p| p.detail.as_ref())
                        .flat_map(|a| a.ids.iter().copied())
                        .collect::<BTreeSet<_>>();
                    Some(json!({"layer":l.name,"tile":d.tile,
                        "source_frames":unique.len(),"source_range":[unique.first(),unique.last()],
                "samples":1+(l.selected.len()-1)*d.rate as usize}))
                })
                .collect::<Vec<_>>();
            let png_bytes = self
                .files
                .iter()
                .filter(|(k, _)| k.ends_with(".png"))
                .map(|(_, f)| f.bytes)
                .sum::<u64>();
            result["detail"] = json!({"budget":spec,"pages":pages,"pixels":pixels,"tiles":tiles,
                "all_png_bytes":png_bytes,"spare_png_bytes":(120u64<<20)-png_bytes});
        }
        result
    }
}

pub(super) fn spec(report: &Report, tier: &Tier) -> Value {
    let mut materials = json!({});
    let mut layers = vec![];
    let clock = &report.clock;
    for (order, l) in tier.layers.iter().enumerate() {
        for p in &l.pages {
            materials[&p.material] = json!({"shader":SHADER,"stage":l.stage,"pass":l.pass,"texture":p.texture,"frames":p.ids.len(),"atlas":p.grid});
            if let Some(d) = &p.detail {
                materials[&p.material]["detail"] = d.material();
            }
            let start = clock.position(p.ids[0]);
            // The runtime tests (tick-start)/span < 1 in f32. Derive the
            // duration from those exact f32 endpoints, so the shared frame
            // belongs to the new page only, including on exact integer ticks.
            let span = clock.position(p.end) as f32 - start as f32;
            layers.push(json!({"material":p.material,"curve":"linear","start":start,"span":span,"order":order,"sensitivity":l.sensitivity,
                "size":l.size(report.radius),"offset":l.offset(),"tracks":{"frame":p.keys()}}));
        }
    }
    json!({"schema":"oreo.fx/1","materials":materials,
        "effects":{(report.effect.as_str()):{"duration":clock.duration,"radius":report.radius,"onLost":"detach","layers":layers}},
        "bindings":[report.binding]})
}

/// Recreate every text dependency from the plan for independent verification.
pub(super) fn texts(report: &Report, tier: &Tier) -> Res<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    let data = serde_json::to_vec_pretty(&spec(report, tier)).map_err(err)?;
    if data.len() > 256 << 10 {
        return Err("BattleFX.json exceeds 256 KiB".into());
    }
    out.insert("BattleFX.json".into(), data);
    out.insert(SHADER.into(), PROGRAM.as_bytes().to_vec());
    let mut list = vec!["BattleFX.json", SHADER];
    for l in &tier.layers {
        for p in &l.pages {
            list.push(&p.texture);
            if let Some(d) = &p.detail {
                list.extend(d.textures.iter().map(String::as_str));
            }
        }
    }
    out.insert(
        format!("{PLUGIN}/game.json"),
        serde_json::to_vec_pretty(&json!({"files":list})).map_err(err)?,
    );
    // No script, launch, state, simulation, rules patch or executable payload.
    out.insert(format!("{PLUGIN}/plugin.toml"),b"[plugin]\nid = \"oreofx.baked\"\napi = \"1.0\"\nversion = \"1.0.0\"\ncritical = true\n\n[runtime]\ndata = \"game.json\"\n".to_vec());
    out.insert(
        "mod.ini".into(),
        format!("[Mod]\nName=Oreo FX {}\nVersion=1.0.0\n", report.effect).into_bytes(),
    );
    Ok(out)
}

pub(super) fn write(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    files: &mut BTreeMap<String, FileInfo>,
) -> Res<()> {
    let n = storage::write_file(&dir.join(name), |f| f.write_all(bytes).map_err(err))?;
    files.insert(
        name.into(),
        FileInfo {
            sha256: hash_bytes(bytes),
            bytes: n,
        },
    );
    Ok(())
}

fn render_project(
    run: &Run<'_>,
    dir: &Path,
    plan: &mut Plan,
    files: &mut BTreeMap<String, FileInfo>,
) -> Res<Value> {
    let Some(mut project) = plan.project.take() else {
        return Ok(Value::Null);
    };
    let src = dir.join("Frames");
    let output = dir.join("Project.oreofx.json");
    let n = storage::new_json(&output, &project)?;
    if n > storage::MAX_FILE {
        return Err("Project snapshot exceeds the 256 MiB workspace file limit".into());
    }
    files.insert(
        "Project.oreofx.json".into(),
        FileInfo {
            bytes: n,
            sha256: storage::fingerprint(&project)?,
        },
    );
    // Preserve the authored fade clock in the editable snapshot. A trimmed
    // bake must match a crop of the same full render, including for a still.
    let first = plan.clock.first as usize;
    let last = plan.clock.last as usize;
    let (format, target) = if first == last {
        fs::create_dir(&src).map_err(err)?;
        (Format::Still(first), src.join("FX_000.png"))
    } else {
        project.select_output_range(first, last);
        (Format::Sequence, src.clone())
    };
    let audit = output::audit::Observe::begin();
    let render = |gpu: &Gpu| {
        output::render(gpu, &project, &target, format, |i, n| {
            run.progress("render", i, n, 0.4 * i as f64 / n as f64)
                .is_ok()
        })
    };
    let clipped = if let Some((gpu, _)) = run.editor {
        render(gpu)?
    } else {
        let pool = &run.host.0.gpu;
        let mut lock = pool.request()?;
        render(graphics::gpu(pool, &mut lock, &project)?)?
    };
    let audit = audit.report();
    if clipped {
        plan.warnings
            .push("Project touches the original canvas edge.".into());
    }
    if audit.degraded {
        plan.warnings.push(
            "Project rendered with degradation. Check render_audit before integration.".into(),
        );
    }
    let l = &mut plan.layers[0];
    l.dir = src;
    // Studio sequences count from zero even when the authored playback starts
    // later. Logical indices always refer to the original project clock.
    l.files = (0..l.len).map(|i| format!("FX_{i:03}.png")).collect();
    Ok(json!(audit))
}

fn summary(src: &source::Input, s: &Analysis) -> Value {
    json!({"name":src.name,"first":src.first,"last":src.last(),"visible_frames":s.visible,
        "clipped_frames":s.clipped,"visible_range":[s.first_visible,s.last_visible],"peak_light":s.brightest,"peak_coverage":s.fullest,
        "canvas":src.size,"crop":s.crop,"anchor":src.anchor})
}

fn save_pages(
    h: &Host,
    root: &Path,
    plan: &Plan,
    stats: &[Analysis],
    tier: &mut Tier,
    mut tick: impl FnMut() -> Res<()>,
) -> Res<()> {
    for ((input, scan), l) in plan.layers.iter().zip(stats).zip(&tier.layers) {
        let [tw, th] = l.tile;
        let mut hold: Option<(u32, RgbaImage)> = None;
        let mut any = false;
        for page in &l.pages {
            let [w, height] = page.dimensions(l.tile);
            let mut sheet = RgbaImage::new(w, height);
            for (idx, &id) in page.ids.iter().enumerate() {
                tick()?;
                if !queue::active(h) {
                    return Err("Cancelled".into());
                }
                let tile = if let Some((prev, image)) = hold.take().filter(|(f, _)| *f == id) {
                    debug_assert_eq!(prev, id);
                    image
                } else {
                    let index = (id - input.first) as usize;
                    let (img, _) = input.image(index, Some(&scan.hashes[index]))?;
                    pixels::resize(&img, l.crop, l.tile)
                };
                any |= tile.as_raw().chunks_exact(4).any(|p| p[3] != 0);
                sheet
                    .copy_from(
                        &tile,
                        idx as u32 % page.grid[0] * tw,
                        idx as u32 / page.grid[0] * th,
                    )
                    .map_err(err)?;
                // Same bytes at both sides of a page transition, no extra
                // simulation read and no approximation of a source timestamp.
                if idx + 1 == page.ids.len() {
                    hold = Some((id, tile))
                }
            }
            let bytes = pixels::encode(&sheet)?;
            if bytes.len() > MAX_PAGE_BYTES {
                return Err(format!("{} exceeds 16 MiB", page.texture));
            }
            write(root, &page.texture, &bytes, &mut tier.files)?;
        }
        if !any {
            return Err(format!(
                "{} vanished after resizing. Increase atlas budget.",
                l.name
            ));
        }
    }
    Ok(())
}
pub(super) fn bake(h: &Host, dir: PathBuf, plan: Plan, recipe: Value) -> Res<Value> {
    generate(
        &Run {
            host: h,
            editor: None,
        },
        dir,
        plan,
        recipe,
    )
}
pub(super) fn generate(run: &Run<'_>, dir: PathBuf, mut plan: Plan, recipe: Value) -> Res<Value> {
    let h = run.host;
    fs::create_dir(&dir).map_err(err)?;
    let mut source_files = BTreeMap::new();
    write(
        &dir,
        "Recipe.json",
        &serde_json::to_vec_pretty(&recipe).map_err(err)?,
        &mut source_files,
    )?;
    let start = if plan.project.is_some() { 0.4 } else { 0. };
    let audit = render_project(run, &dir, &mut plan, &mut source_files)?;
    let total: usize = plan.layers.iter().map(|l| l.len).sum();
    let mut done = 0;
    let mut scans = Vec::new();
    let mut index = Vec::new();
    let mut summaries = Vec::new();
    let middle = start + (1. - start) * 0.35;
    for l in &plan.layers {
        let scan = atlas::analyze(l, |i| {
            run.progress(
                "measure",
                done + i,
                total,
                start + (middle - start) * (done + i) as f64 / total as f64,
            )
        })?;
        done += l.len;
        if scan.clipped > 0 {
            plan.warnings.push(format!(
                "{}: {} input frames touch the original edge.",
                l.name, scan.clipped
            ));
        }
        summaries.push(summary(l, &scan));
        // The editor's rendered frames travel with the bake. Imported PNGs
        // stay relative to the MCP workspace and are never copied implicitly.
        let local = source_files.contains_key("Project.oreofx.json");
        let directory = if local {
            String::from("Frames")
        } else {
            storage::relative(h, &l.dir)?
        };
        index.push(json!({"name":l.name,"directory":directory,"embedded":local,"first":l.first,"files":l.files,"sha256":scan.hashes}));
        scans.push(scan);
    }
    write(
        &dir,
        "Sources.json",
        &serde_json::to_vec(&index).map_err(err)?,
        &mut source_files,
    )?;
    write(
        &dir,
        "Motion.json",
        &serde_json::to_vec_pretty(&plan.motion).map_err(err)?,
        &mut source_files,
    )?;
    let mut report = Report {
        schema: SCHEMA.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        clock: plan.clock.clone(),
        radius: plan.radius,
        effect: plan.effect.clone(),
        binding: plan.binding.clone(),
        sources: summaries,
        warnings: plan.warnings.clone(),
        tiers: BTreeMap::new(),
        render_audit: audit,
        source_files,
    };
    let mut overview = json!({});
    for (i, (name, b)) in plan.tiers.iter().enumerate() {
        let root = dir.join(name);
        fs::create_dir(&root).map_err(err)?;
        fs::create_dir(root.join("Plugins")).map_err(err)?;
        fs::create_dir(root.join(PLUGIN)).map_err(err)?;
        let detail = plan.detail.as_ref().filter(|_| name == "high");
        let layers = atlas::arrange(&plan, &scans, *b, detail)?;
        for (l, input) in layers.iter().zip(&plan.layers) {
            let fixed = detail.is_some_and(|d| d.all_frames(&l.name));
            if !fixed && l.selected.len() > b.frames {
                report.warnings.push(format!(
                    "{name}/{}: required samples exceed frame target.",
                    l.name
                ));
            }
            if !fixed && l.selected.len() < b.frames.min(input.len) {
                report.warnings.push(format!(
                    "{name}/{}: page limit reduced sample count.",
                    l.name
                ));
            }
            if l.size(plan.radius)
                .iter()
                .any(|s| !(0.0001..=32.).contains(s))
            {
                return Err("Cropped layer is too small or large. Adjust radius or scale.".into());
            }
        }
        let pixels = layers.iter().map(Layout::pixels).sum();
        let mut tier = Tier {
            budget: *b,
            detail: if name == "high" {
                plan.detail.clone()
            } else {
                None
            },
            layers,
            pixels,
            files: BTreeMap::new(),
        };
        let total = tier
            .layers
            .iter()
            .flat_map(|l| &l.pages)
            .map(|p| p.ids.len())
            .sum();
        let mut frame = 0;
        let base = if tier.detail.is_some() { 0.35 } else { 1.0 };
        let fraction = |v: f64| middle + (0.96 - middle) * (i as f64 + v) / plan.tiers.len() as f64;
        save_pages(h, &root, &plan, &scans, &mut tier, || {
            run.progress(
                name,
                frame,
                total,
                fraction(base * frame as f64 / total as f64),
            )?;
            frame += 1;
            Ok(())
        })?;
        detail::append(
            run,
            &plan,
            &scans,
            &mut tier,
            &root,
            &mut report.warnings,
            |v| {
                run.progress(
                    "detail",
                    (v * 1000.) as usize,
                    1000,
                    fraction(base + (1. - base) * v),
                )
            },
        )?;
        for (file, data) in texts(&report, &tier)? {
            write(&root, &file, &data, &mut tier.files)?;
        }
        overview[name] = tier.summary();
        report.tiers.insert(name.clone(), tier);
    }
    run.progress("verify", 0, 1, 0.96)?;
    preview::verify(&dir, &report, None, || {
        run.progress("verify", 0, 1, 0.96).is_ok()
    })?;
    // Last file is the success marker. An interrupted write never masquerades
    // as a completed delivery and a new call cannot overwrite it.
    run.progress("verify", 1, 1, 0.999)?;
    storage::new_json(&dir.join(REPORT), &report)?;
    Ok(
        json!({"verified":true,"schema":SCHEMA,"effect":report.effect,"clock":report.clock,"sources":report.sources,
        "tiers":overview,"warnings":report.warnings,"render_audit":report.render_audit,"next":"battlefx_check → battlefx_frame → Forge fx_validate"}),
    )
}
