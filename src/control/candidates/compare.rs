// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use image::{RgbaImage, imageops};
pub(super) fn sheet(dir: &Path, g: &Gallery, ids: &[String], background: [u8; 3]) -> Res<Vec<u8>> {
    if ids.is_empty() || ids.len() > 24 {
        return Err("Use 1..24 preview IDs".into());
    }
    let cols = ids.len().min(4);
    let w = g.width;
    let mut image = RgbaImage::new(cols as u32 * w, ids.len().div_ceil(cols) as u32 * w);
    for (i, id) in ids.iter().enumerate() {
        let tile = g.find(id)?.still(dir, w)?;
        imageops::replace(
            &mut image,
            &tile,
            (i % cols) as i64 * w as i64,
            (i / cols) as i64 * w as i64,
        );
    }
    // A raw straight-alpha preview looks overexposed in clients that
    // present RGB without alpha. Candidate stills retain their full alpha.
    motion::matte(&mut image, background);
    Ok(graphics::png(image)?.unwrap())
}
fn encode(frames: &motion::Samples, g: &Gallery, a: &Value) -> Res<Option<Vec<u8>>> {
    let bg = match a["format"].as_str().unwrap_or("gif") {
        "gif" => Some(field(a, "background", [33, 39, 49])?),
        "apng" if a.get("background").is_none() => None,
        _ => return Err("Use gif with optional background or apng with alpha".into()),
    };
    let bytes = motion::animation(frames, g.last, g.fps, true, bg)?;
    if bytes.len() > 6 * 1024 * 1024 {
        return Err("Animation exceeds 6 MiB. Compare fewer cards or use GIF".into());
    }
    Ok(Some(bytes))
}

pub(super) fn read_gallery(dir: &Path, g: &Gallery, a: &Value) -> Res<Response> {
    let count = int(a, "count", 12);
    if !(1..=24).contains(&count) {
        return Err("Use count 1..24".into());
    }
    let ids: Vec<String> = if let Some(id) = a["id"].as_str() {
        vec![g.find(id)?.id.clone()]
    } else {
        g.ranking
            .iter()
            .skip(int(a, "start", 0))
            .take(count)
            .cloned()
            .collect()
    };
    let mut items = vec![];
    for id in &ids {
        let c = g.find(id)?;
        let mut item = json!(c);
        item["stats"].as_object_mut().unwrap().remove("signature");
        item["project"] = json!(format!("{id}.json"));
        item["report"] = json!(format!("{id}.report.json"));
        item["animation"] = json!(format!("{id}.anim.png"));
        if a["detail"] != true {
            item["stats"].as_object_mut().unwrap().remove("suggest");
        }
        items.push(item)
    }
    let mut response = json!({"title":g.title,"task":g.task,"run":g.run,"state":g.state,"message":g.message,"elapsed_ms":g.elapsed_ms,
        "origin_revision":g.base_revision,"frames":g.frames,"fps":g.fps,"width":g.width,"count":g.cards.len(),"planned":g.planned,
        "brief":g.brief,"ranking":g.ranking,"top":g.top,"trend":g.trend,"columns":ids.len().min(4),
        "feedback":g.feedback(dir)?,"items":items,"choice":g.pick(dir).ok().map(|c|&c.id)});
    if ids.len() == 1 && a["detail"] == true {
        let path = g.find(&ids[0])?.path(dir, ".report.json")?;
        response["metrics"] = storage::load::<Value>(&path, 2 * 1024 * 1024)?;
    }
    let bytes = if ids.is_empty() || a["image"] == false {
        None
    } else if a["animation"] == true {
        let card = g.find(&ids[0])?;
        response["playing"] = json!(card.id);
        encode(&card.movie(dir, g)?, g, a)?
    } else {
        let bg = field(a, "background", [33, 39, 49])?;
        response["background"] = json!(bg);
        Some(sheet(dir, g, &ids, bg)?)
    };
    Ok((response, bytes))
}
pub(super) fn compare(dir: &Path, g: &Gallery, a: &Value) -> Res<Response> {
    let ids: Vec<String> = read(&a["ids"])?;
    let difference = a["difference"] == true;
    if !(2..=4).contains(&ids.len())
        || difference && ids.len() != 2
        || ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len()
    {
        return Err("Choose 2..4 distinct candidates, exactly 2 for difference".into());
    }
    let play = a["animation"] == true;
    if play && a.get("frame").is_some() {
        return Err("Use frame or animation".into());
    }
    let selected = int(a, "frame", g.find(&ids[0])?.poster);
    if !(g.first..=g.last).contains(&selected) {
        return Err("Frame outside comparison interval".into());
    }
    let nearest = *g
        .frames
        .iter()
        .min_by_key(|i| i.abs_diff(selected))
        .unwrap();
    let cols = ids.len() + usize::from(difference);
    let pixels = g.width as usize * g.width as usize * cols * g.frames.len();
    if pixels > 16 * 1024 * 1024 {
        return Err("Comparison would exceed 16 megapixels. Use fewer IDs.".into());
    }
    let movies = ids
        .iter()
        .map(|id| g.find(id)?.movie(dir, g))
        .collect::<Res<Vec<_>>>()?;
    let mut frames = vec![];
    let mut change = 0u64;
    for (i, &frame) in g.frames.iter().enumerate() {
        if !play && frame != nearest {
            continue;
        }
        let mut bitmap = RgbaImage::new(g.width * cols as u32, g.width);
        for (x, clip) in movies.iter().enumerate() {
            imageops::replace(&mut bitmap, &clip[i].1, x as i64 * g.width as i64, 0)
        }
        if difference {
            for (x, y, p) in movies[0][i].1.enumerate_pixels() {
                let q = movies[1][i].1.get_pixel(x, y);
                let mut d = [255; 4];
                for j in 0..3 {
                    let v = (p[j] as u16 * p[3] as u16).abs_diff(q[j] as u16 * q[3] as u16) / 255;
                    d[j] = (v * 3).min(255) as u8;
                    change += v as u64;
                }
                bitmap.put_pixel(2 * g.width + x, y, image::Rgba(d));
            }
        }
        frames.push((frame, bitmap));
    }
    let mut info = json!({"ids":ids,"frames":frames.iter().map(|f|f.0).collect::<Vec<_>>(),"width":g.width,"columns":cols,"fps":g.fps});
    if difference {
        info["premultiplied_mae"] =
            json!(change as f64 / (frames.len() as f64 * 3. * (g.width * g.width) as f64 * 255.))
    }
    let bytes = if play {
        encode(&frames, g, a)?
    } else {
        let bg = field(a, "background", [33, 39, 49])?;
        info["background"] = json!(bg);
        let mut image = frames.pop().unwrap().1;
        motion::matte(&mut image, bg);
        graphics::png(image)?
    };
    Ok((info, bytes))
}
