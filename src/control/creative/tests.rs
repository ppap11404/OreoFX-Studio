// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::{layers::Content, reference::Temp};

fn run(h: &Host, name: &str, args: Value) -> Value {
    h.call(name, &args)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .0
}

#[test]
fn math_is_bounded_lazy_and_reproducible() {
    use expression::{Engine, Scope};
    let vars = Scope::from([("i".to_owned(), 4.)]);
    let mut a = Engine::new(5);
    for (src, expected) in [
        ("1+2*3", 7.),
        ("-2^2", -4.),
        ("2^3^2", 512.),
        ("0.2e2+i%3", 21.),
        ("if(i>3 && !0, max(2, abs(-7)), 1/0)", 7.),
        ("0 && sqrt(-3)", 0.),
        ("1 || sqrt(-3)", 1.),
        ("mix(-2, 2, smoothstep(0, 4, 2))", 0.),
        ("sind(90) + cos(rad(0))", 2.),
        ("clamp(round(6.1),1,4)", 4.),
        ("step(2,1)+fract(-.5)", 0.5),
    ] {
        assert!(
            (a.eval(src, &vars).unwrap() - expected).abs() < 1e-6,
            "{src}"
        );
    }
    for e in [
        "",
        "0/0",
        "1%0",
        "1e9999",
        "1e8+1",
        "1 +",
        "-",
        "(((1)",
        "foo()",
        "rand(1)",
        "x[y]",
        "system('abc')",
        "sin()",
        "3 4",
        "1**2",
        "(1,2)",
        "sqrt(-1)",
        "a",
        "if(,2,3)",
        "clamp(1,2,1)",
        "smoothstep(1,1,0)",
        "log(0)",
        "cpu::run",
        "参数",
        "{{xyz}}",
    ] {
        assert!(a.eval(e, &vars).is_err(), "{e}");
    }
    assert!(
        a.eval(&format!("{}0{}", "(".repeat(30), ")".repeat(30)), &vars)
            .is_err()
    );
    assert!(a.eval(&"1+".repeat(65), &vars).is_err());
    let mut b = Engine::new(5);
    let mut c = Engine::new(6);
    for f in 0..20 {
        let x = a.eval("rand(-2,4)", &vars).unwrap();
        assert_eq!(x, b.eval("rand(-2,4)", &vars).unwrap());
        assert_ne!(x, c.eval("rand(-2,4)", &vars).unwrap());
        let n = format!("noise({f} / 4)");
        assert!((0.0..=1.).contains(&a.eval(&n, &vars).unwrap()));
    }
}

#[test]
fn semantic_profiles_are_idempotent_reported_and_selective() {
    let mut p = Project::preset(0);
    let initial = p.clone();
    let v = semantic(&mut p, &json!({"profile":"he","dry_run":true})).unwrap();
    assert_eq!(p, initial);
    assert!(v["changed"].as_u64().unwrap() > 20);
    for name in ["he", "fuel", "smoke", "muzzle"] {
        let a = json!({"profile":name,"values":{"power":0.95}});
        semantic(&mut p, &a).unwrap();
        let once = p.clone();
        let r = semantic(&mut p, &a).unwrap();
        assert_eq!(once, p);
        assert_eq!(r["changed"], 0);
        assert!(p.valid());
        assert!((p.spread - 1.165).abs() < 1e-5);
        assert_eq!(p.flame, initial.flame);
        assert_eq!(p.curves, initial.curves);
        assert_eq!(p.seed, initial.seed);
    }
    let before = p.clone();
    semantic(&mut p, &json!({"values":{"impact":1.0},"strength":0})).unwrap();
    assert_eq!(before, p);
    let id = p.add_layer("smoke", 0).unwrap();
    let prev = studio_api::effect_mut(&mut p, id).unwrap().smoke;
    let r = semantic(
        &mut p,
        &json!({"layer":id,"mode":"relative","values":{"smoke_weight":0.20},"strength":0.5}),
    )
    .unwrap();
    let next = studio_api::effect_mut(&mut p, id).unwrap().smoke;
    assert!((next - prev - 0.163).abs() < 1e-5);
    assert_eq!(p.smoke, before.smoke);
    assert_eq!(r["changed"], 4);
    p.stack.get_mut(id).unwrap().locked = true;
    let locked = p.clone();
    for a in [
        json!({"layer":id,"profile":"he"}),
        json!({"profile":"bad"}),
        json!({"values":{"power":1.01}}),
        json!({"values":{"smke":0.7}}),
        json!({}),
        json!({"mode":"relative","profile":"fuel"}),
        json!({"profile":"fuel","strength":-1}),
    ] {
        assert!(semantic(&mut p, &a).is_err(), "{a}");
        assert_eq!(p, locked);
    }
}

