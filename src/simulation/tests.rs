// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn project(v: Value) -> Project {
    let s: System = serde_json::from_value(v).unwrap();
    compile(&s).unwrap();
    let mut p = Project::default();
    p.simulation = Some(Arc::new(s));
    p
}
fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1.0e-5, "expected {b}, got {a}");
}
fn inspect(p: &Project, name: &str, args: Value) -> Value {
    query(p, name, &args, &mut || true).unwrap()
}

#[test]
fn public_example_is_executable_and_produces_children() {
    let p = project(vocabulary()["example"].clone());
    assert!(p.valid());
    let events = inspect(&p, "event_trace", json!({"event":"collision","last":40}));
    assert!(events["total"].as_u64().unwrap() >= 8);
    let t = events["events"][0]["frame"].as_u64().unwrap() as usize;
    let state = snapshot(&p, t).unwrap();
    assert!(
        state
            .particles
            .iter()
            .any(|q| q.parent != 0 && q.emitter == 1)
    );
    let save = serde_json::to_vec(&p).unwrap();
    let q: Project = serde_json::from_slice(&save).unwrap();
    assert_eq!(p.simulation, q.simulation);
    let graph = serde_json::to_value(&q.simulation).unwrap();
    assert_eq!(
        inspect(
            &p,
            "simulation_compare",
            json!({"other":graph,"first":0,"last":40})
        )["same"],
        true
    );
}

#[test]
fn typed_programs_ordered_stages_and_swizzle_assignment() {
    let p = project(json!({
        "attributes":{"hot":false,"temp":10,"turns":{"type":"int","default":0},"trail_color":[0,0,0],"fog":0},
        "parameters":{"force":0},
        "system_spawn":[{"op":"set","target":"system.force","value":0.25}],
        "system_update":[{"op":"add","target":"system.force","value":0.125}],
        "modules":{"cool":[{"op":"add","target":"temp","value":-2},{"op":"set","target":"hot","value":"temp > 6"}]},
        "emitters":[{"name":"x","life":12,"variables":{"warm":1.0},
            "emitter_spawn":[{"op":"set","target":"emitter.position","value":[1,2,3]}],
            "emitter_update":[{"op":"add","target":"emitter.warm","value":1}],
            "spawn":[{"op":"set","target":"velocity.x","value":"system.force"},
                     {"op":"set","target":"color.rgb","value":[1,2,3]}],
            "update":[
                {"op":"call","module":"cool"},
                {"op":"set","target":"trail_color","value":"color.bgr * 2"},
                {"op":"force","value":[0,"system.force","emitter.warm"]},
                {"op":"add","target":"turns","value":1.2},
                {"op":"set","target":"color.a","value":"if(hot,1,0)"},
                {"op":"set","target":"fog","value":"length(velocity)"}],
            "after":[{"op":"mul","target":"size","value":2,"when":"!hot"}]
        }]
    }));
    let a = snapshot(&p, 1).unwrap();
    let q = &a.particles[0];
    assert_eq!(q.value("hot").x, 1.);
    assert_eq!(q.value("turns").x, 1.);
    assert_eq!(q.value("trail_color"), Vec4::new(6., 4., 2., 0.));
    assert_eq!(q.pos, Vec3::new(1.375, 2.5, 6.));
    close(q.value("fog").x, q.vel.length());
    let b = snapshot(&p, 2).unwrap();
    let q = &b.particles[0];
    assert_eq!(q.value("hot").x, 0.);
    assert_eq!(q.value("turns").x, 2.);
    assert_eq!(q.color.w, 0.);
    close(q.size, 0.02);
    let item = inspect(&p, "particle_inspect", json!({"id":1,"frame":2}));
    assert_eq!(item["particles"][0]["attributes"]["hot"], false);
    assert_eq!(item["particles"][0]["attributes"]["turns"], 2);
    assert_eq!(
        inspect(&p, "particle_trace", json!({"id":1,"last":5}))["total"],
        6
    );
}

#[test]
fn malformed_graphs_rejected_before_simulation() {
    let fails = |v: Value| {
        let parsed = serde_json::from_value::<System>(v.clone());
        assert!(
            parsed.is_err() || compile(&parsed.unwrap()).is_err(),
            "accepted {v}"
        );
    };
    for op in [
        json!({"op":"set","target":"id","value":5}),
        json!({"op":"set","target":"temperature","value":"std::system(\"touch x\")"}),
        json!({"op":"call","module":"missing"}),
        json!({"op":"emit","event":"birth"}),
        json!({"op":"set","target":"position","value":"vec4(1,2,3,4)"}),
        json!({"op":"add","target":"speed","value":0.02}),
        json!({"op":"set","target":"size","value":"rand(1,2,3)","when":false}),
        json!({"op":"set","target":"position.yxz","value":[1,2,3]}),
        json!({"op":"set","target":"position.w","value":1}),
        json!({"op":"set","target":"color","value":"1..3"}),
        json!({"op":"set","target":"color","value":"1e40"}),
        json!({"op":"set","target":"color","value":"0 ? 3 : 4"}),
        json!({"op":"set","target":"color","value":"(".repeat(150)+"1"+&")".repeat(150)}),
        json!({"op":"kill","value":0}),
        json!({"op":"set","target":"color.x","value":"velocity.yz"}),
        json!({"op":"force","value":"normalize(car)"}),
    ] {
        fails(json!({"emitters":[{"spawn":[op]}]}));
    }
    fails(json!({"attributes":{"position":[0,0,0]}}));
    fails(json!({"modules":{"unseen":[{"op":"call","module":"unseen"}]}}));
    fails(json!({"max_particles":262145}));
    fails(json!({"emitters":[{},{}]}));
    fails(json!({"emitters":[{"name":"orphan","source":"missing","on":"birth"}]}));
    fails(json!({"emitters":[{"on":"not_declared"}]}));
    fails(json!({"emitters":[{"update":vec![json!({"op":"emit","event":"x"});257]}]}));
    fails(
        json!({"emitters":[{"update":[{"op":"set","target":"hot","value":42}]}],"attributes":{"hot":true}}),
    );
    fails(json!({"system_update":[{"op":"kill"}]}));
    fails(json!({"signals":[{"event":"custom","attributes":{"temp":0}}]}));
    fails(
        json!({"parameters":{"cool":12},"emitters":[{"spawn":[{"op":"set","target":"system.cool","value":0}]}]}),
    );
}
#[test]
fn indexed_parent_ordinals_and_per_particle_water_events() {
    let p = project(json!({
    "colliders":[{"shape":"water","center":[0,-0.2,0],"material":13}],
    "attributes":{"charge":0,"wet":false},
    "emitters":[
        {"name":"shell","count":3,"life":6,"points":[[-0.1,0,0],[0,0,0],[0.1,0,0]],
            "velocities":[[0,-0.3,0],[0,-0.1,0],[0,-0.2,0]],"sizes":[0.01,0.02,0.03],"collide":true,
            "spawn":[{"op":"set","target":"charge","value":"index+1"}],
            "collision":[{"op":"set","target":"wet","value":"water"}]},
        {"name":"splash","on":"water","source":"shell","count":2,"life":10,
            "inherit_attributes":true,"align_normal":true,"direction":[0,1,0],"spread":0,"speed":0.01},
        {"name":"mist","on":"death","source":"shell","delay":2,"life":3}
    ]}));
    let ids = inspect(&p, "event_trace", json!({"event":"water","last":4}));
    assert_eq!(ids["total"], 3, "{ids}");
    assert_eq!(ids["events"][0]["material"], 13);
    assert_eq!(ids["events"][0]["attributes"]["wet"], true);
    let q = snapshot(&p, 2).unwrap();
    assert_eq!(q.particles.len(), 9);
    for drop in q.particles.iter().filter(|q| q.emitter == 1) {
        assert_eq!(drop.value("charge").x, drop.parent as f32);
        assert_eq!(drop.normal, Vec3::Y);
        close(drop.vel.y, 0.01);
        assert_eq!(drop.depth, 1);
    }
    let smoke = snapshot(&p, 8).unwrap();
    assert_eq!(smoke.particles.iter().filter(|q| q.emitter == 2).count(), 3);
    let ev = inspect(
        &p,
        "event_trace",
        json!({"id":2,"event":"birth","emitter":"mist","last":9}),
    );
    assert_eq!(ev["total"], 1);
}
#[test]
fn events_bounded_merge_and_resume_even_with_a_cycle() {
    let p = project(json!({
        "max_depth":3,"max_events":16,"merge_distance":0.01,
        "emitters":[{"name":"first","count":20},{"name":"relay","on":"birth","count":2}]
    }));
    let r = snapshot(&p, 0).unwrap();
    assert_eq!(r.particles.len(), 24);
    assert!(r.profile.merged_events >= 20);
    let chain = project(json!({
        "max_depth":3,"max_events":16,
        "emitters":[{"name":"first"},{"name":"relay","on":"birth","count":1}]
    }));
    let r = snapshot(&chain, 0).unwrap();
    assert_eq!(r.particles.len(), 4);
    assert_eq!(r.particles.last().unwrap().depth, 3);
    assert_eq!(r.profile.depth_limited, 1);
    let q = project(json!({"max_particles":9,"max_events":3,"emitters":[{"count":12}]}));
    let validation = inspect(&q, "simulation_validate", json!({"last":2}));
    assert_eq!(validation["valid"], false);
    assert_eq!(validation["frames"][0]["dropped_events"], 6);
    assert_eq!(validation["frames"][0]["dropped_particles"], 3);
}

