// SPDX-License-Identifier: GPL-3.0-only
//! A level, self-authored RA2 map. Only cell coordinates and tile indices
//! are embedded. The engine supplies all textures and unit art locally.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::fmt::Write as _;

pub(super) const SPAWN: &str = include_str!("offline.ini");
pub(super) const PROFILE: &str = include_str!("profile.ini");

fn lines(bytes: &[u8]) -> String {
    let mut result = String::new();
    for (i, row) in STANDARD.encode(bytes).as_bytes().chunks(70).enumerate() {
        writeln!(result, "{}={}", i + 1, std::str::from_utf8(row).unwrap()).unwrap();
    }
    result
}

fn empty_overlay(byte: u8) -> String {
    // Format80: 32 blocks of one 8192-byte run, no overlay objects.
    lines(&[5, 0, 0, 32, 254, 0, 32, byte, 128].repeat(32))
}

fn cells(water: bool) -> String {
    let mut records = Vec::new();
    for y in 1u16..96 {
        for x in 1u16..96 {
            if x + y <= 48 || x + y > 144 || x.abs_diff(y) >= 48 {
                continue;
            }
            let sea = water && (61..126).contains(&(x + y)) && x.abs_diff(y) < 26;
            let (tile, sub) = if sea {
                // Temperate WaterSet's 2-by-2 tiles. Check both LandType
                // and the rendered material at runtime, even for this map.
                let variant = (x / 2 + 3 * (y / 2)) % 6;
                (314 + u32::from(variant), ((x % 2) + 2 * (y % 2)) as u8)
            } else {
                (0, 0)
            };
            records.extend(x.to_le_bytes());
            records.extend(y.to_le_bytes());
            records.extend(tile.to_le_bytes());
            records.extend([sub, 0, 0]);
        }
    }
    // One literal LZO run per map pack block, ending with the LZO EOF mark.
    let mut bytes = Vec::new();
    for block in records.chunks(8192) {
        let n = block.len();
        let mut chunk = if n <= 238 {
            vec![17 + n as u8]
        } else {
            let mut prefix = vec![0; 1 + (n - 19) / 255];
            prefix.push(((n - 19) % 255 + 1) as u8);
            prefix
        };
        chunk.extend_from_slice(block);
        chunk.extend([17, 0, 0]);
        bytes.extend((chunk.len() as u16).to_le_bytes());
        bytes.extend((n as u16).to_le_bytes());
        bytes.extend(chunk);
    }
    lines(&bytes)
}

pub(super) fn map(opt: &Options) -> String {
    let theater = if opt.terrain == "snow" {
        "SNOW"
    } else {
        "TEMPERATE"
    };
    let light = if opt.terrain == "night" {
        "0.54"
    } else {
        "1.0"
    };
    let flank = if opt.is_water() { "DLPH" } else { "MTNK" };
    let target = if opt.unit() {
        format!(
            "3=<human player>,{},256,48,48,192,Sleep,None,0,-1,0,-1,1,1\n",
            opt.target()
        )
    } else {
        String::new()
    };
    let dummy = if opt.motion == "turret" {
        "4=Computer,MTNK,256,50,51,192,Sleep,None,0,-1,0,-1,1,1\n"
    } else {
        ""
    };
    let overlays = empty_overlay(255);
    let data = empty_overlay(0);
    let pack = cells(opt.is_water());
    format!(
        "[Basic]
Name=Oreo FX instrumented basin
NewINIFormat=4
MultiplayerOnly=yes
Official=no
MinPlayer=2
MaxPlayer=2
IgnoreGlobalAITriggers=yes
FreeRadar=yes
[Map]
Theater={theater}
Size=0,0,48,48
LocalSize=2,4,44,40
[Lighting]
Ambient={light}
Red=1.0
Green=1.0
Blue=1.0
Ground=0.0
Level=0.0
[Waypoints]
0=48048
1=65065
[Units]
0=<human player>,{flank},256,43,53,192,Sleep,None,0,-1,0,-1,1,1
1=<human player>,{flank},256,53,43,192,Sleep,None,0,-1,0,-1,1,1
{target}{dummy}2=Computer,MTNK,256,65,65,192,Sleep,None,0,-1,0,-1,1,1
[OverlayPack]
{overlays}[OverlayDataPack]
{data}[IsoMapPack5]
{pack}"
    )
}

