// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::reference::Temp;
fn call(h: &Host, n: &str, a: Value) -> Value {
    h.call(n, &a).unwrap_or_else(|e| panic!("{n}: {e}")).0
}
fn host() -> (Temp, Host) {
    let temp = Temp::new();
    let h = Host::new(&temp.0, false, None).unwrap();
    call(&h, "session_info", json!({}));
    call(&h, "project_get", json!({"compact":true}));
    call(&h, "parameter_list", json!({"names":["light"]}));
    (temp, h)
}
#[test]
fn water_actions_are_transactional() {
    let (_t, h) = host();
    let create = json!({"family":"jet","seed":812,"directions":8,"liquid":{"viscosity":1.8}});
    let r = call(&h, "effect_create", create);
    assert_eq!(r["id"], 1);
    let info = call(&h, "liquid_info", json!({"frames":[0,20,44]}));
    assert!(info["samples"][2]["water_contacts"].as_u64().unwrap() > 0);
    let original = h.view().unwrap().p;
    let mut edit = json!({"operations":[{"name":"layer_update","arguments":{"id":1,"values":{"color":[190,120,70]}}}],
        "locks":["colors"],"if_revision":r["revision"]});
    let why = h.call("effect_revision", &edit).unwrap_err();
    assert!(why.contains("Protected colors"), "{why}");
    edit["locks"] = json!(["lighting", "motion", "timing", "seed"]);
    edit["layers"] = json!([1]);
    assert!(h.call("effect_revision", &edit).is_err());
    edit["layers"] = json!([0]);
    edit["dry_run"] = json!(true);
    edit["regions"] = json!([{"first":0,"last":4},{"first":5,"last":36,"channel":"alpha","rect":[0.1,0.1,0.4,0.65]}]);
    let d = call(&h, "effect_revision", edit.clone());
    assert_eq!(d["held"].as_array().unwrap().len(), 2);
    assert_eq!(h.view().unwrap().p, original);
    edit["dry_run"] = json!(false);
    let done = call(&h, "effect_revision", edit);
    assert_eq!(d["result_revision"], done["revision"]);
    let p = h.view().unwrap().p;
    assert!(p.stack.hold.is_some() && p.valid());
    let t = serde_json::to_vec(&p).unwrap();
    assert_eq!(serde_json::from_slice::<Project>(&t).unwrap(), p);
    call(&h, "effect_revision", json!({"release":true}));
    assert!(h.view().unwrap().p.stack.hold.is_none());
    call(&h, "undo", json!({}));
    assert_eq!(h.view().unwrap().p, p);
    call(&h, "undo", json!({}));
    assert_eq!(h.view().unwrap().p, original);
}
#[test]
fn combine_project_parts_no_original_writes() {
    let (root, h) = host();
    call(
        &h,
        "effect_create",
        json!({"family":"underwater","seed":5610}),
    );
    call(&h, "project_save", json!({"path":"a.json"}));
    let bytes = fs::read(root.0.join("a.json")).unwrap();
    call(&h, "effect_create", json!({"family":"splash","seed":42}));
    let combined = call(
        &h,
        "effect_combine",
        json!({"parts":[{"path":"a.json","start":4,"extend":true,"opacity":0.6,"blend":"screen"}]}),
    );
    assert_eq!(combined["inserted"][0]["id"], 2);
    assert_eq!(h.view().unwrap().p.stack.layers.len(), 2);
    let before = h.view().unwrap().p;
    assert!(
        h.call(
            "effect_combine",
            &json!({"parts":[{"path":"a.json"},{"path":"absent.json"}]})
        )
        .is_err()
    );
    assert_eq!(before, h.view().unwrap().p);
    assert_eq!(fs::read(root.0.join("a.json")).unwrap(), bytes);
}
#[test]
#[ignore = "requires a WebGPU adapter"]
fn visual_region_hold_and_rejection() {
    let (_t, h) = host();
    call(&h, "effect_create", json!({"family":"splash","seed":201}));
    let old = h.view().unwrap().p;
    let mut a = json!({"operations":[{"name":"layer_update","arguments":{"id":1,"values":{"opacity":0.2}}}],
        "regions":[{"first":5,"last":7,"rect":[0.32,0.25,0.35,0.45]}],"policy":"verify"});
    let msg = h.call("effect_revision", &a).unwrap_err();
    assert!(msg.contains("Visual check failed"), "{msg}");
    assert_eq!(old, h.view().unwrap().p);
    a["checks"] = a["regions"].clone();
    a["policy"] = json!("hold");
    let ok = call(&h, "effect_revision", a);
    assert_eq!(ok["checks"][0]["max_error"], 0.);
    assert_ne!(old, h.view().unwrap().p);
}

