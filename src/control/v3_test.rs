// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::reference::Temp;
fn call(h: &Host, n: &str, a: Value) -> Value {
    h.call(n, &a)
        .unwrap_or_else(|e| panic!("{n} failed: {e}"))
        .0
}
#[test]
fn transaction_revision_rollback_restore_and_undo() {
    let work = Temp::new();
    let h = Host::new(&work.0, false, None).unwrap();
    let orig = call(&h, "project_get", json!({}));
    let rev = &orig["revision"];
    assert!(rev.is_string());
    let checkpoint = call(
        &h,
        "project_snapshot",
        json!({"label":"初始","if_revision":rev}),
    );
    let ops = json!([
        {"name":"layer_add","arguments":{"kind":"jet"},"as":"tube"},
        {"name":"layer_pose","arguments":{"id":"$tube","position":[0.12,0.3,0]}},
        {"name":"parameter_set","arguments":{"fire":1.2}}
    ]);
    let mut a = json!({"operations":ops,"if_revision":rev});
    assert!(h.call("project_patch", &a).is_err());
    assert_eq!(h.view().unwrap().p.stack.layers.len(), 0);
    assert!(h.call("undo", &json!({})).is_err());
    a["operations"][2]["arguments"] = json!({"values":{"fire":1.2}});
    a["dry_run"] = json!(true);
    let dry = call(&h, "project_patch", a.clone());
    assert!(dry["diff"]["total"].as_u64().unwrap() > 1);
    assert_eq!(call(&h, "project_get", json!({}))["revision"], *rev);
    a["dry_run"] = json!(false);
    let result = call(&h, "project_patch", a.clone());
    assert_eq!(result["aliases"]["tube"], 1);
    assert_eq!(result["change_number"], 1);
    assert_ne!(result["revision"], *rev);
    assert_eq!(
        h.view()
            .unwrap()
            .p
            .stack
            .layer(1)
            .unwrap()
            .strip
            .pose
            .position,
        [0.12, 0.3, 0.]
    );
    assert!(h.call("project_patch", &a).unwrap_err().contains("Stale"));
    let diff = call(&h, "project_diff", json!({"from":checkpoint["path"]}));
    assert_eq!(diff, result["diff"]);
    let current = call(&h, "project_snapshot", json!({"label":"喷口"}));
    assert_eq!(call(&h, "undo", json!({}))["revision"], *rev);
    assert_eq!(h.view().unwrap().p.stack.layers.len(), 0);
    assert_eq!(call(&h, "redo", json!({}))["revision"], result["revision"]);
    assert_eq!(
        call(&h, "project_restore", json!({"id":checkpoint["id"]}))["revision"],
        *rev
    );
    let other = Host::new(&work.0, false, None).unwrap();
    let list = call(&other, "project_history", json!({}));
    assert_eq!(list["snapshots"].as_array().unwrap().len(), 2);
    assert_eq!(
        call(&other, "project_restore", json!({"id":current["id"]}))["revision"],
        result["revision"]
    );
    let restore = call(
        &other,
        "project_restore",
        json!({"path":checkpoint["path"],"group":"colors"}),
    );
    assert_eq!(restore["diff"]["total"], 0);
    assert!(
        other
            .call(
                "project_patch",
                &json!({"operations":[{"name":"project_save","arguments":{"path":"leak.json"}}]})
            )
            .is_err()
    );
    assert!(!work.path("leak.json").exists());
    let ro = Host::new(&work.0, true, None).unwrap();
    assert!(ro.call("project_patch", &a).is_err());
    assert!(ro.call("project_snapshot", &json!({})).is_err());
    let _ = call(&ro, "project_history", json!({}));
}

#[test]
fn unique_catalog_and_guarded_edits() {
    let mut names = std::collections::BTreeSet::new();
    for tool in spec::tools(false) {
        let name = tool["name"].as_str().unwrap();
        assert!(names.insert(name.to_owned()));
        if history::is_edit(name) {
            assert_eq!(tool["annotations"]["readOnlyHint"], false);
            assert!(tool["inputSchema"]["properties"]["if_revision"].is_object());
        }
    }
    assert!(
        spec::tools(true)
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == true)
    );
}

