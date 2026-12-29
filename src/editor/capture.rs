// SPDX-License-Identifier: GPL-3.0-only
//! The CLI waits for an actual PNG write, including the final flush and rename.
//! A window closing by itself is not evidence of a successful capture.
use super::session;
use eframe::egui::ColorImage;
use std::{
    fs, io,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct Capture {
    path: PathBuf,
    pub(crate) input: Option<PathBuf>,
    pub(crate) review: Option<PathBuf>,
    pub(super) frame: Option<usize>,
    pub(super) layer: Option<u32>,
    started: Instant,
    status: Arc<OnceLock<Result<(), String>>>,
}

impl Capture {
    pub(crate) fn new(path: PathBuf) -> Result<Self, String> {
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("png"))
        {
            return Err(format!(
                "请给 --screenshot 指定 PNG 输出文件  {}",
                path.display()
            ));
        }
        if path.is_dir() {
            return Err(format!("截图目标是目录  {}", path.display()));
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .map_err(|e| format!("无法创建截图目录  {}  {e}", parent.display()))?;
        }
        Ok(Self {
            path,
            input: None,
            review: None,
            frame: None,
            layer: None,
            started: Instant::now(),
            status: Arc::new(OnceLock::new()),
        })
    }

    /// Accept exactly one source, regardless of the position of display switches.
    /// Never substitute a default project after an unrecognized input or bad index.
    pub(crate) fn parse(args: &[String]) -> Result<Self, String> {
        let mut it = args.iter().map(String::as_str);
        let mut shot = Self::new(PathBuf::from(
            it.next().ok_or("请给 --screenshot 指定 PNG 输出文件")?,
        ))?;
        while let Some(arg) = it.next() {
            match arg {
                "--frame" if shot.frame.is_none() => {
                    shot.frame = Some(
                        it.next()
                            .and_then(|v| v.parse().ok())
                            .ok_or("--frame 需要非负整数")?,
                    );
                }
                "--layer" if shot.layer.is_none() => {
                    shot.layer = Some(
                        it.next()
                            .and_then(|v| v.parse().ok())
                            .ok_or("--layer 需要非负整数")?,
                    );
                }
                "--review" if shot.review.is_none() => {
                    let path = it
                        .next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or("--review 需要候选目录或 gallery.json")?;
                    shot.review = Some(PathBuf::from(path));
                }
                "--compact" | "--ground" | "--detail" | "--scene" | "--curves" | "--electric"
                | "--systems" | "--examples" | "--water" | "--layers" | "--pose" | "--retime"
                | "--events" | "--post" | "--nodes" | "--queue" | "--variants" | "--ai-panel"
                | "--reference" | "--tracks" | "--sheets" | "--surfaces" => {}
                s if !s.starts_with("--") && shot.input.is_none() => {
                    let path = PathBuf::from(s);
                    if !path.extension().is_some_and(|v| {
                        v.eq_ignore_ascii_case("json") || v.eq_ignore_ascii_case("glb")
                    }) {
                        return Err(format!("截图输入应为 JSON 工程或 GLB 模型  {s}"));
                    }
                    shot.input = Some(path);
                }
                _ => return Err(format!("无法识别或重复的截图参数  {arg}")),
            }
        }
        if shot.review.is_some() {
            shot.validate_review()?;
        }
        Ok(shot)
    }

    pub(crate) fn validate_review(&self) -> Result<(), String> {
        if self.frame.is_some()
            || self.layer.is_some()
            || (self.review.is_some() && self.input.is_some())
        {
            return Err("候选画廊截图不能同时指定工程、帧或图层".into());
        }
        Ok(())
    }

    pub(crate) fn validate_project(&self, project: &super::Project) -> Result<(), String> {
        if let Some(f) = self.frame
            && !(project.first..=project.last).contains(&f)
        {
            return Err(format!(
                "--frame {f} 超出工程播放范围 {}–{}",
                project.first, project.last
            ));
        }
        if let Some(id) = self.layer
            && project.stack.get(id).is_none()
        {
            return Err(format!("工程中没有图层 --layer {id}"));
        }
        Ok(())
    }

    pub(super) fn check_view(&self, current: Option<(usize, u32)>) -> bool {
        let matches = current.is_some_and(|(frame, layer)| {
            self.frame.is_none_or(|n| n == frame) && self.layer.is_none_or(|id| id == layer)
        }) || (current.is_none() && self.frame.is_none() && self.layer.is_none());
        if !matches {
            self.status.get_or_init(|| {
                Err(format!(
                    "截图时帧或图层发生变化，已保留原文件  {}",
                    self.path.display()
                ))
            });
        }
        matches
    }

    pub(super) fn save(&self, image: &ColorImage, view: Option<(usize, u32)>) {
        if !self.check_view(view) {
            return;
        }
        self.status.get_or_init(|| {
            let w = image.width() as u32;
            let h = image.height() as u32;
            session::write_atomic(&self.path, |out| {
                let mut enc = png::Encoder::new(out, w, h);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.set_compression(png::Compression::Fast);
                if let Some((frame, layer)) = view {
                    enc.add_text_chunk("OreoFX-Frame".into(), frame.to_string())
                        .map_err(io::Error::other)?;
                    enc.add_text_chunk("OreoFX-Layer".into(), layer.to_string())
                        .map_err(io::Error::other)?;
                }
                let mut writer = enc.write_header().map_err(io::Error::other)?;
                writer
                    .write_image_data(bytemuck::cast_slice(&image.pixels))
                    .map_err(io::Error::other)?;
                writer.finish().map_err(io::Error::other)
            })
            .map_err(|e| format!("无法保存截图  {}  {e}", self.path.display()))
        });
    }

    pub(super) fn timed_out(&self) -> bool {
        if self.started.elapsed() < Duration::from_secs(60) {
            return false;
        }
        self.status
            .get_or_init(|| Err(format!("等待截图超时  {}", self.path.display())));
        true
    }

    pub(crate) fn result(&self) -> Result<(), String> {
        self.status
            .get()
            .cloned()
            .unwrap_or_else(|| Err(format!("窗口关闭前未生成截图  {}", self.path.display())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;

    fn target(name: &str) -> PathBuf {
        PathBuf::from("test-output").join(format!("screen-{}-{name}", std::process::id()))
    }

    fn parse(s: &str) -> Result<Capture, String> {
        Capture::parse(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
    }

    #[test]
    fn explicit_sources_are_not_silently_dropped_or_replaced() {
        let shot = parse("out.png --frame 9 --systems 炮塔.json --ground").unwrap();
        assert_eq!(shot.input, Some(PathBuf::from("炮塔.json")));
        assert_eq!(shot.frame, Some(9));
        for s in [
            "",
            "out.png bad.jsn",
            "out.png one.json two.glb",
            "out.png --frames 9",
            "out.png --frame",
            "out.png --frame abc",
            "out.png --frame 3 --frame 4",
            "out.png --layer -1",
            "out.png --layer 4294967296",
            "out.png --review",
            "out.png --review --ground",
            "out.png --review dir second.json",
            "out.png --review dir --frame 0",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn out_of_range_frame_or_layer_must_not_select_a_different_view() {
        let p = super::super::Project::default();
        parse(&format!("out.png --frame {}", p.first))
            .unwrap()
            .validate_project(&p)
            .unwrap();
        assert!(
            parse(&format!("out.png --frame {}", p.last + 1))
                .unwrap()
                .validate_project(&p)
                .is_err()
        );
        assert!(
            parse("out.png --layer 4294967295")
                .unwrap()
                .validate_project(&p)
                .is_err()
        );
    }

    #[test]
    fn missing_or_unsuitable_target_returns_an_error() {
        assert!(Capture::new(PathBuf::new()).is_err());
        assert!(Capture::new(target("untouched.json")).is_err());
        let parent = target("parent-file");
        fs::create_dir_all(parent.parent().unwrap()).unwrap();
        fs::write(&parent, b"prior").unwrap();
        assert!(Capture::new(parent.join("shot.png")).is_err());
        assert_eq!(fs::read(&parent).unwrap(), b"prior");
    }

    #[test]
    fn capture_propagates_late_write_failure_and_cleans_staging_file() {
        let path = target("race").join("shot.png");
        let request = Capture::new(path.clone()).unwrap();
        let waiter = request.clone();
        fs::create_dir(&path).unwrap();
        request.save(&ColorImage::filled([2, 2], Color32::RED), None);
        assert!(waiter.result().unwrap_err().contains("shot.png"));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir(&path).unwrap();
    }

    #[test]
    fn no_false_success_on_closed_window_or_timeout() {
        let mut request = Capture::new(target("timeout").join("shot.png")).unwrap();
        assert!(request.result().is_err());
        assert!(!request.timed_out());
        request.started -= Duration::from_secs(61);
        assert!(request.timed_out());
        request.save(&ColorImage::filled([1, 1], Color32::WHITE), None);
        assert!(request.result().unwrap_err().contains("超时"));
        assert!(!request.path.exists());
    }

    #[test]
    fn different_frame_or_layer_cannot_overwrite_the_approved_image() {
        let path = target("keep.png");
        for view in [Some((67, 0)), Some((40, 3)), None] {
            let mut request = Capture::new(path.clone()).unwrap();
            request.frame = Some(40);
            request.layer = Some(0);
            fs::write(&path, b"approved").unwrap();
            assert!(request.check_view(Some((40, 0))));
            request.save(&ColorImage::filled([3, 4], Color32::WHITE), view);
            assert!(request.result().is_err());
            assert_eq!(fs::read(&path).unwrap(), b"approved");
        }
    }

    #[test]
    fn atomic_capture_publishes_only_the_first_complete_frame() {
        let path = target("结果").join("图像.png");
        let request = Capture::new(path.clone()).unwrap();
        fs::write(&path, b"old").unwrap();
        request.save(&ColorImage::filled([4, 3], Color32::WHITE), Some((40, 0)));
        request.save(&ColorImage::filled([1, 2], Color32::RED), None);
        request.result().unwrap();
        assert_eq!(image::image_dimensions(&path).unwrap(), (4, 3));
    }
}