pub(super) fn stage(
    work: &Path,
    data: &Path,
    clip: &Clip,
    opt: &Options,
    ticks: &[usize],
    end: usize,
) -> Res<()> {
    let put = |name: &str, bytes: &[u8]| -> Res<()> {
        let path = work.join(name);
        fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
        new_bytes(&path, bytes)
    };
    let root = data
        .to_str()
        .ok_or("Oreo game data path must be UTF-8")?
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    let config = format!(
        "[paths]\nra2_dir = {}\nsettings_dir = \".\"\n",
        serde_json::to_string(&root).map_err(err)?
    );
    put("config.toml", config.as_bytes())?;
    put("spawn.ini", SPAWN.replace("\r\n", "\n").as_bytes())?;
    put("spawnmap.ini", map(opt).as_bytes())?;
    // Both the launcher's INI and all retail audio profiles are muted
    // before process creation. No session touches the actual user's settings.
    for name in ["VERA.INI", "RA2MD.ini"] {
        put(name, PROFILE.as_bytes())?;
    }
    let probe = json!({"protocol":1,"frames":end,"captures":ticks,"package":true,"visual":!ticks.is_empty()});
    put("studio-probe.json", probe.to_string().as_bytes())?;
    let modfile = |name: &str, bytes: &[u8]| put(&format!("Mods/OreoFX/{name}"), bytes);
    modfile("mod.ini",b"[Mod]\nName=OreoFX\nVersion=1.0\n[Files]\nArt=ofxart.ini\nRules=ofxrules.ini\n[Extensions]\nAres=yes\n")?;
    modfile("ofxart.ini", b"[#include]\n0=artmd.ini\n1=fxart.ini\n")?;
    modfile(
        "ofxrules.ini",
        b"[#include]\n0=rulesmd.ini\n1=fxrules.ini\n",
    )?;
    // The production AnimClass binder follows known rule references.
    // Registration alone leaves the animation unbound (SpawnAnim rc=3).
    // This private game accepts no player orders, so MoveFlash is unused.
    modfile(
        "fxrules.ini",
        b"[Animations]\n9000=OFXWAVE\n[General]\nMoveFlash=OFXWAVE\n",
    )?;
    let [w, h] = clip.picture;
    let n = clip.frames.len();
    let mut model_art = String::new();
    if let Some(unit) = &opt.unit_glb {
        modfile("ofxunit.glb", &unit.glb)?;
        if let Some(mask) = &unit.mask {
            modfile("ofxunit.mask.png", mask)?
        }
        model_art = format!(
            "[{}]\nModel=ofxunit.glb\nModelSize={}\nRemapable=yes\n",
            opt.target(),
            unit.size
        );
    }
    modfile("fxart.ini",format!("{model_art}[OFXWAVE]\nPicture=ofxwave.png\nPictureSize={w},{h}\nRate=900\nNormalized=no\nStart=0\nEnd={n}\nLoopCount=1\nLayer=ground\nUseNormalLight=yes\n").as_bytes())?;
    modfile("ofxwave.png", &clip.bytes)?;
    modfile("Plugins/Readback/plugin.toml",b"[plugin]\nid=\"oreofx.probe\"\napi=\"1.0\"\nversion=\"1.0.0\"\ncritical=true\n[runtime]\nsimulation=\"logic.lua\"\n")?;
    let logic = include_str!("probe.lua")
        .replace("@UNIT@", opt.target())
        .replace(
            "@MOVE@",
            &matches!(opt.motion.as_str(), "move" | "wake").to_string(),
        )
        .replace("@TURN@", &(opt.motion == "turret").to_string())
        .replace(
            "@TICKS@",
            &ticks
                .iter()
                .map(|t| format!("[{}]=true", t))
                .collect::<Vec<_>>()
                .join(","),
        )
        .replace("@FRAMES@", &n.to_string())
        .replace("@COPIES@", &opt.repeats.to_string())
        .replace("@INTERVAL@", &opt.interval.to_string())
        .replace("@ATTACH@", &opt.unit().to_string())
        .replace("@BENCH@", &ticks.is_empty().to_string());
    modfile("Plugins/Readback/logic.lua", logic.as_bytes())
}