fn recipe() -> Value {
    json!({
        "version":1,"inputs":{"arms":3},"seed":51,"ops":[
            {"op":"semantic","profile":"he"},
            {"op":"set","values":{"fire":"=base.fire*0.9"}},
            {"op":"stage","index":2,"frame":7,"gain":0.63,"scale":0.8},
            {"op":"wind","wind":[0.5,0,0],"swirl":0.55,"axis":[0,1,0]},
            {"op":"repeat","count":"=arms","as":"i","do":[
                {"op":"let","name":"theta","value":"=360*i/arms+rand(-4,4)"},
                {"op":"emit","angle":"=theta","duration":9,"as":"jet","values":{"heat":0.8}},
                {"op":"motion","layer":"=jet","step":3,"gain":"=mix(1,0,t)"},
                {"op":"if","test":"=i==1","then":[{"op":"set","layer":"=jet","values":{"radius":0.21}}]}
            ]},
            {"op":"layer","as":"dust","kind":"particles","values":{"count":"=arms*30"}},
            {"op":"motion","layer":"=dust","from":2,"to":9,"step":5,"position":["=t",0,"=sin(t*pi)"]},
            {"op":"curve","parameter":"smoke","percent":"=t*100","from":0,"to":8},
            {"op":"curve","layer":"=dust","parameter":"opacity","percent":"=100-curve.smoke","from":0,"to":8,"step":2},
            {"op":"field","as":"ink","density":"=max(0,1-r)*(1+t)","velocity":["=-z*.03","=.02","=x*.03"],"from":0,"to":5,"step":2},
            {"op":"set","layer":"=ink","values":{"radius":0.32}}
        ]
    })
}

#[test]
fn compile_is_transactional_deterministic_and_produces_native_tracks() {
    let tmp = Temp::new();
    let h = Host::new(&tmp.0, false, None).unwrap();
    let p0 = h.view().unwrap().p;
    let a = json!({"script":recipe(),"inputs":{"arms":4}});
    let check = run(&h, "procedural_check", a.clone());
    assert_eq!(h.view().unwrap().p, p0);
    assert_eq!(check["dry_run"], true);
    assert_eq!(check["stats"]["field_cells"], 4 * 343);
    let mut dry = a.clone();
    dry["dry_run"] = json!(true);
    let checked = run(&h, "procedural_apply", dry);
    assert_eq!(checked["stats"], check["stats"]);
    assert_eq!(h.view().unwrap().p, p0);
    let baked = run(&h, "procedural_apply", a.clone());
    let p = h.view().unwrap().p;
    assert!(p.valid());
    assert!((p.fire - p0.fire * 0.9).abs() < 1e-5);
    assert!(p.fx.enabled[0]);
    assert_eq!(p.fx.delay[0], 7);
    assert_eq!(p.fluid.wind, [0.5, 0., 0.]);
    assert_eq!(baked["created"], json!([1, 2, 3, 4, 5, 6]));
    assert_eq!(p.stack.get(2).unwrap().keys[&8].gain, 0.);
    assert_eq!(p.stack.get(5).unwrap().keys[&9].position[0], 1.);
    let Content::Particles(e) = &p.stack.layer(5).unwrap().content else {
        panic!()
    };
    assert_eq!(e.count, 120);
    assert_eq!(e.curves[&crate::particles::Channel::Opacity].percent(6), 25);
    let Content::Jet(j) = &p.stack.layer(2).unwrap().content else {
        panic!()
    };
    assert_eq!(j.radius, 0.21);
    let field = run(&h, "layer_get", json!({"id":6}));
    assert_eq!(field["field"]["frames"], json!([0, 2, 4, 5]));
    assert_eq!(field["field"]["peak_density"], 2.);
    assert!(field["values"].get("field").is_none());
    assert_eq!(
        p,
        serde_json::from_slice::<Project>(&serde_json::to_vec(&p).unwrap()).unwrap()
    );
    let mut q = p0.clone();
    dispatch(&h, "procedural_apply", &a, &mut q, 0).unwrap();
    assert_eq!(q, p);
    let mut q = p0.clone();
    let mut other = a;
    other["seed"] = json!(52);
    dispatch(&h, "procedural_apply", &other, &mut q, 0).unwrap();
    assert_ne!(q, p);
}

