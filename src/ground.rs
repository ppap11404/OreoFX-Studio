// SPDX-License-Identifier: GPL-3.0-only

//! Screen-space RA2 ground reference. This is painted behind the preview only.
use eframe::egui::*;

pub fn game_side(pixels: u32) -> u32 {
    pixels / 2
}

fn cell(view: Vec2, game: Vec2) -> Vec2 {
    vec2(60., 30.) * (view.x / game.x).min(view.y / game.y)
}

// Lines of constant tile coordinates form a diamond lattice around the anchor.
pub fn draw(painter: &Painter, rect: Rect, game: Vec2, bg: Color32) {
    let canvas = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let step = cell(rect.size(), game);
    let c = rect.center();
    let light = bg.r() as u32 + bg.g() as u32 + bg.b() as u32 > 470;
    let line = if light {
        Color32::from_black_alpha(79)
    } else {
        Color32::from_white_alpha(55)
    };
    let accent = if light {
        Color32::from_rgb(15, 92, 80)
    } else {
        Color32::from_rgb(95, 215, 185)
    };
    let half = rect.width() * 0.5;
    let count = (rect.height() / step.y * 0.5 + half / step.x).ceil() as i32;
    for i in -count..count {
        let y = c.y + (i as f32 + 0.5) * step.y;
        for sign in [-1., 1.] {
            let delta = half * sign * 0.5;
            canvas.line_segment(
                [pos2(c.x - half, y - delta), pos2(c.x + half, y + delta)],
                Stroke::new(1., line),
            );
        }
    }
    let dx = vec2(step.x * 0.5, 0.);
    let dy = vec2(0., step.y * 0.5);
    canvas.add(Shape::convex_polygon(
        vec![c - dy, c + dx, c + dy, c - dx],
        accent.gamma_multiply(0.14),
        Stroke::new(1.6, accent),
    ));
    canvas.circle_filled(c, 2.4, accent);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_picture_size() {
        for n in crate::project::SIZES {
            let game = game_side(n);
            assert_eq!(
                cell(Vec2::splat(n as f32), Vec2::splat(game as f32)),
                vec2(120., 60.)
            );
            assert!(
                crate::output::config(std::path::Path::new("a.png"), n)
                    .ends_with(&format!("={game},{game}"))
            );
        }
        assert_eq!(cell(vec2(300., 150.), vec2(600., 300.)), vec2(30., 15.));
    }
}
