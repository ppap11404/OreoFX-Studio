// SPDX-License-Identifier: GPL-3.0-only
//! Unit tests create only private fixtures under the test temp directory.
//! They never access a configured game installation or launch a process.
use super::*;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(storage::fresh_id("oreofx-offline-test"));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn sample() -> Clip {
    let mut image = image::RgbaImage::new(64, 64);
    for y in 8..56 {
        for x in 4..60 {
            image.put_pixel(x, y, image::Rgba([200, 210, 220, 128]));
        }
    }
    Clip {
        bytes: vec![13, 52, 100],
        size: [64, 64],
        picture: [32, 32],
        frames: (0..7).map(|_| input::Sample::measure(&image)).collect(),
        peak: 2,
        duration_ms: 233.,
        filename: "test.png".into(),
        view: 0,
        sha256: String::new(),
    }
}

#[test]
fn only_fixed_offline_options_are_accepted() {
    let valid = json!({"path":"Test.png","out":"result","terrain":"water","frames":[2,0,6]});
    spec::validate("effect_game_test", &valid, false).unwrap();
    assert!(spec::validate("effect_game_test", &valid, true).is_err());
    spec::validate(
        "game_test_info",
        &json!({"path":"result","phase":"before","preview":true}),
        true,
    )
    .unwrap();
    for key in [
        "exe", "args", "spawn", "map", "data", "plugin", "logic", "script", "cwd", "network",
        "audio",
    ] {
        let mut malicious = valid.clone();
        malicious[key] = json!("injected");
        assert!(spec::validate("effect_game_test", &malicious, false).is_err());
    }
    for invalid in [
        json!({"terrain":"own.map"}),
        json!({"mount":"unknown"}),
        json!({"repeats":4}),
        json!({"mount":"unit","repeats":2}),
        json!({"interval":1}),
        json!({"views":[0,32]}),
        json!({"frames":[3,3]}),
        json!({"frames":[360]}),
        json!({"divisor":0}),
    ] {
        assert!(Options::parse(&invalid).is_err(), "{invalid}");
    }
    for path in [
        "..",
        "../game",
        "test/../x",
        "D:/some.exe",
        r"\\network\path",
        "a:stream",
        "/outside",
        "trailing.",
    ] {
        assert!(workspace_path(path).is_err(), "{path}");
    }
    let opt = Options::parse(&valid).unwrap();
    assert_eq!(opt.ticks(&sample()), [12, 13, 15, 19, 22]);
}

#[test]
fn private_fixture_mutes_all_profiles_and_uses_only_the_supplied_clip() {
    let temp = Temp::new();
    let dir = &temp.0;
    let opt = Options::parse(&json!({"terrain":"water","mount":"unit"})).unwrap();
    let clip = sample();
    fixture::stage(
        dir,
        Path::new("D:/Example/Data"),
        &clip,
        &opt,
        &[12, 13, 15, 22],
        28,
    )
    .unwrap();
    for name in ["VERA.INI", "RA2MD.ini", "spawn.ini"] {
        let text = fs::read_to_string(dir.join(name)).unwrap();
        for key in [
            "SoundVolume=0",
            "VoiceVolume=0",
            "ScoreVolume=0",
            "MusicVolume=0",
            "InGameMusic=no",
        ] {
            assert_eq!(text.lines().filter(|s| *s == key).count(), 1);
        }
        assert!(!text.contains("Tunnel") && !text.contains("127.0.0.1"));
    }
    let plugin = fs::read_to_string(dir.join("Mods/OreoFX/Plugins/Readback/logic.lua")).unwrap();
    assert!(
        plugin.contains("vera.attach_anim") && plugin.contains("DEST") && !plugin.contains('@')
    );
    assert_eq!(
        fs::read(dir.join("Mods/OreoFX/ofxwave.png")).unwrap(),
        clip.bytes
    );
    assert_eq!(
        fs::read_to_string(dir.join("spawnmap.ini")).unwrap(),
        fixture::map(&opt)
    );
    assert_ne!(
        fixture::map(&opt),
        fixture::map(&Options::parse(&json!({"terrain":"grass"})).unwrap())
    );
    assert!(fixture::stage(dir, Path::new("D:/Example/Data"), &clip, &opt, &[], 30).is_err());
}

#[test]
fn alpha_support_compares_the_correct_anchor_and_time() {
    let c = sample();
    assert_eq!(c.frames[2].bounds, Some([4, 8, 56, 48]));
    let opt = Options::parse(&json!({"repeats":2,"interval":1})).unwrap();
    let mut a = footprint::Footprint::new(&c, &opt, Some(0), [160., 128.], 2., [320, 256]);
    assert_eq!(a.projected, 56 * 48);
    assert_eq!(a.overlap, 0);
    for y in 104..152 {
        for x in 132..188 {
            a.observe(x, y, 40., true)
        }
    }
    assert_eq!(a.iou(56 * 48), Some(1.));
    let b = footprint::Footprint::new(&c, &opt, Some(1), [160., 128.], 2., [320, 256]);
    assert_eq!(b.projected, 56 * 48 * 2);
    assert_eq!(b.iou(56 * 48), Some(0.));
    let c = footprint::Footprint::new(&c, &opt, None, [160., 128.], 2., [320, 256]);
    assert_eq!(c.iou(0), None);
}