#[test]
fn swept_peer_collision_transfers_momentum() {
    let p = project(json!({
        "emitters":[{"count":2,"peers":true,"size":0.02,"bounce":1,
            "points":[[-0.1,0,0],[0.1,0,0]],"velocities":[[0.2,0,0],[-0.2,0,0]]}]
    }));
    let s = snapshot(&p, 1).unwrap();
    let a = &s.particles[0];
    let b = &s.particles[1];
    assert_eq!(s.profile.peer_hits, 1);
    assert!(a.pos.x < 0. && b.pos.x > 0.);
    close(a.vel.x, -0.2);
    close(b.vel.x, 0.2);
    assert_eq!(s.events.iter().filter(|e| e.event == "peer").count(), 2);
    let later = snapshot(&p, 2).unwrap();
    assert_eq!(later.profile.peer_hits, 0);
}

#[test]
fn checkpoint_replay_camera_independence_and_seed_invalidation() {
    let mut p = project(json!({
        "backend":"cpu","emitters":[{"count":240,"duration":7,"period":12,"life":25,"life_spread":0.2,
            "shape":"hemisphere","radius":0.1,"speed":0.02,"trail":11,"turbulence":0.002,"drag":0.03,
            "update":[{"op":"add","target":"spin.x","value":"rand(frame)*0.02"}]}]
    }));
    let expected = inspect(&p, "particle_inspect", json!({"frame":31,"path":true}));
    let _ = snapshot(&p, 53).unwrap();
    let _ = snapshot(&p, 3).unwrap();
    p.yaw = 180.;
    p.zoom = 2.;
    p.size = 768;
    let replay = inspect(&p, "particle_inspect", json!({"frame":31,"path":true}));
    assert_eq!(expected["particles"], replay["particles"]);
    runtime::forget(&p);
    let cold = inspect(&p, "particle_inspect", json!({"frame":31,"path":true}));
    assert_eq!(cold["particles"], replay["particles"]);
    p.seed += 1;
    let new = inspect(&p, "particle_inspect", json!({"frame":31,"path":true}));
    assert_ne!(cold["particles"], new["particles"]);
    assert!(snapshot_active(&p, 55, &mut || false).is_err());
    assert!(snapshot(&p, p.frames).is_err());
}

