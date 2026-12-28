// SPDX-License-Identifier: GPL-3.0-only
//! Measurements in display space, not source-particle coordinates.
use super::*;
use image::{Rgba, RgbaImage};
use serde::Serialize;
#[derive(Clone, Default, Debug, Serialize)]
pub(super) struct Frame {
    pub frame: usize,
    pub mass: f32,
    pub visible: f32,
    pub solid: f32,
    pub veil: f32,
    pub bounds: [f32; 4],
    pub center: [f32; 2],
    pub width: f32,
    pub height: f32,
    pub edge: f32,
    pub hot: f32,
    pub white: f32,
    pub rgb: [f32; 3],
    pub luma: f32,
    pub contrast: f32,
    pub opacity: f32,
}
pub(super) fn measure(f: usize, img: &RgbaImage) -> Frame {
    let (w, h) = img.dimensions();
    let mut m = Frame {
        frame: f,
        ..Default::default()
    };
    let mut box0 = [w, h, 0, 0];
    let mut solid = 0;
    let mut area = 0;
    let mut mist = 0;
    let mut mass = 0f64;
    let mut color = [0.; 3];
    let mut x0 = 0.;
    let mut y0 = 0.;
    let mut lum = 0.;
    let mut sq = 0.;
    let mut edge = 0.;
    let mut hot = 0.;
    let mut clipped = 0.;
    let mut hist = [0usize; 256];
    for (x, y, b) in img.enumerate_pixels() {
        let [r, g, b, a] = b.0;
        if a < 4 {
            continue;
        }
        hist[a as usize] += 1;
        area += 1;
        if a >= 160 {
            solid += 1
        }
        if a <= 42 {
            mist += 1
        }
        let alpha = a as f64 / 255.;
        mass += alpha;
        let rgb = [r, g, b].map(|c| c as f64 / 255.);
        for k in 0..3 {
            color[k] += rgb[k] * alpha
        }
        let l = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) * alpha;
        lum += l;
        sq += l * l / alpha;
        if r.max(b).max(g) >= 228 && r.min(g).min(b) < 208 {
            hot += l
        }
        if r.min(g).min(b) >= 249 {
            clipped += alpha
        }
        if a >= 12 {
            box0 = [
                box0[0].min(x),
                box0[1].min(y),
                box0[2].max(x + 1),
                box0[3].max(y + 1),
            ];
        }
        if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
            edge += alpha
        }
        x0 += (x as f64 + 0.5) * alpha;
        y0 += (y as f64 + 0.5) * alpha;
    }
    if mass == 0. {
        return m;
    }
    let unit = 1. / (w as f32 * h as f32);
    m.mass = mass as f32 * unit;
    m.solid = solid as f32 * unit;
    m.visible = area as f32 * unit;
    m.veil = mist as f32 * unit;
    m.rgb = color.map(|v| (v / mass) as f32);
    m.luma = (lum / mass) as f32;
    m.contrast = ((sq / mass - (lum / mass).powi(2)).max(0.)).sqrt() as f32;
    m.edge = edge as f32 / (w + h) as f32;
    m.hot = hot as f32 * unit;
    m.white = (clipped / mass) as f32;
    m.center = [(x0 / mass) as f32 / w as f32, (y0 / mass) as f32 / h as f32];
    let mut tally = 0;
    for (i, &v) in hist.iter().enumerate() {
        tally += v;
        if tally * 10 >= area * 9 {
            m.opacity = i as f32 / 255.;
            break;
        }
    }
    if box0[2] > box0[0] {
        m.bounds = [
            box0[0] as f32 / w as f32,
            box0[1] as f32 / h as f32,
            box0[2] as f32 / w as f32,
            box0[3] as f32 / h as f32,
        ];
        m.width = m.bounds[2] - m.bounds[0];
        m.height = m.bounds[3] - m.bounds[1];
    }
    m
}
#[derive(Clone)]
pub(super) struct Scan {
    pub rows: Vec<Frame>,
    pub size: u32,
    pub side: u32,
    pub colors: Vec<RgbaImage>,
    pub grid: u32,
}
impl Scan {
    pub fn peak(&self, metric: impl Fn(&Frame) -> f32) -> &Frame {
        self.rows
            .iter()
            .rev()
            .max_by(|a, b| metric(a).total_cmp(&metric(b)))
            .unwrap()
    }
    pub fn alpha(&self) -> &Frame {
        self.peak(|r| r.mass)
    }
    pub fn tail(&self) -> f32 {
        self.rows.last().unwrap().mass / self.alpha().mass.max(1e-8)
    }
    pub fn pop(&self) -> (f32, usize) {
        let mut worst = (0., 0);
        let den = self.alpha().mass.max(1e-7);
        for win in self.rows.windows(3) {
            let [a, b, c] = [&win[0], &win[1], &win[2]];
            let spike = (b.mass - a.mass) * (b.mass - c.mass);
            if spike > 0. && b.mass < a.mass.max(c.mass) {
                let s = spike.sqrt() / den * (2. / (c.frame - a.frame).max(2) as f32);
                if s > worst.0 {
                    worst = (s, b.frame)
                }
            }
        }
        worst
    }
    pub fn report(&self, detail: bool) -> Value {
        let items: [(&str, fn(&Frame) -> f32); 7] = [
            ("solid", |r| r.solid),
            ("opacity_mass", |r| r.mass),
            ("coverage", |r| r.visible),
            ("translucent", |r| r.veil),
            ("height", |r| r.height),
            ("width", |r| r.width),
            ("bright_colored", |r| r.hot),
        ];
        let mut peaks = json!({});
        let mut anchors = vec![];
        let mass = self.alpha().mass;
        let threshold = (0.01 * mass).max(1e-7);
        let first = self
            .rows
            .iter()
            .find(|r| r.mass >= threshold)
            .map(|r| r.frame);
        let last = self
            .rows
            .iter()
            .rev()
            .find(|r| r.mass >= threshold)
            .map(|r| r.frame);
        let mut push = |f| {
            if !anchors.contains(&f) {
                anchors.push(f)
            }
        };
        if let Some(f) = first {
            push(f)
        }
        for (key, m) in items {
            let r = self.peak(m);
            let value = m(r);
            if value <= 0. {
                peaks[key] = Value::Null;
                continue;
            }
            peaks[key] = json!({"frame":r.frame,"value":value,"width_cells":r.width*self.side as f32/60.,"height_cells":r.height*self.side as f32/30.});
            push(r.frame)
        }
        if let Some(f) = last {
            push(f)
        }
        push(self.rows.last().unwrap().frame);
        anchors.sort_unstable();
        let (flicker, dropout) = self.pop();
        let mut problems = vec![];
        if mass == 0. {
            problems.push("empty")
        }
        if self.peak(|r| r.edge).edge > 0.001 {
            problems.push("clipped")
        }
        if self.alpha().white > 0.28 {
            problems.push("white_core")
        }
        if self.alpha().opacity < 0.35 && mass > 0. {
            problems.push("faint")
        }
        if self.tail() > 0.035 {
            problems.push("visible_tail")
        }
        if flicker > 0.16 {
            problems.push("dropout")
        }
        let fade = self
            .rows
            .iter()
            .find(|r| r.frame > self.alpha().frame && r.mass <= threshold)
            .map(|r| r.frame);
        let mut v = json!({"samples":self.rows.len(),"full_scan":self.rows.len()==self.rows.last().unwrap().frame-self.rows[0].frame+1,
       "analysis_px":self.size,"grid":self.grid,"game_px":self.side,"cell":[60,30],"measures":"Normalized area. Solid alpha >=160, coverage >=4, translucent 4..42. Bounds >=12, fade at 1% peak alpha mass.",
       "peaks":peaks,"contact_frames":anchors,"first_visible":first,"last_visible":last,"fade":fade,"tail_fraction":self.tail(),"warnings":problems,
       "clipped_frames":self.rows.iter().filter(|r|r.edge>0.001).map(|r|r.frame).collect::<Vec<_>>(),"dropout":{"frame":dropout,"score":flicker}});
        if detail {
            v["frames"] = json!(self.rows)
        }
        v
    }
    pub fn sheet(&self, selection: &[usize]) -> Res<Option<Vec<u8>>> {
        if selection.is_empty() || self.colors.is_empty() {
            return Ok(None);
        }
        let n = self.size;
        let cols = selection.len().min(4) as u32;
        let mut image = RgbaImage::from_pixel(
            cols * n,
            (selection.len() as u32).div_ceil(cols) * n,
            Rgba([22, 28, 36, 255]),
        );
        for (i, &t) in selection.iter().enumerate() {
            if let Some(j) = self.rows.iter().position(|m| m.frame == t) {
                image::imageops::overlay(
                    &mut image,
                    &self.colors[j],
                    (i as u32 % cols * n) as i64,
                    (i as u32 / cols * n) as i64,
                )
            }
        }
        graphics::png(image)
    }
}
pub(super) fn scan(h: &Host, p: &Project, a: &Value, photos: bool) -> Res<Scan> {
    let mut q = if let Some(layer) = a.get("layer") {
        p.solo_export(read(layer)?)?
    } else {
        p.clone()
    };
    if a["draft"] == true {
        q.grid = 128
    }
    let side = field(a, "game_px", crate::ground::game_side(q.size))?;
    let width = field(a, "width", if photos { 184u32 } else { 120u32 })?;
    let count = int(a, "samples", if photos { 64 } else { 24 });
    let start = int(a, "first", q.first);
    let end = int(a, "last", q.last);
    if !(64..=512).contains(&width)
        || width % 8 != 0
        || !(2..=512).contains(&count)
        || side < 8
        || side > 8192
        || start >= end
        || end >= q.frames
    {
        return Err(
            "width 64..512 multiple of 8, samples 2..512, game_px 8..8192, first < last".into(),
        );
    }
    let steps = (end - start + 1).min(count);
    if photos && steps * width as usize * width as usize > 32 << 20 {
        return Err("缩小预览尺寸或减少抽帧，单次预览最多 3200 万像素".into());
    }
    let mut times = (0..steps)
        .map(|j| start + ((end - start) * j + (steps - 1) / 2) / (steps - 1))
        .collect::<Vec<_>>();
    if let Some(v) = a.get("frames") {
        times = read(v)?;
        if times.is_empty() || times.len() > 512 || times.iter().any(|t| *t >= q.frames) {
            return Err("请选择 1..512 个有效帧".into());
        }
        times.sort_unstable();
        times.dedup()
    }
    if photos && times.len() * width as usize * width as usize > 32 << 20 {
        return Err("预览超过上限".into());
    }
    let mut slot = h.preview_gpu()?;
    let g = graphics::gpu(&h.0.gpu, &mut slot, &q)?;
    let mut rows = vec![];
    let mut colors = vec![];
    for t in times {
        let img = RgbaImage::from_raw(
            width,
            width,
            g.frame_checked(&q, t, width, || !h.0.closed.load(Relaxed))?,
        )
        .ok_or("画幅错误")?;
        rows.push(measure(t, &img));
        if photos {
            colors.push(img)
        }
    }
    Ok(Scan {
        rows,
        size: width,
        colors,
        grid: q.grid,
        side,
    })
}
pub(super) fn inspect(h: &Host, p: &Project, a: &Value) -> Res<Response> {
    let sheet = a["sheet"] != false;
    let scan = scan(h, p, a, sheet)?;
    let info = scan.report(a["detail"] == true);
    let selection: Vec<usize> = read(&info["contact_frames"])?;
    Ok((info, scan.sheet(&selection)?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thin_edges_do_not_define_the_opaque_peak() {
        let a = RgbaImage::from_pixel(8, 8, Rgba([100, 110, 180, 20]));
        let mut b = RgbaImage::new(8, 8);
        for i in 2..6 {
            for j in 2..6 {
                b.put_pixel(i, j, Rgba([255, 218, 64, 240]))
            }
        }
        let s = Scan {
            rows: vec![measure(1, &b), measure(2, &a)],
            side: 256,
            size: 8,
            colors: vec![],
            grid: 128,
        };
        let r = s.report(true);
        assert_eq!(r["peaks"]["solid"]["frame"], 1);
        assert_eq!(r["peaks"]["translucent"]["frame"], 2);
        assert_eq!(r["peaks"]["coverage"]["frame"], 2);
        assert_eq!(r["peaks"]["opacity_mass"]["frame"], 1);
    }
}