fn wait_job(h: &Host) -> Value {
    for _ in 0..2400 {
        let status = call(h, "render_status", json!({}));
        if status["state"] != "running" {
            return status;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = call(h, "render_cancel", json!({}));
    panic!("Job timed out");
}
#[test]
#[ignore = "GPU integration"]
fn queue_resume_and_recover() {
    let work = Temp::new();
    let h = Host::new(&work.0, false, None).unwrap();
    let mut scene = Project::preset(6);
    scene.last = 6;
    scene.grid = 128;
    scene.size = 256;
    storage::new_json(&work.0.join("dome.json"), &scene).unwrap();
    let plan = json!({"path":"batch","projects":["dome.json"]});
    call(&h, "render_queue", plan.clone());
    let initial = wait_job(&h);
    assert_eq!(initial["state"], "completed", "{initial}");
    let receipt = &initial["results"][0];
    drop(h);
    let h = Host::new(&work.0, false, None).unwrap();
    let status = || call(&h, "queue_status", json!({"path":"batch","verify":true}));
    assert_eq!(status()["completed"], 1);
    let resume = || {
        call(&h, "render_resume", json!({"path":"batch"}));
        wait_job(&h)
    };
    assert_eq!(resume()["skipped"], 1);
    let path = work.0.join("batch").join(receipt["path"].as_str().unwrap());
    fs::write(&path, b"partial").unwrap();
    assert_eq!(status()["pending"], 1);
    let fixed = resume();
    assert_eq!(fixed["state"], "completed", "{fixed}");
    assert_eq!(fixed["skipped"], 0);
    assert_ne!(fixed["results"][0]["path"], receipt["path"]);
    assert_eq!(fs::read(path).unwrap(), b"partial");
    assert_eq!(receipt["output"], fixed["results"][0]["output"]);
    assert_eq!(status()["completed"], 1);
    assert!(h.call("render_queue", &plan).is_err());
    assert!(
        h.call("render_resume", &json!({"path":"../batch"}))
            .is_err()
    );
}

#[test]
fn library_append_replace_and_scoped_preference() {
    let work = Temp::new();
    let h = Host::new(&work.0, false, None).unwrap();
    let list = call(&h, "module_search", json!({"count":64}));
    let cards = list["modules"].as_array().unwrap();
    assert_eq!(cards.len(), 34);
    assert_eq!(
        call(&h, "module_search", json!({"tags":["studio4"]}))["total"],
        3
    );
    assert_eq!(
        call(&h, "module_search", json!({"start":32}))["modules"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        call(&h, "module_search", json!({"tags":["studio3"]}))["total"],
        5
    );
    let orig = h.view().unwrap().p;
    for card in cards {
        let response = call(
            &h,
            "module_insert",
            json!({"id":card["id"],"mode":card["mode"],"extend":true,"dry_run":true})
                .as_object()
                .map(|m| {
                    let mut m = m.clone();
                    if card["mode"] == "replace" {
                        m.remove("extend");
                    }
                    Value::Object(m)
                })
                .unwrap(),
        );
        assert!(response["id"].is_number());
        assert_eq!(orig, h.view().unwrap().p)
    }
    let inserted = call(
        &h,
        "module_insert",
        json!({"id":"vapor7","start":6,"scale":0.8,"tint":[192,223,255]}),
    );
    assert_eq!(inserted["last"], 12);
    let id = &inserted["id"];
    let saved = call(
        &h,
        "module_save",
        json!({"title":"临时测试","tags":["wave"],"layer":id}),
    );
    call(
        &h,
        "project_patch",
        json!({"operations":[{"name":"module_insert","arguments":{"id":saved["id"],"start":2,"duration":11},"as":"wave"},{"name":"layer_update","arguments":{"id":"$wave","strip":{"name":"副波"}}}]}),
    );
    assert_eq!(h.view().unwrap().p.stack.layers.len(), 2);
    let record = call(
        &h,
        "experience_write",
        json!({"scope":"wave","title":"节奏","note":"仅限白烟","module":saved["id"],"settings":{"frames":7}}),
    );
    let other = Host::new(&work.0, false, None).unwrap();
    assert_eq!(
        call(&other, "experience_search", json!({"scope":"muzzle"}))["total"],
        0
    );
    assert_eq!(
        call(&other, "experience_search", json!({"scope":"wave"}))["total"],
        1
    );
    let patch = json!({"action":"update","id":record["id"],"revision":record["revision"],"note":"编辑后的内容"});
    let change = call(&other, "experience_write", patch.clone());
    assert!(h.call("experience_write", &patch).is_err());
    call(
        &h,
        "experience_write",
        json!({"action":"delete","id":record["id"],"revision":change["revision"]}),
    );
    assert_eq!(call(&other, "experience_search", json!({}))["total"], 0);
}

#[test]
#[ignore = "GPU integration"]
fn search_apply_refine_and_roundtrip() {
    let temp = Temp::new();
    let h = Host::new(&temp.0, false, None).unwrap();
    call(&h, "project_create", json!({"preset":6}));
    call(
        &h,
        "project_patch",
        json!({"operations":[
            {"name":"timeline_set","arguments":{"last":24}},
            {"name":"parameter_set","arguments":{"values":{"zoom":0.52}}}
        ]}),
    );
    let initial = h.view().unwrap().p;
    let rev = call(&h, "project_get", json!({}))["revision"].clone();
    let bad = |a: Value| assert!(h.call("optimize_parameters", &a).is_err());
    bad(json!({"path":"none","count":0,"targets":{"peak_frame":8}}));
    bad(json!({"path":"none","targets":{"size":2}}));
    bad(
        json!({"path":"none","targets":{"width_px":128},"bounds":{"zoom":[0.3,1.5]},"locks":["zoom"]}),
    );
    bad(json!({"path":"none","targets":{"samples":[{"frame":200,"fire":0.1}]}}));
    bad(json!({"path":"none","targets":{"width_px":128},"bounds":{"smoke@500":[70,110]}}));
    assert!(!temp.path("none").exists());
    call(
        &h,
        "optimize_parameters",
        json!({"path":"fit","count":4,"rounds":2,"keep":3,"verify":1,"draft":true,
       "width":96,"samples":6,"bounds":{"zoom":[0.38,1.5]},"targets":{"width_px":initial.size as f64*0.62,"samples":[{"frame":19,"brightness":{"value":0.5,"tolerance":0.5,"weight":0.1}}]}}),
    );
    let job = wait_job(&h);
    assert_eq!(job["state"], "completed", "{job}");
    assert_eq!(h.view().unwrap().p, initial);
    let list = call(&h, "review_get", json!({"path":"fit"}));
    let cards = list["items"].as_array().unwrap();
    assert!(cards.len() >= 5, "{}", &job);
    assert!(list["trend"][1].as_f64() >= list["trend"][0].as_f64());
    assert!(cards[0]["verified"] == true, "{job}");
    let id = cards
        .iter()
        .find(|c| {
            c["changes"]["zoom"]
                .as_f64()
                .is_some_and(|z| (z - 0.52).abs() > 0.02)
        })
        .unwrap()["id"]
        .clone();
    let detail = call(
        &h,
        "review_get",
        json!({"path":"fit","id":id,"detail":true,"animation":true,"format":"apng"}),
    );
    assert_eq!(
        detail["metrics"]["target_errors"].as_array().unwrap().len(),
        2
    );
    let (report, gif) = h
        .call(
            "review_compare",
            &json!({"path":"fit","ids":["v001",id],"animation":true,"difference":true}),
        )
        .unwrap();
    assert!(motion::is_gif(&gif.unwrap()));
    assert!(report["premultiplied_mae"].as_f64().unwrap() > 0.);
    call(
        &h,
        "review_submit",
        json!({"path":"fit","id":id,"action":"select","tags":["smaller"],"against":"v001","note":"缩小范围"}),
    );
    assert_eq!(
        call(&h, "review_get", json!({"path":"fit","image":false}))["choice"],
        id
    );
    call(&h, "parameter_set", json!({"values":{"zoom":0.77}}));
    assert!(h.call("candidate_apply", &json!({"path":"fit"})).is_err());
    assert!(
        h.call(
            "candidate_apply",
            &json!({"path":"fit","allow_changed":true,"if_revision":rev})
        )
        .is_err()
    );
    assert_eq!(
        call(&h, "candidate_apply", json!({"path":"fit","dry_run":true}))["stale"],
        true
    );
    call(&h, "undo", json!({}));
    let applied = call(
        &h,
        "candidate_apply",
        json!({"path":"fit","if_revision":rev}),
    );
    assert_eq!(applied["id"], id);
    let chosen = h.view().unwrap().p;
    assert_eq!(chosen.flame, initial.flame);
    assert_ne!(chosen.zoom, initial.zoom);
    call(
        &h,
        "refine_candidate",
        json!({"from":"fit","path":"smaller","count":2,"width":96,"samples":3,"rounds":1}),
    );
    let refined = wait_job(&h);
    assert_eq!(refined["state"], "completed", "{refined}");
    assert!(
        crate::editor::load_project(&temp.path("smaller/v001.json"))
            .unwrap()
            .zoom
            < chosen.zoom
    );
    call(&h, "undo", json!({}));
    assert_eq!(h.view().unwrap().p, initial);
    let h2 = Host::new(&temp.0, true, None).unwrap();
    assert_eq!(
        call(&h2, "review_get", json!({"path":"fit","image":false}))["choice"],
        id
    );
    assert!(h2.call("candidate_apply", &json!({"path":"fit"})).is_err());
}

#[test]
fn aliases_never_retarget_reused_ids_and_camera_groups_are_complete() {
    let temp = Temp::new();
    let h = Host::new(&temp.0, false, None).unwrap();
    let before = h.view().unwrap().p;
    for remove in [
        json!({"name":"layer_remove","arguments":{"id":"$old"}}),
        json!({"name":"project_create","arguments":{"preset":0}}),
    ] {
        let steps = json!({"operations":[
            {"name":"layer_add","arguments":{"kind":"jet"},"as":"old"},
            remove,
            {"name":"layer_add","arguments":{"kind":"jet"},"as":"new"},
            {"name":"layer_update","arguments":{"id":"$old","values":{"radius":1}}}
        ]});
        assert!(
            h.call("project_patch", &steps)
                .unwrap_err()
                .contains("alias")
        );
        assert_eq!(h.view().unwrap().p, before);
    }
    let snap = call(&h, "project_snapshot", json!({}))["id"].clone();
    call(
        &h,
        "rotation_set",
        json!({"focus":0.42,"pitch":31.,"faces":8,"view":2}),
    );
    call(&h, "project_restore", json!({"id":snap,"group":"camera"}));
    assert_eq!(h.view().unwrap().p.scene, before.scene);
    call(&h, "parameter_set", json!({"values":{"seed":123}}));
    let m = call(&h, "module_save", json!({"title":"seeded","layer":0}));
    let layer = call(&h, "module_insert", json!({"id":m["id"]}));
    assert_eq!(
        h.view()
            .unwrap()
            .p
            .stack
            .get(layer["id"].as_u64().unwrap() as u32)
            .unwrap()
            .seed,
        123
    );
    let files = call(
        &h,
        "workspace_list",
        json!({"directory":"OreoFX-Library/modules","count":1}),
    );
    assert!(files["files"][0].as_str().unwrap().ends_with(".json"));
    assert!(
        h.call("workspace_list", &json!({"directory":"../"}))
            .is_err()
    );
    let compact = call(&h, "project_get", json!({"compact":true}));
    assert_eq!(
        compact["revision"],
        call(&h, "project_get", json!({}))["revision"]
    );
    assert_eq!(
        call(&h, "parameter_list", json!({"names":["fire","seed"]}))
            .as_object()
            .unwrap()
            .len(),
        2
    );
    assert!(
        h.call("parameter_list", &json!({"names":["typo"]}))
            .is_err()
    );
    assert_eq!(
        call(&h, "session_info", json!({}))["tools"],
        spec::tools(false).len()
    );
}
#[test]
#[ignore = "GPU integration"]
fn targeted_layer_controls_and_stale_refinement() {
    let temp = Temp::new();
    let h = Host::new(&temp.0, false, None).unwrap();
    call(&h, "project_create", json!({"preset":1}));
    call(&h, "simulation_set", json!({"grid":128}));
    call(
        &h,
        "timeline_set",
        json!({"frames":20,"last":19,"size":256}),
    );
    let id = call(&h, "layer_add", json!({"kind":"orb"}))["id"].clone();
    let baseline = h.view().unwrap().p;
    let mut a = json!({"layer":id,"measure_layer":true,"targets":{"width_px":140,"center_x_px":110},"count":4,"rounds":1,"constraints":{"max_flicker":1.},"samples":4,"width":96,"path":"scale","bounds":{"zoom":[0.6,1.]}});
    assert!(
        h.call("optimize_parameters", &a)
            .unwrap_err()
            .contains("camera")
    );
    a.as_object_mut().unwrap().remove("bounds");
    call(&h, "optimize_parameters", a);
    let status = wait_job(&h);
    assert_eq!(status["state"], "completed", "{status}");
    let read = || call(&h, "review_get", json!({"path":"scale","image":false}));
    let gallery = read();
    assert_eq!(gallery["items"][0]["stats"]["diagnosed_frames"], 20);
    assert!(gallery["items"][0]["changes"].get("pose.scale").is_some());
    assert!(gallery["items"][0]["changes"].get("pose.shift_x").is_some());
    let extents = gallery["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["stats"]["width_px"].as_f64().unwrap() as usize)
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        extents.len() > 1,
        "expected visible range changes, got {extents:?}"
    );
    assert_eq!(h.view().unwrap().p, baseline);
    let pick = &gallery["choice"];
    for action in ["select", "reject"] {
        call(
            &h,
            "review_submit",
            json!({"action":action,"path":"scale","id":pick}),
        );
    }
    assert_ne!(read()["choice"], *pick);
    call(&h, "project_create", json!({"preset":6}));
    let other = h.view().unwrap().p;
    call(
        &h,
        "refine_candidate",
        json!({"from":"scale","path":"second","samples":3,"count":2,"width":96}),
    );
    assert_eq!(wait_job(&h)["state"], "completed");
    assert!(
        h.call("candidate_apply", &json!({"path":"second"}))
            .is_err()
    );
    assert_eq!(h.view().unwrap().p, other);
    call(
        &h,
        "optimize_parameters",
        json!({"path":"limits","count":2,"rounds":1,"verify":0,"width":80,"samples":3,"constraints":{"min_width_px":20000}}),
    );
    assert_eq!(wait_job(&h)["state"], "completed");
    let info = call(
        &h,
        "candidate_apply",
        json!({"path":"limits","dry_run":true}),
    );
    assert_eq!(info["passed"], false);
    assert_eq!(info["all_met"], false);
    assert!(
        h.call("candidate_apply", &json!({"path":"limits"}))
            .unwrap_err()
            .contains("No passing")
    );
    assert_eq!(h.view().unwrap().p, other);
    call(
        &h,
        "candidate_apply",
        json!({"path":"limits","id":info["id"]}),
    );
}

#[test]
#[ignore = "GPU integration"]
fn cancelled_queue_restarts_from_verified_frames_only() {
    // A process restart cannot rely on the old GPU or the in-memory job.
    let work = Temp::new();
    let h = Host::new(&work.0, false, None).unwrap();
    let mut p = Project::preset(0);
    p.grid = 128;
    p.size = 384;
    p.last = 47;
    p.zoom = 0.72;
    storage::new_json(&work.path("partial.json"), &p).unwrap();
    let job = call(
        &h,
        "render_queue",
        json!({"path":"renders","projects":["partial.json"],"checkpoint":true}),
    );
    let start = std::time::Instant::now();
    loop {
        let s = call(&h, "render_status", json!({"job":job["job"]}));
        assert_eq!(s["state"], "running", "{s}");
        if int(&s, "frame", 0) >= 4 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(2));
    }
    call(&h, "render_cancel", json!({"job":job["job"]}));
    let done = wait_job(&h);
    assert_eq!(done["state"], "cancelled", "{done}");
    drop(h);
    let shard = fs::read_dir(work.path("renders/.frames"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut cached = fs::read_dir(shard)
        .unwrap()
        .map(|x| x.unwrap().path())
        .filter(|p| p.extension().is_some_and(|v| v == "ofxc"))
        .collect::<Vec<_>>();
    cached.sort();
    assert!(cached.len() >= 3);
    // A valid image from a different output time, and a truncated file.
    let wrong = fs::read(&cached[1]).unwrap();
    fs::write(&cached[0], &wrong).unwrap();
    fs::write(&cached[1], b"truncated").unwrap();
    let h = Host::new(&work.0, false, None).unwrap();
    let state = || call(&h, "queue_status", json!({"path":"renders","verify":true}));
    assert_eq!(state()["pending"], 1);
    call(&h, "render_resume", json!({"path":"renders"}));
    let result = wait_job(&h);
    assert_eq!(result["state"], "completed", "{result}");
    assert_eq!(result["results"][0]["reused_frames"], cached.len() - 2);
    assert_eq!(state()["completed"], 1);
    assert_eq!(fs::read(&cached[0]).unwrap(), wrong);
    assert_eq!(fs::read(&cached[1]).unwrap(), b"truncated");
    assert!(cached[2..].iter().all(|p| !p.exists()));
    call(&h, "project_open", json!({"path":"partial.json"}));
    let file = format!("renders/{}", result["results"][0]["path"].as_str().unwrap());
    let decoded = call(
        &h,
        "export_validate",
        json!({"path":file,"compare_project":true,"expected":{"frames":48}}),
    );
    assert_eq!(decoded["comparison"]["changed_pixels"], 0);
    p.seed += 1;
    fs::write(work.path("partial.json"), serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(state()["pending"], 1);
}

#[test]
#[ignore = "GPU integration"]
fn seven_frame_module_has_visible_onset_and_faint_tail() {
    let temp = Temp::new();
    let h = Host::new(&temp.0, false, None).unwrap();
    call(&h, "project_create", json!({"preset":0}));
    call(
        &h,
        "timeline_set",
        json!({"frames":8,"first":0,"last":6,"size":768}),
    );
    call(&h, "module_insert", json!({"id":"vapor7"}));
    call(
        &h,
        "layer_update",
        json!({"id":0,"strip":{"enabled":false}}),
    );
    let r = call(
        &h,
        "analyze_quality",
        json!({"width":256,"expect_fade":true}),
    );
    assert_eq!(r["visible"], 7, "{r}");
    assert_eq!(r["clipped"], false);
    assert!(r["tail_ratio"].as_f64().unwrap() < 0.055);
    assert_eq!(r["peak_frame"], 2);
    let options = json!({"frames":[0,2,5],"width":96,"background":[21,40,55]});
    let (response, data) = h.call("preview_sheet", &options).unwrap();
    let image = image::load_from_memory(&data.unwrap())
        .unwrap()
        .into_rgba8();
    assert!(image.pixels().all(|px| px[3] == 255));
    assert_eq!(image.get_pixel(0, 0).0, [21, 40, 55, 255]);
    let mut raw = options.clone();
    raw.as_object_mut().unwrap().remove("background");
    let (other, data) = h.call("preview_sheet", &raw).unwrap();
    assert_eq!(response["frames"], other["frames"]);
    assert!(
        image::load_from_memory(&data.unwrap())
            .unwrap()
            .into_rgba8()
            .pixels()
            .any(|px| px[3] == 0)
    );
}

pub(crate) fn render_review_fixture(work: &Temp) -> PathBuf {
    let h = Host::new(&work.0, false, None).unwrap();
    call(&h, "project_create", json!({"preset":6}));
    call(&h, "simulation_set", json!({"grid":128}));
    call(&h, "timeline_set", json!({"first":2,"last":15,"size":256}));
    call(
        &h,
        "generate_variants",
        json!({"path":"review","count":3,"samples":5,"width":96,"bounds":{"zoom":[0.64,1.07]}}),
    );
    let status = wait_job(&h);
    assert_eq!(status["state"], "completed", "{status}");
    work.path("review/gallery.json")
}
