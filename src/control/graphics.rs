// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use image::{RgbaImage, imageops};
#[derive(serde::Serialize)]
struct Bounds {
    frame: usize,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    alpha_sum: u64,
    clipped: bool,
    mean_rgb: [u64; 3],
}
fn measure(img: &RgbaImage, frame: usize) -> Bounds {
    let (mut x0, mut y0, mut x1, mut y1) = (img.width(), img.height(), 0, 0);
    let mut sum = 0u64;
    let mut color = [0u64; 3];
    for (x, y, c) in img.enumerate_pixels() {
        if c[3] < 4 {
            continue;
        }
        let a = c[3] as u64;
        sum += a;
        for j in 0..3 {
            color[j] += a * c[j] as u64;
        }
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x + 1);
        y1 = y1.max(y + 1);
    }
    if sum == 0 {
        x0 = 0;
        y0 = 0
    }
    Bounds {
        frame,
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
        alpha_sum: sum,
        mean_rgb: color.map(|x| x / sum.max(1)),
        clipped: sum > 0 && (x0 == 0 || y0 == 0 || x1 == img.width() || y1 == img.height()),
    }
}
pub(super) fn png(img: RgbaImage) -> Res<Option<Vec<u8>>> {
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png)
        .map_err(err)?;
    Ok(Some(buf.into_inner()))
}
fn frame(g: &Gpu, p: &Project, f: usize, w: u32, active: impl FnMut() -> bool) -> Res<RgbaImage> {
    RgbaImage::from_raw(w, w, g.frame_checked(p, f, w, active)?).ok_or("Invalid framebuffer".into())
}
fn span(a: &Value, p: &Project) -> Res<(usize, usize)> {
    let i = int(a, "first", p.first);
    let j = int(a, "last", p.last);
    if i > j || j >= p.frames {
        Err("Invalid frame range".into())
    } else {
        Ok((i, j))
    }
}
pub(super) fn gpu(slot: &mut Option<Gpu>, grid: u32) -> Res<&Gpu> {
    if slot.as_ref().is_none_or(|g| g.grid != grid) {
        *slot = None;
        *slot = Some(Gpu::new(grid)?);
    }
    Ok(slot.as_ref().unwrap())
}
impl Host {
    pub(super) fn preview(
        &self,
        n: &str,
        a: &Value,
        project: &mut Project,
        f: usize,
    ) -> Res<Response> {
        let mut p = if let Some(v) = a.get("layer") {
            project.solo_export(read(v)?)?
        } else {
            project.clone()
        };
        if a["draft"] == true {
            p.grid = 128;
        }
        let sheet = matches!(n, "preview_sheet" | "preview_directions");
        let analysis = n == "analyze_animation";
        let w = field(
            a,
            "width",
            if sheet {
                192
            } else if analysis {
                p.size
            } else {
                384
            },
        )?;
        if !(64..=1024).contains(&w) || w % 8 != 0 {
            return Err("Width must be 64..1024, multiple of 8".into());
        }
        let (first, last) = span(a, &p)?;
        let mut frames: Vec<usize> = if n == "preview_sheet" {
            if a["frames"].is_null() {
                (0..8).map(|i| first + i * (last - first) / 7).collect()
            } else {
                read(&a["frames"])?
            }
        } else {
            vec![f]
        };
        frames.sort_unstable();
        frames.dedup();
        if frames.iter().any(|k| *k >= p.frames) {
            return Err("Frame outside timeline".into());
        }
        let faces = if n == "preview_directions" {
            int(a, "directions", p.scene.faces.max(8))
        } else {
            1
        };
        let count = frames.len() * faces;
        let cols = int(a, "columns", count.min(if count > 16 { 8 } else { 4 }));
        if cols == 0
            || cols > 32
            || !analysis && (cols * count.div_ceil(cols)) as u32 * w * w > 8_388_608
        {
            return Err("Invalid columns or image exceeds 8 megapixels. Reduce width.".into());
        }
        let mut lock = self.preview_gpu()?;
        let g = gpu(&mut lock, p.grid)?;
        let start = if analysis { first } else { frames[0] };
        g.prepare(&p, start);
        let mut bitmap = if analysis {
            RgbaImage::default()
        } else {
            RgbaImage::new(cols as u32 * w, count.div_ceil(cols) as u32 * w)
        };
        let mut stats = vec![];
        let (mut max_w, mut max_h, mut peak, mut peak_frame, mut visible) = (0, 0, 0, None, None);
        let (mut empty, mut clipped) = (vec![], vec![]);
        for i in 0..=if analysis {
            last
        } else {
            *frames.last().unwrap()
        } {
            if self.0.closed.load(Relaxed) {
                return Err("Session ended".into());
            }
            if i < start || !analysis && !frames.contains(&i) {
                g.frame_checked(&p, i, 0, || !self.0.closed.load(Relaxed))?;
                continue;
            }
            for d in 0..faces {
                if faces > 1 {
                    p.scene.faces = faces;
                    p.scene.view = d;
                }
                let img = frame(g, &p, i, w, || !self.0.closed.load(Relaxed))?;
                let b = measure(&img, i);
                if analysis {
                    if b.clipped {
                        clipped.push(i)
                    }
                    if b.alpha_sum == 0 {
                        empty.push(i)
                    } else {
                        visible = Some(i)
                    }
                    if b.alpha_sum > peak {
                        peak = b.alpha_sum;
                        peak_frame = Some(i)
                    }
                    max_w = max_w.max(b.width);
                    max_h = max_h.max(b.height);
                    continue;
                }
                if matches!(n, "compare_reference" | "auto_fit") {
                    let reference = if a["path"].is_string() {
                        let path = self.path(a, false, &["png", "webp", "jpg", "jpeg", "gif"])?;
                        let mut reader = image::ImageReader::open(path).map_err(err)?;
                        let mut limits = image::Limits::default();
                        limits.max_image_width = Some(8192);
                        limits.max_image_height = Some(8192);
                        limits.max_alloc = Some(128 << 20);
                        reader.limits(limits);
                        let src = reader
                            .decode()
                            .map_err(err)?
                            .resize(w, w, imageops::FilterType::Triangle)
                            .to_rgba8();
                        let mut target = RgbaImage::new(w, w);
                        imageops::replace(
                            &mut target,
                            &src,
                            ((w - src.width()) / 2).into(),
                            ((w - src.height()) / 2).into(),
                        );
                        Some(target)
                    } else {
                        None
                    };
                    let rb = reference.as_ref().map(|r| measure(r, 0));
                    let goal = field(
                        a,
                        "target",
                        rb.as_ref()
                            .map_or(0.8, |r| r.width.max(r.height) as f32 / w as f32),
                    )?;
                    let mut best = img.clone();
                    let mut bounds = measure(&best, i);
                    let mut steps = vec![];
                    if n == "auto_fit" {
                        if !(0.05..=1.).contains(&goal) || b.alpha_sum == 0 {
                            return Err("Choose a visible frame and target 0.05..1".into());
                        }
                        let target = goal * w as f32;
                        let error = |r: &Bounds| {
                            (r.width.max(r.height) as f32 - target).abs()
                                + if r.clipped { w as f32 } else { 0. }
                        };
                        let mut current = measure(&img, i);
                        for _ in 0..5 {
                            if error(&current) <= 2.0 || current.alpha_sum == 0 {
                                break;
                            }
                            p.zoom = (p.zoom
                                * if current.clipped {
                                    0.75
                                } else {
                                    target / current.width.max(current.height) as f32
                                })
                            .clamp(0.1, 10.);
                            let test = frame(g, &p, i, w, || !self.0.closed.load(Relaxed))?;
                            current = measure(&test, i);
                            steps.push(json!({"zoom":p.zoom,"width":current.width,"height":current.height,"clipped":current.clipped}));
                            if error(&current) < error(&bounds) {
                                project.zoom = p.zoom;
                                best = test;
                                bounds = measure(&best, i)
                            }
                        }
                    }
                    let mut pair = RgbaImage::new(w * 2, w);
                    let left = reference.as_ref().unwrap_or(&img);
                    imageops::replace(&mut pair, left, 0, 0);
                    imageops::replace(&mut pair, &best, w.into(), 0);
                    let diff: u64 = left
                        .pixels()
                        .zip(best.pixels())
                        .map(|(x, y)| x[3].abs_diff(y[3]) as u64)
                        .sum();
                    return Ok((
                        json!({"left":if reference.is_some(){"reference"}else{"before"},"reference":rb,"before":b,"after":bounds,"zoom":project.zoom,"steps":steps,"alpha_mae":diff as f64/(w*w*255)as f64}),
                        png(pair)?,
                    ));
                }
                let index = stats.len();
                imageops::replace(
                    &mut bitmap,
                    &img,
                    (index % cols) as i64 * w as i64,
                    (index / cols) as i64 * w as i64,
                );
                let mut data = json!(b);
                data["angle"] = json!(p.evaluated(p.source_head(i)).yaw.rem_euclid(360.));
                stats.push(data);
            }
        }
        if analysis {
            return reply(
                json!({"grid":p.grid,"width":w,"first":first,"last":last,"max_width":max_w,"max_height":max_h,"ground_tiles":max_w as f64*p.size as f64/w as f64/120.,"clipped_frames":clipped,"empty_frames":empty,"peak_frame":peak_frame,"last_visible_frame":visible,"alpha_threshold":4}),
            );
        }
        Ok((
            json!({"grid":p.grid,"cell_size":w,"columns":cols,"frames":stats}),
            png(bitmap)?,
        ))
    }
    pub(super) fn render(&self, n: &str, a: &Value, mut p: Project) -> Res<Response> {
        let mut job = self.0.job.lock().unwrap();
        if job["state"] == "running" {
            return Err("Export already running".into());
        }
        let vdb = n == "render_vdb";
        let source = field::<u32>(a, "layer", 0)?;
        if vdb && p.stack.get(source).is_none() {
            return Err("Unknown volume layer".into());
        }
        if !vdb && a.get("layer").is_some() {
            p = p.solo_export(source)?;
        }
        let queued = if n == "render_queue" {
            Some(
                a["projects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| self.path(&json!({"path":s}), false, &["json"]))
                    .collect::<Res<Vec<_>>>()?,
            )
        } else {
            None
        };
        let tracks = if n == "render_tracks" {
            let ids: Vec<u32> = if let Some(v) = a.get("ids") {
                read(v)?
            } else {
                p.stack
                    .iter()
                    .filter(|s| {
                        p.stack.active(s)
                            && p.stack.layer(s.id).is_none_or(|l| {
                                !matches!(l.content, crate::layers::Content::Jet(_))
                            })
                    })
                    .map(|s| s.id)
                    .collect()
            };
            let mut unique = std::collections::BTreeSet::new();
            if ids.is_empty()
                || ids
                    .iter()
                    .any(|&id| p.stack.get(id).is_none() || !unique.insert(id))
            {
                return Err("Supply unique valid layer ids".into());
            }
            ids
        } else {
            Vec::new()
        };
        (p.first, p.last) = span(a, &p)?;
        if p.first >= p.last && !vdb {
            return Err("Use at least two frames".into());
        }
        p.size = field(a, "size", p.size)?;
        let shp = n == "render_shp";
        let half = field(a, "half", true)?;
        let diffusion = int(a, "diffusion", 30);
        if diffusion > 100 {
            return Err("Expected diffusion 0..100".into());
        }
        let pal = if let Some(path) = a["palette"].as_str() {
            let bytes =
                fs::read(self.path(&json!({"path":path}), false, &["pal"])?).map_err(err)?;
            if bytes.len() != 768 || bytes.iter().any(|&x| x > 63) {
                return Err("Expected a 768-byte 6-bit PAL".into());
            }
            Some(bytes)
        } else {
            None
        };
        let mut layers = Vec::new();
        if n == "render_layers" {
            // Keep the containing scene intact: use its clock, strip transforms,
            // animated camera and post processing for every component pass.
            if source == 0 && !p.stack.layers.is_empty() {
                p = p.solo_export(0)?;
            }
            let effect = studio_api::effect_mut(&mut p, source)
                .map_err(|_| "render_layers expects an effect source, use render_tracks")?;
            layers.extend(["fire", "smoke", "sparks", "wave"]);
            if effect.electric.enabled {
                layers.push("electric");
            }
            if effect.orb.enabled {
                layers.push("orb");
            }
        }
        let passes = layers.len().max(tracks.len()).max(1);
        let fmt = if a["format"] == "sequence" {
            Format::Sequence
        } else {
            Format::Animation
        };
        if n == "render_directions" {
            p.scene.faces = int(a, "directions", 8);
            p.scene.view = 0;
        } else {
            p.yaw = (p.yaw + p.scene.angle()).rem_euclid(360.);
            p.scene.faces = 1;
            p.scene.view = 0
        }
        let dest = self.path(
            a,
            true,
            if p.scene.faces == 1
                && layers.is_empty()
                && !shp
                && !vdb
                && tracks.is_empty()
                && queued.is_none()
                && fmt == Format::Animation
            {
                &["png", "apng"]
            } else {
                &[]
            },
        )?;
        let id = int(&job, "job", 0) + 1;
        *job = json!({"job":id,"state":"running","progress":0.0,"path":a["path"],"frames":(p.last-p.first+1)*p.scene.faces*passes});
        if let Some(files) = &queued {
            job["items"] = json!(files.len());
            job["results"] = json!([]);
            job["frames"] = Value::Null;
        }
        self.0.cancel.store(false, Relaxed);
        let host = self.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Res<bool> {
                let mut lock = host.0.gpu.request()?;
                let active=||!host.0.cancel.load(Relaxed)&&!host.0.closed.load(Relaxed);
                if let Some(files)=queued{
                    fs::create_dir(&dest).map_err(err)?;
                    let total=files.len();
                    let mut clipped=false;
                    let mut failed=0;
                    for (k,file) in files.iter().enumerate(){
                        if !active(){return Err("Render cancelled".into());}
                        let label=file.file_stem().unwrap_or_default().to_string_lossy().to_string();
                        let item=(||->Res<(PathBuf,bool)>{
                            let q=crate::editor::load_project(file)?;
                            let g=gpu(&mut lock,q.grid)?;
                            crate::batch::render(g,&q,&dest,&label,fmt,|i,n|{
                                host.0.job.lock().unwrap()["progress"]=json!((k as f64+i as f64/n.max(1) as f64)/total as f64);
                                active()
                            })
                        })();
                        let record=match item{
                            Ok((path,clip))=>{
                                clipped|=clip;
                                json!({"index":k,"name":label,"path":path.strip_prefix(&dest).map_err(err)?,"clipped":clip})
                            }
                            Err(e)=>{failed+=1;json!({"index":k,"name":label,"error":e})}
                        };
                        host.0.job.lock().unwrap()["results"].as_array_mut().unwrap().push(record);
                    }
                    if failed>0{return Err(format!("{failed} queue item(s) failed. See results."));}
                    return Ok(clipped)
                }
                let g = gpu(&mut lock, p.grid)?;
                if vdb {
                    g.export_vdb(&p,source,p.first,p.last,&dest,|i,total|{
                        host.0.job.lock().unwrap()["progress"]=json!(i as f64/total as f64);
                        active()
                    })?;
                    return Ok(false)
                }
                if shp {
                    return super::shp::render(
                        g,
                        &p,
                        &dest,
                        pal,
                        half,
                        diffusion as f32,
                        |i, total| {
                            host.0.job.lock().unwrap()["progress"] = json!(i as f64 / total as f64);
                            !host.0.cancel.load(Relaxed) && !host.0.closed.load(Relaxed)
                        },
                    );
                }
                let render = |q: &Project, file: &Path, pass: usize| {
                    output::render(g, q, file, fmt, |i, total| {
                        host.0.job.lock().unwrap()["progress"] =
                            json!((pass as f64 + i as f64 / total as f64) / passes as f64);
                        !host.0.cancel.load(Relaxed) && !host.0.closed.load(Relaxed)
                    })
                };
                if !tracks.is_empty(){
                    fs::create_dir(&dest).map_err(err)?;
                    let mut clip=false;
                    for(i,id) in tracks.into_iter().enumerate(){
                        let file=dest.join(if fmt==Format::Sequence{format!("layer_{id}")}else{format!("layer_{id}.png")});
                        clip|=render(&p.solo_export(id)?,&file,i)?;
                    }
                    return Ok(clip)
                }
                if layers.is_empty() {
                    return render(&p, &dest, 0);
                }
                fs::create_dir(&dest).map_err(err)?;
                let mut clip = false;
                for (i, label) in layers.into_iter().enumerate() {
                    let mut q = p.clone();
                    let effect=studio_api::effect_mut(&mut q,source)?;
                    effect.shading.show_fire &= label == "fire";
                    effect.shading.show_smoke &= label == "smoke";
                    effect.shading.show_sparks &= label == "sparks";
                    effect.fx.wave &= label == "wave";
                    effect.electric.enabled &= label == "electric";
                    effect.orb.enabled &= label == "orb";
                    let file = dest.join(if fmt == Format::Sequence {
                        label.to_string()
                    } else {
                        format!("{label}.png")
                    });
                    clip |= render(&q, &file, i)?;
                }
                Ok(clip)
            }))
            .unwrap_or_else(|_| Err("GPU task failed".into()));
            let mut j = host.0.job.lock().unwrap();
            match result {
                Ok(clip) => {
                    j["clipped"] = json!(clip);
                    j["progress"] = json!(1.0);
                    j["state"] = json!("completed")
                }
                Err(e) => {
                    j["error"] = json!(e);
                    j["state"] = json!(if host.0.cancel.load(Relaxed) {
                        "cancelled"
                    } else {
                        "failed"
                    })
                }
            }
        });
        reply(job.clone())
    }
}