#[test]
fn invalid_recipes_are_bounded_without_partial_changes() {
    let tmp = Temp::new();
    let h = Host::new(&tmp.0, false, None).unwrap();
    let p0 = h.view().unwrap().p;
    for bad in [
        json!({"op":"repeat","as":"i","count":129,"do":[{"op":"set","values":{"fire":1}}]}),
        json!({"op":"repeat","as":"i","count":8,"do":[{"op":"repeat","as":"j","count":128,"do":[{"op":"let","name":"u","value":1}]}]}),
        json!({"op":"layer","kind":"jet","values":{"field":[]}}),
        json!({"op":"layer","kind":"missing"}),
        json!({"op":"layer","kind":"particles","values":{"texture":{"path":"x"}}}),
        json!({"op":"set","strip":{"locked":false}}),
        json!({"op":"set","values":{"seed":-1}}),
        json!({"op":"set","values":{"fire":"=base.fake*3"}}),
        json!({"op":"set","values":{"fx.delay.0":99999}}),
        json!({"op":"let","name":"t","value":9}),
        json!({"op":"field","velocity":[0.8,0,0]}),
        json!({"op":"field","density":1,"from":0,"to":65}),
        json!({"op":"field","density":"=sqrt(-1)"}),
        json!({"op":"curve","parameter":"smoke","percent":1001}),
        json!({"op":"wind","wind":[10.,0.,0.]}),
        json!({"op":"stage","index":2,"frame":1}),
        json!({"op":"emit","duration":0}),
        json!({"op":"emit","speed":"=1/0"}),
        json!({"op":"motion","step":0,"opacity":1}),
        json!({"op":"motion","to":"=frames","opacity":1}),
        json!({"op":"motion","gain":-1}),
        json!({"op":"layer","kind":"jet","foo":2}),
        json!({"op":"execute","path":"x.exe"}),
    ] {
        let mut p = p0.clone();
        let script = json!({"version":1,"ops":[{"op":"layer","kind":"jet"},bad]});
        assert!(
            dispatch(&h, "procedural_apply", &json!({"script":script}), &mut p, 0).is_err(),
            "{bad}"
        );
        assert_eq!(p, p0, "partial edit for {bad}");
    }
}
#[test]
fn creative_discovery_and_read_only_file_validation() {
    let tmp = Temp::new();
    let h = Host::new(&tmp.0, true, None).unwrap();
    let info = run(&h, "creative_info", json!({}));
    let source = serde_json::to_vec(&info["example"]).unwrap();
    std::fs::write(tmp.0.join("recipe.json"), source).unwrap();
    let a = json!({"path":"recipe.json"});
    let r = run(&h, "procedural_check", a.clone());
    assert_eq!(r["created"].as_array().unwrap().len(), 5);
    assert!(h.call("procedural_apply", &a).is_err());
    let mut large = vec![b' '; MAX_BYTES + 1];
    large.extend_from_slice(b"{}");
    std::fs::write(tmp.0.join("large.json"), large).unwrap();
    for a in [
        json!({"script":info["example"],"path":"recipe.json"}),
        json!({"path":"large.json"}),
        json!({"path":"../recipe.json"}),
        json!({"path":"C:/recipe.json"}),
        json!({"path":"bad.txt"}),
        json!({"script":info["example"],"inputs":{"amrs":10}}),
        json!({}),
    ] {
        assert!(h.call("procedural_check", &a).is_err(), "{a}");
    }
}
#[test]
fn geometry_and_power_domains_are_precise() {
    let mut e = expression::Engine::new(35);
    let vars = expression::Scope::new();
    for (src, value) in [
        ("length(3,4,0)", 5.),
        ("bezier(0.5,0,0,1,1)", 0.5),
        ("sphere(0,0,0,.5)", -0.5),
        ("torus(.6,0,0,.6,.2)", -0.2),
        ("box(2,0,0,.5,.5,.5)", 1.5),
        ("smin(1,1,.4)", 0.9),
        ("pow(2,-3)", 0.125),
        ("(-2)^3", -8.),
        ("if(0,0/0,2)", 2.),
    ] {
        assert!((e.eval(src, &vars).unwrap() - value).abs() < 1e-6, "{src}");
    }
    for src in [
        "0^-1",
        "0^0",
        "pow(0,-2)",
        "pow(-1,.5)",
        "2^1024",
        "10^9",
        "1/0",
        "0/0",
        "1%0",
        "box(1,2,3,-1,1,1)",
        "sphere(1,1,1,-.3)",
        "torus(1,1,1,1)",
        "smin(1,2,0)",
        "bezier(0,0,1,1)",
    ] {
        assert!(e.eval(src, &vars).is_err(), "{src}");
    }
}

