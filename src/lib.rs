// SPDX-License-Identifier: GPL-3.0-only
// Oreo FX Studio - volumetric sprite editor
// Copyright (C) 2026 Oreo FX Studio contributors
//
// This program is free software. You may redistribute and modify it under
// version 3 of the GNU General Public License, as published by the Free
// Software Foundation. This program comes without any warranty. See the
// LICENSE file or https://www.gnu.org/licenses/gpl-3.0.html for details.

mod control;
pub use control::cli;
mod animation;
mod batch;
mod bench;
mod cues;
mod colliders;
mod simulation;
mod fx_render;
mod fracture;
mod editor;
mod electric;
mod environment;
mod field;
mod finish;
mod fluid;
mod gallery;
mod gpu;
mod graph;
mod ground;
mod icon;
mod layers;
mod liquid;
mod mesh;
mod orb;
mod output;
mod particles;
mod post;
mod preserve;
mod procedural;
mod project;
mod reference;
mod render_test;
mod review;
#[cfg(test)]
mod scene_test;
mod sequence;
mod sparks;
mod timing;
mod vdb;
mod worker;
use std::path::PathBuf;
pub fn start() {
    let log = std::env::temp_dir().join("OreoFX-Studio.log");
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::fs::write(&log, info.to_string());
        eprintln!("{info}");
    }));
    if let Err(e) = run() {
        eprintln!("{e}");
        let _ = std::fs::write(std::env::temp_dir().join("OreoFX-Studio.log"), &e);
        if std::env::args_os().len() == 1 {
            rfd::MessageDialog::new()
                .set_title("Oreo 素材工作台")
                .set_description(e)
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
        std::process::exit(1)
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|s| {
        s.starts_with("--")
            && !matches!(
                s.as_str(),
                "--test"
                    | "--scene"
                    | "--electric"
                    | "--ai-panel"
                    | "--screenshot"
                    | "--compact"
                    | "--review"
            )
    }) {
        return control::run(&args[1..]);
    }
    if args.get(1).map(String::as_str) == Some("--test") {
        return render_test::run();
    }
    let shot = if args.get(1).map(String::as_str) == Some("--screenshot") {
        args.get(2).map(PathBuf::from)
    } else {
        None
    };
    let review = if let Some(pos) = args.iter().position(|s| s == "--review") {
        Some(PathBuf::from(
            args.get(pos + 1)
                .ok_or("Specify a review folder or gallery.json")?,
        ))
    } else {
        args.get(if shot.is_some() { 3 } else { 1 })
            .map(PathBuf::from)
            .filter(|p| {
                p.file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case(review::FILE))
                    && p.parent()
                        .and_then(|d| d.canonicalize().ok())
                        .is_some_and(|d| review::Gallery::load(&d).is_ok())
            })
    };
    let explicit = if review.is_none()
        && let Some(file) = args.get(if shot.is_some() { 3 } else { 1 }).filter(|s| {
            [".json", ".glb"]
                .iter()
                .any(|ext| s.to_lowercase().ends_with(ext))
        }) {
        let file = std::path::absolute(file).map_err(|e| e.to_string())?;
        let p = if editor::workbench::drag_kind(&file).is_some() {
            editor::workbench::from_path(&file)?
        } else {
            editor::load_project(&file)?
        };
        Some((file, p))
    } else {
        None
    };
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size(if args.iter().any(|s| s == "--compact") {
            [980., 600.]
        } else {
            [1280., 850.]
        })
        .with_min_inner_size([980., 600.])
        .with_icon(eframe::egui::IconData {
            rgba: icon::rgba(64),
            width: 64,
            height: 64,
        });
    let opts = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        concat!("Oreo 素材工作台  ·  ", env!("CARGO_PKG_VERSION")),
        opts,
        Box::new(move |cc| {
            let mut app = editor::Editor::launch(&cc.egui_ctx, shot, explicit);
            if let Some(path) = review {
                app.open_review(&path);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| e.to_string())
}