#[test]
fn custom_field_channel_invalidates_cached_prefix() {
    use crate::field::{Channels, GridChannel, GridKey, Injection};
    let mut p = project(json!({
        "attributes":{"gust":[0,0,0]},
        "emitters":[{"update":[
            {"op":"sample","target":"gust","channel":"wind"},
            {"op":"add","target":"velocity","value":"gust"}]}]
    }));
    let field = |speed: f32| {
        let v = [speed, 0., 0.].repeat(8usize.pow(3));
        let ch = GridChannel {
            grid: 8,
            components: 3,
            source: "test".into(),
            stamp: None,
            injection: Injection::None,
            gain: 1.,
            hold: true,
            keys: vec![GridKey::new(0, &v).unwrap()],
        };
        Arc::new(Channels::new(BTreeMap::from([("wind".into(), ch)])).unwrap())
    };
    p.channels = Some(field(0.01));
    close(snapshot(&p, 4).unwrap().particles[0].pos.x, 0.1);
    p.channels = Some(field(-0.01));
    close(snapshot(&p, 4).unwrap().particles[0].pos.x, -0.1);
}
#[test]
fn external_signal_and_bounded_children_keep_payloads() {
    let p = project(json!({
        "signals":[{"frame":3,"event":"fire","position":[1,0,0],"attributes":{"heat":1200}}],
        "attributes":{"heat":0},
        "emitters":[{"name":"round","on":"fire","inherit_attributes":true,
            "update":[{"op":"add","target":"heat","value":-75},{"op":"emit","event":"cool","when":"heat==900"}]},
            {"name":"smoke","source":"round","on":"cool","delay":1,"inherit_attributes":true}]
    }));
    let a = snapshot(&p, 8).unwrap();
    assert_eq!(a.particles.len(), 2);
    close(a.particles[1].pos.x, 1.);
    close(a.particles[1].value("heat").x, 900.);
    assert_eq!(a.particles[0].id, a.particles[1].parent);
    let b = inspect(&p, "event_trace", json!({"event":"cool","last":10}));
    assert_eq!(b["events"][0]["frame"], 7);
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_bytecode_parity_with_cpu_reference() {
    let ops = json!([
        {"op":"set","target":"w","value":"normalize(velocity + vec3(0.01,-0.02,0.005))"},
        {"op":"add","target":"velocity","value":"cross(w,vec3(0,1,0))*0.003"},
        {"op":"set","target":"color.rgb","value":"abs(w.zyx) * mix(0.5,1,rand(frame))"},
        {"op":"set","target":"color.a","value":"smoothstep(0.0, 1.0, 1-t)"},
        {"op":"set","target":"lit","value":"dot(w,vec3(0,1,0)) > 0.05 && !water"},
        {"op":"add","target":"angle","value":"vec3(sin(age),cos(t),rand(-0.08,0.08))*0.15"},
        {"op":"add","target":"turns","value":"round(abs(velocity.x)*10)+1"},
        {"op":"set","target":"range","value":["floor(age/2)","step(0.5,t)"]},
        {"op":"set","target":"fog","value":"noise(position*5)+saturate(length(velocity))"},
        {"op":"set","target":"spin","value":"clamp(w*0.01,-0.4,0.4)","when":"lit || age<4"},
        {"op":"set","target":"size","value":"pow(0.1,2)*sqrt(1-t)"},
        {"op":"set","target":"heat","value":"if(lit,log(exp(0.1)),fract(rand()))"},
        {"op":"emit","event":"aging","when":"age==3 && index%64==0"},
        {"op":"kill","when":"age>=5 && index%9==0"}
    ]);
    let p = project(json!({
        "backend":"gpu","seed":493,
        "attributes":{"w":[0,0,0],"fog":0.0,"lit":false,"turns":{"type":"int"},"heat":0.0,"range":[0.0,0.0]},
        "emitters":[
            {"name":"sparks","count":2048,"shape":"sphere","radius":0.03,"life":12,"speed":0.018,
                "turbulence":0.001,"drag":0.04,"gravity":[0,-0.002,0],"trail":4,"update":ops},
            {"name":"signal","on":"aging","source":"sparks","count":1,"life":8,"inherit_attributes":true}
        ]
    }));
    let state = snapshot(&p, 2).unwrap();
    assert_eq!(state.profile.backend, "gpu");
    assert_eq!(state.profile.gpu_particles, 2048);
    assert!(state.profile.dispatches > 0);
    assert!(state.profile.fallback.is_none());
    let mut other = p.simulation.as_deref().unwrap().clone();
    other.backend = Backend::Cpu;
    let diff = inspect(
        &p,
        "simulation_compare",
        json!({"other":other,"first":0,"last":8,"tolerance":0.0003}),
    );
    assert_eq!(diff["same"], true, "{diff:#}");
    let final_state = snapshot(&p, 8).unwrap();
    assert_eq!(
        final_state
            .particles
            .iter()
            .filter(|q| q.emitter == 1)
            .count(),
        32
    );
    let live = final_state.particles.len();
    runtime::forget(&p);
    assert_eq!(snapshot(&p, 8).unwrap().particles.len(), live);
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_large_batches_preserve_index_and_screen_independence() {
    let mut p = project(json!({
        "backend":"gpu","max_particles":120000,"max_events":32000,
        "emitters":[{"name":"dots","count":115000,"life":4,"shape":"ring","radius":0.3,
            "speed":0.1,"gravity":[0,-0.001,0],"update":[{"op":"add","target":"angle.x","value":0.05}]}]
    }));
    let snap = snapshot(&p, 2).unwrap();
    assert_eq!(snap.particles.len(), 115_000);
    assert!(snap.profile.dispatches >= 2);
    assert_eq!(snap.profile.motion_dispatches, 0);
    assert_eq!(snap.profile.gpu_particles, 115_000);
    for i in [0, 1, 127, 128, 1024, 104857, 104858, 114999] {
        let q = &snap.particles[i];
        close(q.angle.x, 0.1);
        close(q.pos.y, -0.003);
        close(Vec3::new(q.pos.x, 0., q.pos.z).length(), 0.5);
        assert_eq!(q.index, i);
        assert_eq!(q.id as usize, i + 1);
    }
    p.zoom = 8.;
    p.yaw = 45.;
    assert!(Arc::ptr_eq(&snap, &snapshot(&p, 2).unwrap()));
}

#[test]
fn settling_under_gravity_does_not_spam_impact_effects() {
    let p = project(json!({
        "colliders":[{"shape":"plane","bounce":0.82}],
        "emitters":[{"life":94,"position":[0,-0.24,0],"gravity":[0,-0.0037,0],
            "bounce":0.45,"friction":0.29,"drag":0.029,"collide":true}]
    }));
    let ev = inspect(&p, "event_trace", json!({"event":"collision","last":90}));
    let n = ev["total"].as_u64().unwrap();
    assert!((2..=6).contains(&n), "{ev:#}");
    let snap = snapshot(&p, 90).unwrap();
    close(snap.particles[0].vel.y, 0.);
    close(snap.particles[0].pos.y, -0.375);
    assert_eq!(snap.particles[0].hits, n as u32);
}

#[test]
fn editor_keyframes_in_frame_local_age_and_lifetime_domains() {
    let timeline =
        json!([{"frame":0,"percent":0,"ease":"Linear"},{"frame":10,"percent":100,"ease":"Smooth"}]);
    let p = project(json!({
        "curves":{
            "global":timeline,
            "local":{"clock":"local","keys":timeline},
            "age":{"clock":"age","keys":timeline},
            "fade":{"clock":"life","keys":timeline}
        },
        "attributes":{"who":[0,0,0,0],"elapsed":0},
        "emitters":[{"start":3,"duration":3,"count":3,"life":5,
            "emitter_update":[{"op":"set","target":"emitter.position.x","value":"curve.local"}],
            "update":[
                {"op":"set","target":"who","value":["curve.global","curve.local","curve.age","curve.fade"]},
                {"op":"set","target":"elapsed","value":"fps*seconds"}]}]
    }));
    let f = snapshot(&p, 6).unwrap();
    let q = &f.particles[1];
    close(q.pos.x, 0.1);
    assert!(q.value("who").distance(Vec4::new(0.6, 0.3, 0.2, 0.5)) < 1e-6);
    close(q.value("elapsed").x, 6.);
    let sys = p.simulation.as_ref().unwrap();
    assert_eq!(sys.particle_width("who"), Some(4));
    assert_eq!(sys.particle_width("position"), Some(3));
    assert_eq!(sys.particle_width("elapsed"), Some(1));
    assert_eq!(sys.particle_width("invalid"), None);
    let mut copy = sys.as_ref().clone();
    copy.system_update =
        serde_json::from_value(json!([{"op":"set","target":"curve.global","value":42}])).unwrap();
    assert!(!copy.valid());
}
#[test]
fn unrelated_events_cannot_starve_an_active_source() {
    let p = project(json!({
        "max_events":1,
        "emitters":[{"name":"wide","count":16},{"name":"seed","life":2},
            {"name":"react","on":"birth","source":"seed","count":1}]
    }));
    let f = snapshot(&p, 0).unwrap();
    assert_eq!(f.particles.len(), 18);
    assert_eq!(f.particles[17].parent, 17);
    assert_eq!(f.profile.truncated_records, 17);
    let check = inspect(&p, "simulation_validate", json!({"frame":0}));
    assert_eq!(check["valid"], true);
    assert_eq!(check["frames"][0]["warnings"][0], "event_log_truncated");
    let trace = inspect(&p, "particle_trace", json!({"id":17,"last":4}));
    assert_eq!(trace["death"]["frame"], 2);
}
#[test]
fn modules_validate_unused_system_and_emitter_templates() {
    let p = project(json!({
        "parameters":{"accel":1},
        "modules":{
            "up":[{"op":"add","target":"system.accel","value":0.25}],
            "spawn_more":[{"op":"set","target":"emitter.rate","value":"system.accel"}],
            "particle":[{"op":"force","value":[0,"system.accel",0]}]
        }
    }));
    assert!(p.valid());
}
#[test]
fn library_checks_each_local_layout_once_and_actual_calls_stay_strict() {
    let mut source = json!({
        "parameters":{"pulse":0.5},
        "modules":{
            "burst":[{"op":"add","target":"velocity.x","value":"emitter.force"}],
            "controller":[{"op":"mul","target":"emitter.force","value":0.95}],
            "global":[{"op":"set","target":"system.pulse","value":0.25}]
        },
        "emitters":[
            {"name":"no_local"},
            {"name":"wrong_type","variables":{"force":false}},
            {"name":"turret","variables":{"force":0.002}}
        ]
    });
    let check = |s: &Value| compile(&serde_json::from_value(s.clone()).unwrap());
    let cost = check(&source).unwrap()["instructions"].clone();
    assert!(cost.as_u64().unwrap() > 0);
    source["emitters"].as_array_mut().unwrap().reverse();
    assert_eq!(check(&source).unwrap()["instructions"], cost);
    for i in 3..96 {
        source["emitters"].as_array_mut().unwrap().push(json!({
            "name":format!("repeat_{i}"),"variables":{"force":i}
        }));
    }
    assert_eq!(check(&source).unwrap()["instructions"], cost);
    let call = json!([{"op":"call","module":"burst"}]);
    source["emitters"][0]["update"] = call.clone();
    source["emitters"][0]["emitter_update"] = json!([{"op":"call","module":"controller"}]);
    assert!(check(&source).is_ok());
    source["emitters"][1]["update"] = call.clone();
    assert!(check(&source).unwrap_err().contains("wrong_type"));
    source["emitters"][1]["update"] = json!([]);
    source["emitters"][2]["update"] = call;
    assert!(check(&source).unwrap_err().contains("no_local"));
}

#[test]
fn unused_template_cannot_combine_incompatible_emitter_scopes() {
    let graph: System = serde_json::from_value(json!({
        "emitters":[
            {"name":"a","variables":{"thrust":0.04}},
            {"name":"b","variables":{"angle_bias":0.7}}
        ],
        "modules":{"apply":[
            {"op":"add","target":"velocity.x","value":"emitter.thrust"},
            {"op":"add","target":"angle.y","value":"emitter.angle_bias"}
        ]}
    }))
    .unwrap();
    assert!(compile(&graph).unwrap_err().contains("Unknown variable"));
}
#[test]
fn compare_detects_identity_and_event_payloads() {
    let p = project(json!({"emitters":[{"life":2}]}));
    let args = json!({"other":{"emitters":[{"name":"second","life":2}]},"first":1,"last":1});
    assert_eq!(inspect(&p, "simulation_compare", args)["same"], false);
    let args = json!({"other":{"emitters":[{"life":2,"position":[0.2,0,0]}]},"frame":2});
    let report = inspect(&p, "simulation_compare", args);
    assert_eq!(report["same"], false);
    assert!(
        report["frames"][0]["delta"]["max_event_error"]
            .as_f64()
            .unwrap()
            > 0.1
    );
}

#[test]
fn diagnostics_distinguish_no_update_and_tiny_auto_systems() {
    let p = project(json!({"emitters":[{"life":3}]}));
    let a = snapshot(&p, 0).unwrap();
    assert_eq!(a.profile.requested_backend, Backend::Auto);
    assert_eq!(a.profile.backend_reason, "auto_small");
    assert_eq!(a.profile.update_backend, "no_update");
    assert_eq!(a.profile.gpu_transfer_bytes, 0);
    assert_eq!(a.profile.dispatches, 0);
    let b = snapshot(&p, 1).unwrap();
    assert_eq!(b.profile.update_backend, "cpu");
    assert_eq!(b.profile.host_phase_us, b.profile.advance_us);
    assert_eq!(b.profile.cpu_particles, 1);
    let c = snapshot(&p, 3).unwrap();
    assert_eq!(c.profile.deaths, 1);
    assert_eq!(c.profile.update_backend, "no_update");
}
#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_interpreter_corner_cases_timelines_and_repeatable_seek() {
    let update = json!([
        {"op":"set","target":"branch","value":"index <= 4 || ((index>7) && index!=10)"},
        {"op":"set","target":"color.rg","value":["0 / 0","sqrt(-5)"]},
        {"op":"set","target":"color.ba","value":["abs(sign(-1))","curve.fade"]},
        {"op":"set","target":"small","value":"normalize(vec3(1e-18,0,0))"},
        {"op":"set","target":"zero","value":"normalize(vec3(0,0,0))"},
        {"op":"set","target":"v","value":"vec4(atan2(0,0), min(2,3), ceil(-1.4), sign(0))"},
        {"op":"add","target":"v","value":"vec4(2^3,(-2)^3,pow(-4,0.5),round(2.5))"},
        {"op":"mul","target":"v.xy","value":"vec2(0.02,0.03)"},
        {"op":"min","target":"v.z","value":0},
        {"op":"max","target":"v.w","value":1},
        {"op":"set","target":"vec","value":"vec3(velocity.z,velocity.x,velocity.y)"},
        {"op":"set","target":"dir","value":"normalize(vec + 0.005)*normalize(2)"},
        {"op":"add","target":"angle","value":"dir*0.01","when":"!branch && age >= 1"},
        {"op":"force","value":"vec3(0.0003*curve.fade,0,fps*seconds*0.00001)"},
        {"op":"emit","event":"rare","when":"branch && age==4"}
    ]);
    let p = project(json!({
        "backend":"gpu","seed":12345,
        "curves":{"fade":{"clock":"life","keys":[{"frame":0,"ease":"Bezier","handles":[0.2,0.4,0.7,0.93],"percent":100},{"frame":10,"ease":"Hold","percent":0}]}},
        "attributes":{"branch":false,"small":[0,0,0],"zero":[0,0,0],"v":[0,0,0,0],"vec":[0,0,0],"dir":[0,0,0]},
        "emitters":[{"name":"repeat","count":155,"duration":5,"period":6,"shape":"cone","speed":0.04,
            "spread":12,"radius":0.01,"life":15,"update":update,"trail":6}]
    }));
    let mut cpu = p.simulation.as_deref().unwrap().clone();
    cpu.backend = Backend::Cpu;
    let comp = inspect(
        &p,
        "simulation_compare",
        json!({"other":cpu,"last":23,"tolerance":0.0001}),
    );
    assert_eq!(comp["same"], true, "{comp:#}");
    let a = snapshot(&p, 18).unwrap();
    assert!(a.profile.gpu_transfer_bytes > 0 && a.profile.gpu_particles > 0);
    assert_eq!(a.profile.update_backend, "gpu");
    assert_eq!(a.profile.cpu_particles, 0);
    assert_eq!(
        a.profile.host_phase_us + a.profile.gpu_us,
        a.profile.advance_us
    );
    assert!(!a.profile.device.is_empty());
    close(a.particles[0].value("dir").truncate().length(), 1.);
    let digest = |s: &Snapshot| {
        let mut d = vec![];
        for q in &s.particles {
            d.extend([q.id, q.parent, q.emitter as u32, q.index as u32]);
            for v in q.path.iter().chain([&q.pos, &q.vel, &q.angle, &q.spin]) {
                d.extend(v.to_array().map(f32::to_bits));
            }
            for v in q.attrs.iter().chain([&q.color]) {
                d.extend(v.to_array().map(f32::to_bits));
            }
        }
        (d, serde_json::to_vec(&s.events).unwrap())
    };
    let expected = digest(&a);
    let _ = snapshot(&p, 1).unwrap();
    let _ = snapshot(&p, 27).unwrap();
    assert_eq!(digest(&snapshot(&p, 18).unwrap()), expected);
    runtime::forget(&p);
    let cold = snapshot(&p, 18).unwrap();
    assert_eq!(digest(&cold), expected);
}

#[test]
fn auto_evaluates_live_work_and_bytecode_instead_of_emission_quotas() {
    let ops = vec![json!({"op":"add","target":"angle.x","value":0.01}); 12];
    let p = project(json!({
        "emitters":[
            {"name":"short","count":8192,"life":1,"update":ops},
            {"name":"long","count":8192,"life":6,"duration":800,"update":ops},
            {"name":"simple","count":8192,"life":6,"update":[{"op":"set","target":"size","value":0.5}]}
        ]
    }));
    let f = snapshot(&p, 2).unwrap();
    assert_eq!(f.profile.cpu_particles, 8192 + 21);
    assert_eq!(f.profile.update_backend, "cpu");
    assert_eq!(f.profile.backend_reason, "auto_simple");
    assert_eq!(f.profile.gpu_particles, 0);
    assert_eq!(f.profile.dispatches, 0);
    assert!(f.profile.device.is_empty());
    assert!(f.profile.fallback.is_none());
    let r = inspect(&p, "performance_profile", json!({"first":0,"last":2}));
    assert_eq!(r["sampled_budget_drops"], 0);
    // 8,203 excess births at F0. At F1 the 8,192 deaths leave no room
    // for that frame's ten additional birth records.
    assert_eq!(r["truncated_event_records"], 8213);
    assert_eq!(r["sampled_gpu_transfer_bytes"], 0);
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_auto_is_per_live_emitter_including_short_event_chains() {
    let ops = vec![json!({"op":"add","target":"angle.x","value":0.01}); 12];
    let p = project(json!({
        "max_events":32768,
        "emitters":[
            {"name":"burst","count":4,"life":4},
            {"name":"rays","count":2048,"on":"birth","source":"burst","life":3,"update":ops},
            {"name":"early","count":1,"life":1,"update":ops}
        ]
    }));
    let first = snapshot(&p, 0).unwrap();
    assert_eq!(first.profile.update_backend, "no_update");
    assert!(first.profile.device.is_empty());
    let mixed = snapshot(&p, 1).unwrap();
    assert_eq!(mixed.profile.update_backend, "mixed");
    assert_eq!(mixed.profile.backend_reason, "auto_mixed");
    assert_eq!(mixed.profile.cpu_particles, 4);
    assert_eq!(mixed.profile.gpu_particles, 8192);
    assert_eq!(mixed.profile.dispatches, 1);
    assert!(mixed.profile.fallback.is_none());
    close(mixed.particles[4].angle.x, 0.12);
    let cpu = snapshot(&p, 3).unwrap();
    assert_eq!(cpu.profile.update_backend, "cpu");
    assert_eq!(cpu.profile.cpu_particles, 4);
    assert_eq!(cpu.profile.dispatches, 0);
    let r = inspect(&p, "performance_profile", json!({"first":0,"last":3}));
    assert_eq!(r["sampled_gpu_particles"], 16_384);
    assert_eq!(r["sampled_cpu_particles"], 12);
    assert_eq!(r["sampled_dispatches"], 2);
    assert_eq!(r["sampled_fallback_frames"], 0);
    assert_eq!(
        r["sampled_gpu_transfer_bytes"],
        (64 + 16 * 48 + 32 * 14 * 8192) * 2
    );
}

#[test]
fn documented_water_impact_and_keyframe_examples_are_executable() {
    let doc = include_str!("../../docs/SIMULATION.md");
    let mut blocks = doc.split("```json").skip(1).map(|s| {
        let (body, _) = s.split_once("```").unwrap();
        project(serde_json::from_str(body).unwrap())
    });
    let water = blocks.next().unwrap();
    let events = inspect(&water, "event_trace", json!({"event":"boil","last":30}));
    assert_eq!(events["total"], 24);
    assert_eq!(events["sampled_budget_drops"], 0);
    assert!(
        events["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|ev| ev["attributes"]["wet"] == true)
    );
    let sparks = blocks.next().unwrap();
    let part = inspect(&sparks, "particle_inspect", json!({"frame":15,"limit":1}));
    close(
        part["emitter_variables"]["embers"]["rate"]
            .as_f64()
            .unwrap() as f32,
        2.0,
    );
    let f = snapshot(&sparks, 15).unwrap();
    assert!(f.particles[0].color.w < f.particles.last().unwrap().color.w);
}

// A sphere can touch both walls in a single frame. A one-hit integrator
// would end up beyond the second wall at frame 1 and alternate escapes.
fn corridor(velocity: f32, penetration: f32) -> Project {
    project(json!({
        "backend":"cpu",
        "colliders":[
            {"shape":"plane","center":[0,0,0],"bounce":1.0},
            {"shape":"plane","center":[0,0.2,0],"normal":[0,-1,0],"bounce":1.0}
        ],
        "emitters":[{"name":"shot","size":0.01,"position":[0,0.1,0],"velocity":[0,velocity,0],
            "collide":true,"penetration":penetration,"bounce":1.0}]
    }))
}
#[test]
fn remaining_time_after_each_impact_never_moves_through_the_other_wall() {
    let p = corridor(-0.42, 0.);
    let mut n = 0;
    for f in 1..=24 {
        let s = snapshot(&p, f).unwrap();
        let q = &s.particles[0];
        let phase = (0.09f32 - f as f32 * 0.42).rem_euclid(0.36);
        let y = 0.19 - (phase - 0.18).abs();
        assert!((q.pos.y - y).abs() < 0.0002, "F{f} {} vs {y}", q.pos.y);
        assert!((0.01..=0.19).contains(&q.pos.y));
        close(q.vel.y.abs(), 0.42);
        assert!((2..=3).contains(&s.profile.collisions));
        assert_eq!(s.profile.world_sweeps, s.profile.collisions + 1);
        assert_eq!(s.profile.contact_limit, 0);
        for ev in &s.events {
            assert_eq!(ev.event, "collision");
            assert_eq!(ev.collider, Some(n % 2));
            close(ev.velocity[1], -0.42 * ev.normal[1]);
            close(ev.position[1], 0.10 - ev.normal[1] * 0.09);
            n += 1;
        }
        assert_eq!(q.hits as usize, n);
    }
    let r = inspect(&p, "simulation_validate", json!({"last":4}));
    for row in r["frames"].as_array().unwrap() {
        assert_eq!(row["possible_penetrations"], 0);
        assert_eq!(row["warnings"], json!([]));
    }
}

#[test]
fn repeated_impact_budget_holds_last_safe_center_and_reports_it() {
    let s = snapshot(&corridor(-3., 0.), 1).unwrap();
    assert_eq!(s.profile.contact_limit, 1);
    assert_eq!(s.profile.world_sweeps, contacts::MAX_IMPACTS);
    assert_eq!(s.profile.collisions, contacts::MAX_IMPACTS);
    let q = &s.particles[0];
    close(q.pos.y, 0.19);
    close(q.vel.y, -3.);
    assert_eq!(q.pos.to_array(), s.events.last().unwrap().position);
}

#[test]
fn validation_distinguishes_pass_through_overlaps_tunneling_and_driven_contacts() {
    let legal = inspect(
        &corridor(-0.42, 1.),
        "simulation_validate",
        json!({"frame":1}),
    );
    assert_eq!(legal["sampled_possible_penetrations"], 0);
    assert_eq!(legal["frames"][0]["intentional_pass_through"], 1);
    assert_eq!(legal["frames"][0]["warnings"], json!([]));
    let p = project(json!({
    "backend":"cpu",
    "colliders":[{"shape":"sphere","radius":0.05,"center":[0,0,0]}],
    "emitters":[
        {"name":"inside","position":[0,0,0],"size":0.1,"collide":true},
        {"name":"teleport","position":[-0.1,0,0],"collide":true,
            "after":[{"op":"set","target":"position.x","value":0.1}]},
        {"name":"skim","position":[0.059,0,0],"size":0.01,"collide":true}
    ]}));
    let r = inspect(&p, "simulation_validate", json!({"last":1}));
    assert_eq!(r["valid"], true);
    assert_eq!(r["frames"][0]["newborn_exempt"], 3);
    assert_eq!(r["frames"][1]["penetration_ids"], json!([1, 2, 3]), "{r:#}");
    assert_eq!(r["frames"][1]["possible_tunneling"], 1);
    assert_eq!(r["frames"][1]["centers_inside"], 1);
    assert_eq!(r["warning_frames"]["possible_penetration"], 1);
    let mut accelerated = corridor(-0.12, 0.);
    Arc::make_mut(accelerated.simulation.as_mut().unwrap()).emitters[0].bounce = 1.5;
    let r = inspect(&accelerated, "simulation_validate", json!({"frame":1}));
    let e = &r["frames"][0]["energy"];
    assert_eq!(e["driven_gains"], 1);
    assert_eq!(e["passive_gains"], 0);
    assert_eq!(r["frames"][0]["warnings"], json!([]));
}

#[test]
fn validation_aggregates_energy_and_limits_even_outside_the_returned_page() {
    let p = project(json!({
        "attributes":{"mass":1000000.0},
        "emitters":[
            {"name":"overflow","velocity":[5,0,0]},
            {"name":"invalid","after":[{"op":"set","target":"energy","value":-2}]}
        ]
    }));
    let r = inspect(&p, "simulation_validate", json!({"last":3,"limit":1}));
    assert_eq!(r["sampled_peak_total_kinetic"], 12500000.);
    assert_eq!(r["warning_frames"]["negative_energy"], 3);
    assert_eq!(r["warning_frames"]["energy_range"], 4);
    assert_eq!(r["frames"][0]["energy"]["ids"], json!([1]));
    let r = inspect(
        &corridor(-3., 0.),
        "simulation_validate",
        json!({"frame":1}),
    );
    assert_eq!(r["warning_frames"]["contact_limit"], 1);
    assert_eq!(r["contact_limit"], 1);
}

fn peer_cloud(count: usize, density: f32) -> Vec<[f32; 4]> {
    let r = (count as f32 / density).cbrt();
    (0..count as u32)
        .map(|i| {
            let f = |j| (vm::unit(i * 3 + j + 1u32) - 0.5) * r;
            [f(0), f(1), f(2), 0.]
        })
        .collect()
}

#[test]
fn peer_reference_covers_all_neighbors_in_coordinate_then_id_order() {
    let mut v = peer_cloud(514, 0.35);
    v.extend_from_slice(&[
        [0.; 4],
        [-1., 0., 1., 0.],
        [-1.0001, 0., 1., 0.],
        [1., 0., 1., 0.],
    ]);
    let pairs = contacts::cpu_candidates(&v, 1., &mut || true).unwrap();
    for (i, &p) in v.iter().enumerate() {
        let mut expected = Vec::new();
        for (j, q) in v[..i].iter().enumerate() {
            let d = Vec3::from_slice(q).floor() - Vec3::from_slice(&p).floor();
            if d.abs().max_element() <= 1. {
                let cell = (d + Vec3::ONE).dot(Vec3::new(9., 3., 1.)) as u32;
                expected.push((cell << 18) | j as u32);
            }
        }
        expected.sort_unstable();
        assert_eq!(pairs.row(i), expected, "row {i}");
    }
}

#[test]
fn peer_cpu_rejects_overfull_regions_and_cancellation() {
    let cloud = vec![[0.; 4]; 2829];
    assert!(
        contacts::cpu_candidates(&cloud, 1., &mut || false)
            .err()
            .unwrap()
            .contains("cancelled")
    );
    assert_eq!(
        contacts::cpu_candidates(&cloud, 1., &mut || true)
            .err()
            .unwrap(),
        contacts::PAIR_BUDGET
    );
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_peer_hash_agrees_for_sparse_dense_boundaries_and_aliased_buckets() {
    let mut dense = peer_cloud(207, 0.5);
    dense.extend(vec![[0.; 4]; 384]);
    let mut boundary = Vec::new();
    for x in -6..=6 {
        for z in -6..=6 {
            boundary.extend([
                [x as f32, -0.0000001, z as f32, 0.],
                [x as f32, 0., z as f32, 0.],
            ]);
        }
    }
    boundary.extend([
        [-1e10, -1e10, 0., 0.],
        [-1e11, -1e9, 0., 0.],
        [1e10, 1e10, 1e10, 0.],
    ]);
    for (sums, scale) in [
        (dense, 1.),
        (boundary, 1.),
        (peer_cloud(16385, 0.04), 1.217),
        (peer_cloud(257, 0.01), 0.9),
        (peer_cloud(2, 0.01), 0.25),
    ] {
        let expected = contacts::cpu_candidates(&sums, scale, &mut || true).unwrap();
        for _ in 0..3 {
            let gpu = kernel::candidates(&sums, scale).unwrap().unwrap();
            assert_eq!(
                gpu.readbacks,
                1 + (expected.keys.len() > 4 * sums.len()) as usize
            );
            assert_eq!(gpu.pairs.rows.len(), sums.len());
            assert_eq!(gpu.pairs.keys.len(), expected.keys.len());
            for i in 0..sums.len() {
                assert_eq!(
                    gpu.pairs.row(i),
                    expected.row(i),
                    "n={}, row {i}",
                    sums.len()
                );
            }
        }
    }
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_peer_budget_fails_closed_without_resetting_the_adapter() {
    assert!(
        kernel::candidates(&vec![[0.; 4]; 2829], 1.)
            .unwrap()
            .is_none()
    );
    let mut two_cells = vec![[0.; 4]; 1415];
    two_cells.extend(vec![[1., 0., 0., 0.]; 1415]);
    assert!(kernel::candidates(&two_cells, 1.).unwrap().is_none());
    let p = project(json!({"backend":"gpu","emitters":[{"count":4000,"peers":true}]}));
    let err = snapshot(&p, 1).unwrap_err();
    assert!(err.contains(contacts::PAIR_BUDGET), "{err}");
    assert!(!err.contains("GPU dispatch failed"), "{err}");
    assert_eq!(
        kernel::candidates(&[[0.; 4]; 2], 1.)
            .unwrap()
            .unwrap()
            .pairs
            .keys
            .len(),
        1
    );
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_peer_responses_are_stable_after_filtering_events_and_cold_replays() {
    let p = project(json!({
    "backend":"gpu","attributes":{"mass":1.0,"heat":0.0},
    "emitters":[
        {"name":"light","peers":true,"position":[-0.1,0,0],"velocity":[0.2,0,0],"bounce":1,
            "collision":[{"op":"add","target":"heat","value":"energy"}]},
        {"name":"off","position":[0.1,0,0]},
        {"name":"dead","peers":true,"life":1},
        {"name":"heavy","peers":true,"position":[0.1,0,0],"velocity":[-0.2,0,0],"bounce":1,
            "spawn":[{"op":"set","target":"mass","value":3}]},
        {"name":"child","source":"light","on":"peer","inherit_attributes":true}
    ]}));
    let snap = snapshot(&p, 1).unwrap();
    let metrics = &snap.profile;
    assert_eq!(metrics.peer_live, 2);
    assert_eq!(metrics.peer_checks, 1);
    assert_eq!(metrics.peer_hits, 1);
    assert_eq!(metrics.peer_dispatches, 2);
    assert_eq!(metrics.dispatches, 3);
    assert_eq!(metrics.motion_dispatches, 1);
    assert_eq!(metrics.motion_emitters, 3);
    assert_eq!(metrics.motion_particles, 3);
    assert_eq!(metrics.peer_max_neighbors, 1);
    assert_eq!(metrics.peer_backend, "gpu");
    assert_eq!(metrics.passive_energy_gains, 0);
    assert_eq!(
        metrics.gpu_buffer_bytes,
        kernel::UPDATE_BYTES + kernel::PEER_BYTES
    );
    assert_eq!(metrics.gpu_readback_bytes, kernel::READBACK_BYTES);
    assert_eq!(metrics.peer_transfer_bytes, 16 + 2 * 16 + 16 + 2 * 8 + 4);
    assert!(metrics.gpu_transfer_bytes > metrics.peer_transfer_bytes);
    close(snap.particles[0].vel.x, -0.4);
    close(snap.particles[2].vel.x, 0.);
    close(snap.particles[3].value("heat").x, 0.08);
    let seq = |s: &Snapshot| {
        s.events
            .iter()
            .filter(|e| e.event == "peer")
            .map(|e| e.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(seq(&snap), vec![1, 4]);
    runtime::forget(&p);
    assert_eq!(seq(&snapshot(&p, 1).unwrap()), seq(&snap));
    let mut other = p.simulation.as_deref().unwrap().clone();
    other.backend = Backend::Cpu;
    let diff = inspect(
        &p,
        "simulation_compare",
        json!({"other":other,"last":5,"tolerance":1e-5}),
    );
    assert_eq!(diff["same"], true, "{diff:#}");
    let summary = inspect(&p, "performance_profile", json!({"last":2,"limit":1}));
    assert_eq!(summary["sampled_peer_dispatches"], 4);
    assert_eq!(summary["sampled_peer_hits"], 1);
    assert_eq!(summary["sampled_fallback_frames"], 0);
    assert_eq!(
        summary["sampled_peak_gpu_buffer_bytes"],
        metrics.gpu_buffer_bytes
    );
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter. Run with --nocapture --test-threads=1 for timings"]
fn gpu_peer_measure_warm_broad_phase() {
    let _ = kernel::candidates(&[[0.; 4]; 2], 1.).unwrap().unwrap();
    for n in [128, 512, 1024, 2048, 4096, 8192, 32768, 65536] {
        for density in [0.02, 0.5] {
            let v = peer_cloud(n, density);
            let mut samples = [Vec::new(), Vec::new()];
            let mut candidates = 0;
            for _ in 0..5 {
                let t = std::time::Instant::now();
                let cpu = contacts::cpu_candidates(&v, 1., &mut || true).unwrap();
                samples[0].push(t.elapsed().as_micros());
                let t = std::time::Instant::now();
                let gpu = kernel::candidates(&v, 1.).unwrap().unwrap();
                samples[1].push(t.elapsed().as_micros());
                candidates = gpu.pairs.keys.len();
                assert_eq!(candidates, cpu.keys.len());
            }
            samples.iter_mut().for_each(|v| v.sort_unstable());
            eprintln!(
                "peer n={n} pairs={candidates} median cpu={} us vs gpu={} us",
                samples[0][2], samples[1][2]
            );
        }
    }
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_peer_maximum_index_and_near_budget_dense_rows_are_not_truncated() {
    let n = 1 << 18;
    let mut v: Vec<_> = (0..n).map(|i| [i as f32 * 4., 0., 0., 0.]).collect();
    v[n - 1] = v[n - 2];
    let g = kernel::candidates(&v, 1.).unwrap().unwrap();
    assert_eq!(g.buckets, 1 << 20);
    assert_eq!(g.pairs.keys.len(), 1);
    assert_eq!(g.pairs.row(n - 1), &[(13u32 << 18) | (n - 2) as u32]);
    let dense = vec![[0.; 4]; 2828];
    let g = kernel::candidates(&dense, 1.).unwrap().unwrap();
    assert_eq!(g.readbacks, 2);
    assert_eq!(g.pairs.keys.len(), 2828 * 2827 / 2);
    for i in 0..2828 {
        assert_eq!(g.pairs.row(i).len(), i);
        assert!(
            g.pairs
                .row(i)
                .iter()
                .enumerate()
                .all(|(j, &key)| key == (13u32 << 18) | j as u32)
        );
    }
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn auto_gpu_peer_threshold_is_independent_of_update_bytecode_and_reports_mixed() {
    for n in [kernel::AUTO_PEERS - 1, kernel::AUTO_PEERS] {
        let points: Vec<_> = (0..n)
            .map(|i| [(i % 256) as f32 * 0.05, (i / 256) as f32 * 0.05, 0.])
            .collect();
        let p = project(
            json!({"backend":"auto","emitters":[{"count":n,"points":points,"peers":true}]}),
        );
        let snap = snapshot(&p, 1).unwrap();
        assert_eq!(snap.profile.update_backend, "cpu");
        assert_eq!(snap.profile.peer_checks, 0);
        assert_eq!(snap.profile.cpu_particles, n);
        assert_eq!(snap.profile.gpu_particles, 0);
        if n >= kernel::AUTO_PEERS {
            assert_eq!(snap.profile.backend, "mixed");
            assert_eq!(snap.profile.backend_reason, "auto_mixed");
            assert_eq!(snap.profile.peer_backend, "gpu");
            assert_eq!(snap.profile.peer_dispatches, 2);
        } else {
            assert_eq!(snap.profile.backend, "cpu");
            assert_eq!(snap.profile.peer_backend, "cpu");
            assert_eq!(snap.profile.peer_dispatches, 0);
        }
    }
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_peer_hash_bad_probe_chain_is_a_diagnostic_not_a_missing_neighbor() {
    // Construct pathological distinct cells that land in a single GPU slot.
    let x_masked = |x: u32| {
        let mut h = x.wrapping_mul(0x9e3779b9);
        h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
        h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
        (h ^ (h >> 16)) & 1023
    };
    let v: Vec<_> = (0u32..2_000_000)
        .filter(|&x| x_masked(x) == 0)
        .take(129)
        .map(|x| [x as f32, 0., 0., 0.])
        .collect();
    assert_eq!(v.len(), 129);
    let gpu = kernel::candidates(&v[..128], 1.).unwrap().unwrap();
    let cpu = contacts::cpu_candidates(&v[..128], 1., &mut || true).unwrap();
    for i in 0..128 {
        assert_eq!(gpu.pairs.row(i), cpu.row(i));
    }
    let error = kernel::candidates(&v, 1.).err().unwrap();
    assert!(error.contains("128 slot probes"), "{error}");
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn gpu_motion_batches_keep_distinct_forces_and_preserve_user_attributes() {
    let p = project(json!({
        "backend":"gpu","attributes":{"mass":1,"heat":5.0},
        "emitters":[
            {"name":"smoke","count":503,"angle":[0.2,0.1,0.7],"spin":[0,0.02,0.01],
             "velocity":[0.001,0.004,0.01],"gravity":[0,0.001,0],"drag":0.03,
             "turbulence":0.001,"frequency":2.5,
             "spawn":[{"op":"set","target":"heat","value":"1+index*0.02"}]},
            {"name":"programmable","count":7,
             "update":[{"op":"add","target":"heat","value":"0.01*frame"}]},
            {"name":"ice","count":105,"velocity":[0,-0.01,-0.01],"gravity":[0,-0.004,0],
             "turbulence":0.0001,"frequency":13.0,"spin":[-0.1,0,0]},
            {"name":"flare","count":11,"velocity":[0,0.02,0],"drag":0.1}
        ]
    }));
    let mut cpu = p.simulation.as_deref().unwrap().clone();
    cpu.backend = Backend::Cpu;
    let diff = inspect(
        &p,
        "simulation_compare",
        json!({"other":cpu,"last":12,"tolerance":1e-5}),
    );
    assert_eq!(diff["same"], true, "{diff:#}");
    let m = inspect(
        &p,
        "performance_profile",
        json!({"first":1,"last":12,"limit":2}),
    );
    assert_eq!(m["sampled_dispatches"], 24);
    assert_eq!(m["sampled_motion_emitters"], 36);
    assert_eq!(m["sampled_motion_dispatches"], 12);
    assert_eq!(m["sampled_motion_particles"], (503 + 105 + 11) * 12);
    let s = snapshot(&p, 7).unwrap();
    close(s.particles[100].value("heat").x, 3.);
    close(s.particles[503].value("heat").x, 5.28);
    close(s.particles[510].angle.x, -0.7);
}

#[test]
#[ignore = "requires a Vulkan/DX12 compute adapter"]
fn auto_hash_probe_exhaustion_replays_on_cpu_and_surfaces_the_actual_failure() {
    // The scale is 5000 and each midpoint sum is twice its position.
    // Place 129 different x cells in one table slot, with no physical contacts.
    let n = kernel::AUTO_PEERS;
    let mask = contacts::bucket_count(n) as u32 - 1;
    let mut points: Vec<_> = (-2_400_000i32..2_400_000)
        .filter(|&x| vm::hash((x as u32).wrapping_mul(0x9e37_79b9)) & mask == 0)
        .take(129)
        .map(|x| [(x as f32 + 0.5) * 0.0001, 0., 0.])
        .collect();
    assert_eq!(points.len(), 129);
    points.extend((0..n - 129).map(|i| [100., 10.0 + i as f32 * 0.01, 0.]));
    let p = project(
        json!({"backend":"auto","emitters":[{"count":n,"size":0.00001,"peers":true,"points":points}]}),
    );
    let stats = inspect(
        &p,
        "performance_profile",
        json!({"first":1,"last":2,"limit":1}),
    );
    let info = &stats["sampled_first_fallback"];
    assert_eq!(stats["sampled_fallback_frames"], 2);
    assert_eq!(info["first_sampled_frame"], 1);
    assert!(info["reason"].as_str().unwrap().contains("128 slot probes"));
    assert_eq!(stats["frames"][0]["profile"]["peer_backend"], "cpu");
    assert_eq!(stats["sampled_dispatches"], 0);
    let mut cpu = p.simulation.as_deref().unwrap().clone();
    cpu.backend = Backend::Cpu;
    let diff = inspect(
        &p,
        "simulation_compare",
        json!({"other":cpu,"last":2,"tolerance":0}),
    );
    assert_eq!(diff["same"], true, "{diff:#}");
}