#[test]
fn syntax_bounds_locks_and_closed_sessions_are_atomic() {
    let tmp = Temp::new();
    let h = Host::new(&tmp.0, false, None).unwrap();
    let mut p = Project::preset(0);
    let jet = p.add_layer("jet", 0).unwrap();
    p.stack.get_mut(jet).unwrap().locked = true;
    let original = p.clone();
    for bad in [
        json!({"op":"motion","layer":jet,"gain":1}),
        json!({"op":"field","layer":jet,"density":"=1-r"}),
        json!({"op":"set","layer":jet,"values":{"fuel":0}}),
        json!({"op":"if","test":0,"then":[{"op":"unsupported"}]}),
        json!({"op":"if","test":0,"then":[{"op":"set","path":"nested"}]}),
        json!({"op":"if","test":0,"then":[{"op":"let","name":"bad","value":"=system(1)"}]}),
        json!({"op":"repeat","count":0,"as":"q","do":[]}),
        json!({"op":"repeat","count":0.5,"as":"q","do":[{"op":"emit"}]}),
        json!({"op":"field","density":8.00000001}),
        json!({"op":"field","velocity":[0.2500000001,0,0]}),
        json!({"op":"layer","kind":"particles","values":{"unknown":1}}),
        json!({"op":"curve","parameter":"heatt","percent":1}),
        json!({"op":"motion","ease":"nonsense","gain":1}),
        json!({"op":"motion","position":[1,2]}),
        json!({"op":"wind","axis":[0,1,1],"haze":1}),
    ] {
        let script = json!({"version":1,"ops":[{"op":"emit"},bad]});
        let result = dispatch(&h, "procedural_apply", &json!({"script":script}), &mut p, 0);
        assert!(result.is_err(), "accepted {bad}");
        assert_eq!(p, original);
    }
    let mut inner = json!({"op":"emit"});
    for i in 0..9 {
        inner = json!({"op":"repeat","count":1,"as":format!("loop{i}"),"do":[inner]});
    }
    let a = json!({"script":{"version":1,"ops":[inner]}});
    assert!(
        dispatch(&h, "procedural_apply", &a, &mut p, 0)
            .unwrap_err()
            .contains("8 nested")
    );
    let mut long = p.clone();
    long.resize(8300);
    let a = json!({"script":{"version":1,"ops":[{"op":"curve","parameter":"smoke","percent":80}]}});
    assert!(
        dispatch(&h, "procedural_apply", &a, &mut long, 0)
            .unwrap_err()
            .contains("8192")
    );
    let too_large = json!({"script":{"version":1,"ops":[{"op":"emit","name":"A".repeat(131072)}]}});
    assert!(
        dispatch(&h, "procedural_apply", &too_large, &mut p, 0)
            .unwrap_err()
            .contains("128 KiB")
    );
    let many: serde_json::Map<String, Value> =
        (0..65).map(|i| (format!("k{i}"), json!(1))).collect();
    let args = json!({"script":{"version":1,"inputs":many,"ops":[{"op":"emit"}]}});
    assert!(
        dispatch(&h, "procedural_apply", &args, &mut p, 0)
            .unwrap_err()
            .contains("64 inputs")
    );
    h.0.closed.store(true, Relaxed);
    let a = json!({"script":recipe()});
    assert!(
        dispatch(&h, "procedural_apply", &a, &mut p, 0)
            .unwrap_err()
            .contains("cancelled")
    );
    assert_eq!(p, original);
}

