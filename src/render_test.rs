use crate::{
    gpu::Gpu,
    output::{self, Format},
    project::*,
};
pub fn run() -> Result<(), String> {
    let gpu = Gpu::new()?;
    let dir = std::path::Path::new("test-output");
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut log = format!("{}\n", gpu.name);
    for k in 0..6 {
        let p = Project::preset(k);
        let start = std::time::Instant::now();
        for i in 0..FRAMES {
            let draw = [0, 4, 9, 15, 22, 34, 45, 54, 59].contains(&i);
            let bytes = gpu.frame(&p, i, if draw { 512 } else { 0 })?;
            if draw {
                let mut enc = png::Encoder::new(
                    std::fs::File::create(dir.join(format!("p{k}-{i}.png"))).unwrap(),
                    512,
                    512,
                );
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&bytes)
                    .unwrap();
            }
        }
        let mut p = p;
        let dest = dir.join(format!("FX_0{}.png", k + 1));
        let clip = output::render(&gpu, &p, &dest, Format::Animation, |_, _| true)?;
        let conf = dir.join(format!("FX_0{}.json", k + 1));
        std::fs::write(&conf, serde_json::to_string_pretty(&p).unwrap()).unwrap();
        assert_eq!(crate::editor::load_project(&conf)?, p);
        log.push_str(&format!(
            "preset {k} full APNG and tests {:?} clipped={clip}\n",
            start.elapsed()
        ));
        if k == 0 {
            p.first = 8;
            p.last = 13;
            let sequence = dir.join(format!("sequence-{}", std::process::id()));
            output::render(&gpu, &p, &sequence, Format::Sequence, |_, _| true)?;
            let files = (0..6)
                .rev()
                .map(|i| sequence.join(format!("FX_{i:03}.png")))
                .collect::<Vec<_>>();
            assert!(
                crate::sequence::Sequence::load(vec![files[0].clone(), files[2].clone()]).is_err()
            );
            let seq = crate::sequence::Sequence::load(files)?;
            seq.export(&dir.join("repacked.png"), 30)?;
            assert!(seq.export(&sequence.join("FX_000.png"), 30).is_err());
            output::render(
                &gpu,
                &p,
                &dir.join("still.png"),
                Format::Still(9),
                |_, _| true,
            )?;
            let cancelled = dir.join("canceled.png");
            assert!(output::render(&gpu, &p, &cancelled, Format::Animation, |i, _| i < 2).is_err());
            assert!(!cancelled.exists());
            let cancelled = dir.join("canceled-seq");
            assert!(output::render(&gpu, &p, &cancelled, Format::Sequence, |i, _| i < 2).is_err());
            assert!(!cancelled.exists());
            p.zoom = 2.0;
            assert!(output::render(
                &gpu,
                &p,
                &dir.join("cut.png"),
                Format::Still(34),
                |_, _| true
            )?);
            for w in SIZES {
                p.size = w;
                p.yaw = 64.;
                p.elevation = 40.;
                p.zoom = 1.;
                output::render(
                    &gpu,
                    &p,
                    &dir.join(format!("angle-{w}.png")),
                    Format::Still(11),
                    |_, _| true,
                )?;
            }
        }
    }
    std::fs::write(dir.join("report.txt"), log).map_err(|e| e.to_string())
}
