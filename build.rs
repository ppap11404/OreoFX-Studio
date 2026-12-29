// SPDX-License-Identifier: GPL-3.0-only

#[path = "src/icon.rs"]
mod icon;
fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Builders that isolate compiler child processes can compile the same
    // generated .rc separately and pass in the versioned .res file.
    println!("cargo:rerun-if-env-changed=OREOFX_WINDOWS_RESOURCE");
    if let Some(resource) = std::env::var_os("OREOFX_WINDOWS_RESOURCE") {
        let path = std::path::PathBuf::from(resource);
        assert!(path.is_absolute() && path.is_file(), "Expected absolute path to Windows .res");
        println!("cargo:rerun-if-changed={}",path.display());
        println!("cargo:rustc-link-arg={}",path.display());
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let mut ico = vec![0u8, 0, 1, 0, 4, 0];
    let mut bitmaps = Vec::new();
    for n in [16u32, 32, 64, 128] {
        let offset = 6 + 4 * 16 + bitmaps.len() as u32;
        let stride = n.div_ceil(32) * 4;
        ico.extend_from_slice(&[n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        for x in [40 + n * n * 4 + stride * n, offset] {
            ico.extend(x.to_le_bytes());
        }
        for x in [40, n, 2 * n, 0x00200001, 0, n * n * 4, 0, 0, 0, 0] {
            bitmaps.extend(x.to_le_bytes());
        }
        for row in icon::rgba(n as usize).chunks_exact(n as usize * 4).rev() {
            for px in row.chunks_exact(4) {
                bitmaps.extend([px[2], px[1], px[0], px[3]]);
            }
        }
        bitmaps.resize(bitmaps.len() + (stride * n) as usize, 0);
    }
    ico.extend(bitmaps);
    let file = dir.join("oreofx.ico");
    std::fs::write(&file, ico).unwrap();
    winresource::WindowsResource::new()
        .set_icon(file.to_str().unwrap())
        .set("ProductName", "Oreo Workbench")
        .set(
            "FileDescription",
            "Oreo Workbench - GLB, Character Animation and Visual Effects",
        )
        .compile()
        .unwrap();
}