#[test]
fn receipts_reject_incomplete_frames_wrong_triggers_and_network_runs() {
    let temp = Temp::new();
    let opt = Options::parse(&json!({})).unwrap();
    let clip = sample();
    let dir = &temp.0;
    let spawn = json!({"result":"quit","exit_code":0,"mode":"single","frames":26});
    let probe = json!({"protocol":1,"disabled":0,"faults":{},"engineFrame":26,"tick":26,
        "trace":["0 oreofx.probe terrain 2","12 oreofx.probe spawn 0"],
        "captureHashes":{"13":"1234567890abcdef"}});
    let check = |spawn: &Value, probe: &Value| {
        fs::write(dir.join("spawn_result.json"), spawn.to_string()).unwrap();
        fs::write(dir.join("studio-result.json"), probe.to_string()).unwrap();
        capture::verify(dir, &clip, &opt, &[13], 26)
    };
    new_bytes(
        &dir.join("engine.log"),
        b"offline skirmish\n[OFXWAVE] ofxwave.png: 7 frames of 32x32",
    )
    .unwrap();
    check(&spawn, &probe).unwrap();
    for (key, value) in [
        ("mode", json!("multiplayer")),
        ("frames", json!(25)),
        ("match_id", json!(1)),
    ] {
        let mut changed = spawn.clone();
        changed[key] = value;
        assert!(check(&changed, &probe).is_err());
    }
    for (key, value) in [
        ("disabled", json!(1)),
        ("captureHashes", json!({})),
        ("trace", json!(["12 oreofx.probe spawn 3"])),
    ] {
        let mut changed = probe.clone();
        changed[key] = value;
        assert!(check(&spawn, &changed).is_err());
    }
}

#[cfg(windows)]
#[test]
fn sole_test_owner_releases_on_drop() {
    let temp = Temp::new();
    let path = temp.0.join("Oreo.exe");
    let owner = engine::SoloLock::acquire(&path).unwrap();
    assert!(engine::SoloLock::acquire(&path).is_err());
    drop(owner);
    assert!(engine::SoloLock::acquire(&path).is_ok());
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
}

#[test]
fn timeout_and_cancel_are_explicit_and_logs_hide_local_directories() {
    assert_eq!(engine::stop_reason(true, Duration::from_secs(149)), None);
    assert_eq!(
        engine::stop_reason(true, Duration::from_secs(150)),
        Some("Oreo Solo timed out")
    );
    assert_eq!(
        engine::stop_reason(false, Duration::ZERO),
        Some("Cancelled")
    );
    let log = engine::scrub_log(
        "offline skirmish C:\\LocalFolder\\Solo\nconfig \\\\?\\D:\\LocalFolder\\a\nRA2 E:/LocalFolder\n[OFXWAVE] ofxwave.png: 7 frames of 32x32",
    );
    assert!(
        !log.contains("LocalFolder")
            && log.contains("offline skirmish")
            && log.contains("[OFXWAVE]")
    );
    let raw = json!({"trace":[r"Cannot open C:\LocalFolder\x","keep"],"frames":27});
    let scrubbed = engine::scrub_receipt(raw.to_string().into_bytes());
    let parsed: Value = serde_json::from_slice(&scrubbed).unwrap();
    assert_eq!(parsed["frames"], 27);
    assert_eq!(parsed["trace"][1], "keep");
    assert!(!parsed.to_string().contains("LocalFolder"));
}

#[test]
fn workspace_reports_cannot_select_arbitrary_files() {
    let temp = Temp::new();
    let root = &temp.0;
    let host = Host::new(root, false, None).unwrap();
    let dir = root.join("case");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(dir.join("D00")).unwrap();
    new_bytes(&dir.join("D00/frame-0013.png"), b"no png").unwrap();
    let report = json!({"schema":SCHEMA,"results":[{"view":0,"strongest":0,"captures":[{
        "frame":0,"phase":"sample","tick":13,"file":"../../outside","sha256":"invalid"
    }]}]});
    storage::new_json(&dir.join("report.json"), &report).unwrap();
    let result = info(&host, &json!({"path":"case","preview":true}));
    assert!(matches!(result,Err(ref msg) if msg.contains("Screenshot has changed")));
    assert!(
        info(
            &host,
            &json!({"path":"case","preview":true,"phase":"before","frame":0})
        )
        .is_err()
    );
    assert!(info(&host, &json!({"path":"../case"})).is_err());
    assert!(info(&host, &json!({"path":"case","view":32})).is_err());
    let readonly = Host::new(root, true, None).unwrap();
    assert!(
        dispatch(
            &readonly,
            "effect_game_test",
            &json!({"path":"case","out":"other"})
        )
        .is_err()
    );
    assert!(!root.join("other").exists());
}

#[test]
fn requested_views_require_safe_manifest_names_and_consistent_angles() {
    let temp = Temp::new();
    let root = &temp.0;
    let host = Host::new(root, false, None).unwrap();
    let mut report = json!({"first":0,"last":6,"size":768,"fps":30,"clockwise":true,"step":45,
        "directions":(0..8).map(|i|json!({"file":format!("D{i:02}.png"),"index":i,"angle":45*i,"offset":45*i})).collect::<Vec<_>>()});
    let path = root.join("directions.json");
    fs::write(&path, report.to_string()).unwrap();
    new_bytes(&root.join("D02.png"), b"only path resolution").unwrap();
    let views = input::inputs(&host, "directions.json", &[2]).unwrap();
    assert_eq!(views[0].view, 2);
    assert_eq!(views[0].direction.as_ref().unwrap().angle, 90.);
    assert!(input::inputs(&host, "directions.json", &[8]).is_err());
    report["directions"][2]["angle"] = json!(75);
    fs::write(&path, report.to_string()).unwrap();
    assert!(input::inputs(&host, "directions.json", &[2]).is_err());
    report["directions"][2]["angle"] = json!(90);
    report["directions"][2]["file"] = json!("../outside.png");
    fs::write(&path, report.to_string()).unwrap();
    assert!(input::inputs(&host, "directions.json", &[2]).is_err());
}