#[test]
fn combine_shared_emitters_travel_with_their_source_and_remain_isolated() {
    let (root, h) = host();
    fs::write(
        root.0.join("Cinder.json"),
        include_bytes!("../../../examples/Studio3/Cinder.json"),
    )
    .unwrap();
    call(
        &h,
        "effect_create",
        json!({"family":"splash","size":256,"seed":800}),
    );
    let base = h.view().unwrap().p;
    let from = json!({"parts":[{"path":"Cinder.json","component":"fire","start":1,"scale":0.65,"extend":true}]});
    let bad = json!({"parts":[{"path":"Cinder.json","layers":[0,1]}]});
    assert!(h.call("effect_combine", &bad).is_err());
    assert_eq!(h.view().unwrap().p, base);
    let r = call(&h, "effect_combine", from);
    assert_eq!(r["inserted"][0]["embedded_injectors"], 8);
    let id: u32 = read(&r["inserted"][0]["id"]).unwrap();
    let p = h.view().unwrap().p;
    assert!(p.valid() && p.stack.injectors().count() == 0);
    let Content::Effect(q) = &p.stack.layer(id).unwrap().content else {
        panic!()
    };
    assert!(q.shading.show_fire && !q.shading.show_smoke);
    assert_eq!(q.stack.injectors().count(), 8);
    let reopened: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(reopened, p);
    let mut nested = p.clone();
    let Content::Effect(e) = &mut nested.stack.layer_mut(id).unwrap().content else {
        panic!()
    };
    e.stack.layers.push(base.stack.layers[0].clone());
    assert!(!nested.valid());
}

#[test]
fn cancelling_validation_does_not_cancel_the_interactive_client() {
    let (_root, h) = host();
    let worker = Host(h.0.clone(), RequestScope::BackgroundJob);
    assert!(worker.inspecting() && h.inspecting());
    h.0.cancel.store(true, Relaxed);
    assert!(!worker.inspecting() && h.inspecting());
    h.0.closed.store(true, Relaxed);
    assert!(!worker.inspecting() && !h.inspecting());
}

#[test]
fn retime_and_transactional_sync_follow_changed_depth_and_protect_manual_work() {
    let (_root, h) = host();
    call(
        &h,
        "effect_create",
        json!({"family":"underwater","seed":712693}),
    );
    let result = call(&h, "event_apply", json!({"template":"breach","layer":1}));
    let start = result["plan"]["generated"][0]["at"].as_u64().unwrap();
    let args = json!({"operations":[{"name":"layer_update","arguments":{"id":1,"values":{"depth":0.22}}}],"sync_events":true});
    let v = call(&h, "effect_revision", args.clone());
    let now = v["synced_events"][0]["at"].as_u64().unwrap();
    assert!(now < start);
    let mut p = h.view().unwrap().p;
    let id: u32 = read(&v["synced_events"][0]["layer"]).unwrap();
    p.stretch(169).unwrap();
    let mut plan = p.stack.events.as_deref().cloned().unwrap();
    assert!(plan.modified(&p).is_empty());
    assert_eq!(plan.generated[0].at, 2 * now as usize);
    plan.bake(&mut p, false, false, &mut || true).unwrap();
    assert!(plan.generated[0].at.abs_diff(2 * now as usize) <= 1);
    p.stack.get_mut(id).unwrap().pose.opacity = 0.123;
    p.stretch(85).unwrap();
    let mut plan = p.stack.events.as_deref().cloned().unwrap();
    assert_eq!(plan.modified(&p), vec![id]);
    p.stack.remove(id).unwrap();
    let added = p.add_layer("wave", 0).unwrap();
    assert_ne!(added, id);
    let other = p.stack.layer(added).unwrap().clone();
    assert!(plan.bake(&mut p, true, false, &mut || true).is_err());
    plan.bake(&mut p, true, true, &mut || true).unwrap();
    assert_eq!(p.stack.layer(added), Some(&other));
    assert!(plan.modified(&p).is_empty());
    p.stack.remove(1).unwrap();
    assert_ne!(p.add_layer("splash", 0).unwrap(), 1);
    assert!(plan.bake(&mut p, true, true, &mut || true).is_err());
}
