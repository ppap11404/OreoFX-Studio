// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn packed_fields_interpolate_at_cell_centers() {
    let grid: Vec<u8> = (0..8u8).flat_map(|i| [i * 32, 0, 32, 255]).collect();
    assert_eq!(resample(&grid, 2, 1), [112, 0, 32, 255]);
    let larger = resample(&grid, 2, 4);
    assert_eq!(larger[..4], [0, 0, 32, 255]);
    assert_eq!(larger[252..], [224, 0, 32, 255]);
}

fn fixture(grid: u32) -> Frame {
    let n = grid as usize;
    let mut packed = vec![0; bytes(grid).unwrap()];
    let mut history = vec![128; packed.len()];
    history[3..].iter_mut().step_by(4).for_each(|x| *x = 0);
    for z in n / 4..n / 2 {
        for y in n / 5..n / 2 {
            for x in n / 2..n / 2 + n / 3 {
                let base = 4 * ((z * n + y) * n + x);
                for c in 0..4 {
                    packed[base + c] = (5 * x + 3 * y + 7 * z + 29 * c) as u8;
                    history[base + c] = (11 * x + 19 * y + z + 41 * c) as u8;
                }
            }
        }
    }
    Frame { packed, history }
}

#[test]
fn embedded_clip_is_seekable_and_bounded() -> Result<()> {
    let src = fixture(16);
    let clip = Clip {
        name: "smoke.vdb".into(),
        grid: 16,
        native: false,
        frames: Arc::new(vec![Snapshot::compress(&src)?]),
    };
    let encoded = serde_json::to_vec(&clip).unwrap();
    let stored: Clip = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(stored, clip);
    assert!(clip.shares_data(&clip.clone()));
    assert!(!clip.shares_data(&stored));
    assert!(!stored.native());
    let f = stored.frame(0, 16)?;
    assert_eq!(f.packed, src.packed);
    assert_eq!(f.history, src.history);
    assert!(stored.frame(1, 16).is_err());
    assert!(stored.frame(0, 513).is_err());
    let mut wire = serde_json::to_value(&stored).unwrap();
    wire["grid"] = 0.into();
    assert!(serde_json::from_value::<Clip>(wire).is_err());
    let mut bad = Block::compress(&src.packed)?;
    assert!(bad.decompress(src.packed.len() - 1).is_err());
    assert!(bad.decompress(src.packed.len() + 1).is_err());
    bad.0.pop();
    assert!(bad.decompress(src.packed.len()).is_err());
    Ok(())
}

#[test]
#[ignore = "requires Blender Python with OpenVDB and numpy"]
fn native_openvdb_sequence_roundtrip() -> Result<()> {
    use std::fs;
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).unwrap();
    let folder = std::env::temp_dir().join(format!("OreoFX-vdb-test-{}", u64::from_le_bytes(id)));
    fs::create_dir(&folder).unwrap();
    let paths = [folder.join("体积-001.vdb"), folder.join("体积-002.vdb")];
    let src = fixture(48);
    let mut writer = Writer::new(48)?;
    writer.write(&paths[0], &src.packed, Some(&src.history))?;
    assert!(writer.write(&paths[0], &src.packed, None).is_err());
    writer.write(&paths[1], &vec![0; bytes(48)?], None)?;
    drop(writer);
    let mut progress = Vec::new();
    let clip = load_clip_with(&paths, 48, false, |i, n| {
        progress.push((i, n));
        true
    })?;
    assert_eq!(clip, load_clip_axis(&paths, 48, true)?);
    for p in paths {
        fs::remove_file(p).unwrap();
    }
    fs::remove_dir(folder).unwrap();
    assert_eq!(progress, [(0, 4), (1, 4), (2, 4), (3, 4), (4, 4)]);
    assert_eq!(clip.len(), 2);
    assert!(clip.native());
    let embedded: Clip = serde_json::from_slice(&serde_json::to_vec(&clip).unwrap()).unwrap();
    assert!(embedded.native());
    let empty = clip.frame(1, 16)?;
    assert!(empty.packed.iter().all(|&b| b == 0));
    assert!(
        empty
            .history
            .chunks_exact(4)
            .all(|v| v == [128, 128, 128, 0])
    );
    let first = clip.frame(0, 48)?;
    assert!(first.packed == src.packed && first.history == src.history);
    let resized = clip.frame(0, 32)?;
    assert!(resized.packed.iter().any(|&b| b > 0));
    assert_eq!(resized.packed.len(), bytes(32)?);
    Ok(())
}

#[test]
#[ignore = "requires Blender Python with OpenVDB and numpy"]
fn external_fields_preserve_motion_and_axis() -> Result<()> {
    use std::{fs, process::Command};
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).unwrap();
    let folder =
        std::env::temp_dir().join(format!("OreoFX-vdb-foreign-{}", u64::from_le_bytes(id)));
    fs::create_dir(&folder).unwrap();
    let output = Command::new(super::setup::interpreter()?)
        .current_dir(&folder)
        .args([
            "-I",
            "-B",
            "-X",
            "utf8",
            "-c",
            include_str!("../../tests/vdb_external.py"),
        ])
        .output()
        .map_err(|e| e.to_string())?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let files: Vec<_> = (0..3)
        .map(|i| folder.join(format!("external_{i}.vdb")))
        .collect();
    for y_up in [false, true] {
        let clip = load_clip_axis(&files, 64, y_up)?;
        assert!(!clip.native() && clip.len() == 3);
        for i in 0..3 {
            let frame = clip.frame(i, 64)?;
            let mut sum = [0.; 3];
            let mut mass = 0.;
            for (k, v) in frame.packed.chunks_exact(4).enumerate() {
                let w = f64::from(v[0]);
                for (j, value) in sum.iter_mut().enumerate() {
                    *value += ((k >> (6 * j)) & 63) as f64 * w;
                }
                mass += w;
            }
            let [x, y, z] = sum.map(|a| a / mass);
            let (up, stationary) = if y_up { (z, y) } else { (y, z) };
            let step = (i as f64 - 1.) * 64. * 0.88 / 5.25;
            assert!(
                (x - 31.5 - 2. * step).abs() < 1.
                    && (up - 31.5 - step).abs() < 1.
                    && (stationary - 31.5).abs() < 1.
            );
            let peak = |c: &[u8], offset| c[offset..].iter().step_by(4).copied().max().unwrap();
            assert!((127..=128).contains(&peak(&frame.packed, 0)));
            assert!((146..=147).contains(&peak(&frame.packed, 1)));
            assert!((89..=90).contains(&peak(&frame.history, 3)));
        }
    }
    for path in files {
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir(folder).unwrap();
    Ok(())
}