#[test]
fn full_field_work_budget_prevents_runaway_expressions() {
    let tmp = Temp::new();
    let h = Host::new(&tmp.0, false, None).unwrap();
    let mut p = Project::preset(0);
    let before = p.clone();
    // 2 x 64 x 343 cells. Repeat one 31-node expression in four channels.
    let e = format!("={}", ["(x*0+y*0)"; 4].join("+"));
    let f = json!({"op":"field","density":e,"velocity":[e,e,e],"to":63});
    let a = json!({"script":{"version":1,"ops":[f,f]}});
    let error = dispatch(&h, "procedural_apply", &a, &mut p, 0).unwrap_err();
    assert!(error.contains("4M expression steps"), "{error}");
    assert_eq!(p, before);
}
#[test]
fn reference_templates_compile_into_valid_scenes() {
    let tmp = Temp::new();
    let h = Host::new(&tmp.0, false, None).unwrap();
    let docs = include_str!("../../../docs/CREATIVE.md");
    let mut count = 0;
    for section in docs.split("```json").skip(1) {
        let raw = section.split("```").next().unwrap();
        let v: Value = serde_json::from_str(raw).unwrap_or_else(|e| panic!("{e} near {raw}"));
        if v["version"] != 1 {
            continue;
        }
        let mut p = Project::preset(0);
        let result = dispatch(&h, "procedural_apply", &json!({"script":v}), &mut p, 0)
            .unwrap()
            .0;
        assert_eq!(result["warnings"], json!([]));
        assert!(p.valid());
        assert!(p.fluid.jets_only);
        assert!(p.stack.injectors().next().is_some());
        count += 1;
    }
    assert_eq!(count, 4);
    for text in [
        include_str!("../../../examples/scripts/radial-ignition.json"),
        include_str!("../../../examples/scripts/jade-vortex.json"),
        include_str!("../../../examples/scripts/cobalt-sweep.json"),
    ] {
        let mut p = Project::preset(0);
        p.resize(72);
        let script: Value = serde_json::from_str(text).unwrap();
        let r = dispatch(&h, "procedural_apply", &json!({"script":script}), &mut p, 0)
            .unwrap()
            .0;
        assert_eq!(r["warnings"], json!([]));
        assert!(p.valid());
        assert!(p.stack.layers.len() >= 2);
    }
}
