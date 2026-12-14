// SPDX-License-Identifier: GPL-3.0-only

pub fn rgba(n: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(n * n * 4);
    for row in 0..n {
        for col in 0..n {
            let x = (col as f32 + 0.5) * 2. / n as f32 - 1.;
            let y = (row as f32 + 0.5) * 2. / n as f32 - 1.;
            let d = (x.abs() - 0.7).max(0.).hypot((y.abs() - 0.7).max(0.));
            let a = (x + 0.04).atan2(y);
            let r = x.hypot(y - 0.03);
            let edge = 0.46 + 0.21 * (5. * a + 3.2 * r).sin() + 0.073 * (9. * a + 2.).cos();
            let color = if d > 0.29 {
                [0, 0, 0, 0]
            } else if r < edge * 0.41 + 0.045 {
                [255, 238, 178, 255]
            } else if r < edge {
                [255, 163, 69, 255]
            } else if r < 0.72 - 0.067 * (5. * a).sin() {
                [219, 76, 35, 255]
            } else {
                [24, 27, 33, 255]
            };
            bytes.extend_from_slice(&color);
        }
    }
    bytes
}
