// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use std::io::Write;
pub(crate) fn config(root: &Path, ro: bool) -> Res<Value> {
    let exe = std::env::current_exe()
        .map_err(err)?
        .with_file_name("OreoFX-MCP.exe");
    let mut args = vec![
        json!("--stdio"),
        json!("--root"),
        json!(std::path::absolute(root).map_err(err)?),
    ];
    if ro {
        args.push(json!("--read-only"))
    }
    Ok(json!({"mcpServers":{"oreofx":{"command":exe,"args":args}}}))
}
pub fn cli() {
    if let Err(e) = run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
fn execute(h: &Host, n: &str, a: &Value, out: Option<&str>) -> Res<Value> {
    let mut inferred;
    let a = if n == "effect_review"
        && a["animation"] == true
        && a.get("format").is_none()
        && out.is_some_and(|path| {
            path.to_ascii_lowercase().ends_with(".apng")
                || path.to_ascii_lowercase().ends_with(".png")
        }) {
        inferred = a.clone();
        inferred["format"] = json!("apng");
        &inferred
    } else {
        a
    };
    let (mut result, image) = h.call(n, a)?;
    if let Some(data) = image {
        let gif = motion::is_gif(&data);
        if let Some(name) = out {
            let path = h.path(
                &json!({"path":name}),
                true,
                if gif {
                    &["gif"]
                } else if a["format"] == "apng"
                    && (n == "preview_animation" || a["animation"] == true)
                {
                    &["png", "apng"]
                } else {
                    &["png"]
                },
            )?;
            fs::File::create_new(path)
                .and_then(|mut f| f.write_all(&data))
                .map_err(err)?;
            result["image"] = json!(name);
        } else {
            use base64::Engine;
            result[if gif { "gif_base64" } else { "png_base64" }] =
                json!(base64::engine::general_purpose::STANDARD.encode(data));
        }
    }
    if result["state"] == "running"
        && (n.starts_with("render_")
            || matches!(
                n,
                "optimize_parameters"
                    | "generate_variants"
                    | "refine_candidate"
                    | "cache_manage"
                    | "effect_game_test"
                    | "effect_game_tune"
                    | "effect_improve"
                    | "effect_deliver"
                    | "effect_resume"
                    | "weapon_export"
                    | "battlefx_bake"
            ))
    {
        while result["state"] == "running" {
            std::thread::sleep(Duration::from_millis(75));
            result = h.0.job.lock().unwrap().clone();
        }
        if result["state"] != "completed" {
            return Err(result.to_string());
        }
    }
    Ok(result)
}
// Accept global options on either side of the command. Keep the command's
// positional arguments contiguous (especially --call NAME [JSON]).
fn command_start(args: &[String]) -> Res<usize> {
    for flag in ["--root", "--project"] {
        let mut positions = args.iter().enumerate().filter(|(_, s)| s.as_str() == flag);
        if let Some((i, _)) = positions.next() {
            if positions.next().is_some() {
                return Err(format!("Specify {flag} only once"));
            }
            if args
                .get(i + 1)
                .is_none_or(|v| v.is_empty() || v.starts_with("--"))
            {
                return Err(format!("Expected a path after {flag}"));
            }
        }
    }
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        match flag.as_str() {
            "--root" | "--project" => i += 2,
            "--read-only" => i += 1,
            _ => break,
        }
    }
    if i > 0 && i == args.len() {
        return Err("Specify a command, e.g. --stdio or --batch steps.json".into());
    }
    Ok(i)
}

pub(crate) fn run(all: &[String]) -> Res<()> {
    let args = &all[command_start(all)?..];
    let mode = args.first().map(String::as_str).unwrap_or("--stdio");
    let option = |s: &str| {
        all.iter()
            .position(|k| k == s)
            .and_then(|i| all.get(i + 1))
            .map(String::as_str)
    };
    let ro = all.iter().any(|x| x == "--read-only");
    let home = std::env::current_exe()
        .map_err(err)?
        .parent()
        .unwrap()
        .to_owned();
    let base = home.join("AI-Workspace");
    let input = matches!(mode, "--preview" | "--render" | "--analyze" | "--batch");
    let file = if input {
        let raw = Path::new(args.get(1).ok_or("Specify JSON input")?);
        // All tool paths use the workspace. Accept the same convention for
        // the CLI input while still allowing an explicit path within root.
        let joined = option("--root").map(|s| Path::new(s).join(raw));
        let chosen = joined
            .as_deref()
            .filter(|p| raw.is_relative() && p.is_file())
            .unwrap_or(raw);
        Some(std::path::absolute(chosen).map_err(err)?)
    } else {
        None
    };
    let root = if let Some(s) = option("--root") {
        PathBuf::from(s)
    } else if let Some(p) = &file {
        p.parent().ok_or("Expected input file")?.to_owned()
    } else if matches!(mode, "--stdio" | "--mcp" | "--http" | "--config") {
        fs::create_dir_all(&base).map_err(err)?;
        base
    } else {
        std::env::current_dir().map_err(err)?
    };
    if mode == "--config" {
        println!("{}", config(&root, ro)?);
        return Ok(());
    }
    if mode == "--tools" {
        println!("{}", json!(spec::tools(ro)));
        return Ok(());
    }
    if mode == "--help" {
        println!(
            "Oreo Workbench 10.1.0\n--stdio | --http [port] | --config | --tools\n--call NAME [JSON] | --batch STEPS.json\n--preview PROJECT.json [--frame N] [--out image.png]\n--render PROJECT.json [--directions 8|16|32] [--sequence] [--out PATH]\n--analyze PROJECT.json | --new OUTPUT.json [--preset N]\nOptions: --root FOLDER --project FILE --read-only --draft --width N"
        );
        return Ok(());
    }
    let h = Host::new(&root, ro, None)?;
    if let Some(project) = option("--project") {
        let path = h.path(&json!({"path":project}), false, &["json"])?;
        let p = crate::editor::load_project(&path)?;
        if let Source::Headless(local) = &h.0.source {
            local.lock().unwrap().view = View { frame: p.first, p };
        }
    }
    let number = |k: &str, default: usize| -> Res<usize> {
        option(k)
            .map(|s| s.parse::<usize>().map_err(err))
            .unwrap_or(Ok(default))
    };
    let out = option("--out");
    let result = match mode {
        "--stdio" | "--mcp" => return transport::stdio(h),
        "--http" => {
            let port = args
                .get(1)
                .filter(|s| !s.starts_with("--"))
                .map(|s| s.parse::<u16>().map_err(err))
                .transpose()?
                .unwrap_or(0);
            let s = Server::listen(h, port)?;
            println!("{}", json!({"url":s.url,"read_only":ro}));
            std::io::stdout().flush().map_err(err)?;
            return transport::runtime()?
                .block_on(tokio::signal::ctrl_c())
                .map_err(err);
        }
        "--call" => execute(
            &h,
            args.get(1).ok_or("Expected tool name")?,
            &if let Some(s) = args.get(2).filter(|s| !s.starts_with("--")) {
                serde_json::from_str(s).map_err(err)?
            } else {
                json!({})
            },
            out,
        )?,
        "--batch" => {
            let path = h.path(&json!({"path":file}), false, &["json"])?;
            let steps: Vec<Value> =
                serde_json::from_slice(&fs::read(path).map_err(err)?).map_err(err)?;
            // Catch a bad review suffix before generating a gallery. Earlier
            // completed steps must not be lost to a predictable output error.
            for (i, s) in steps.iter().enumerate() {
                let name = s["name"].as_str().ok_or("Expected step.name")?;
                if name == "effect_review"
                    && s["arguments"]["image"] != false
                    && let Some(out) = s["out"].as_str()
                {
                    let ext = Path::new(out)
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    let ok = match (
                        s["arguments"]["animation"] == true,
                        s["arguments"]["format"].as_str(),
                    ) {
                        (false, None | Some("png")) => ext == "png",
                        (true, None) => matches!(ext.as_str(), "gif" | "png" | "apng"),
                        (true, Some("gif")) => ext == "gif",
                        (true, Some("apng")) => matches!(ext.as_str(), "png" | "apng"),
                        _ => false,
                    };
                    if !ok {
                        return Err(format!(
                            "Step {} (effect_review): use .png for a sheet, or matching .gif / .apng for an animation",
                            i + 1
                        ));
                    }
                }
            }
            let mut results = vec![];
            for (i, s) in steps.iter().enumerate() {
                let name = s["name"].as_str().ok_or("Expected step.name")?;
                let r = execute(
                    &h,
                    name,
                    s.get("arguments").unwrap_or(&json!({})),
                    s["out"].as_str(),
                )
                .map_err(|e| format!("Step {} ({name}): {e}", i + 1))?;
                results.push(r)
            }
            json!(results)
        }
        "--new" => {
            h.call("project_create", &json!({"preset":number("--preset",0)?}))?;
            h.call(
                "project_save",
                &json!({"path":args.get(1).ok_or("Expected output.json")?}),
            )?
            .0
        }
        "--preview" | "--analyze" | "--render" => {
            let path = h.path(&json!({"path":file}), false, &["json"])?;
            let p = crate::editor::load_project(&path)?;
            let mut start = h.view()?;
            start.frame = p.first;
            start.p = p.clone();
            h.commit(h.view()?, start, "load")?;
            let opts = json!({"draft":args.iter().any(|s|s=="--draft"),"width":number("--width",p.size as usize)?});
            if mode == "--analyze" {
                execute(&h, "analyze_animation", &opts, None)?
            } else if mode == "--preview" {
                let mut a = opts;
                a["frame"] = json!(number("--frame", p.first)?);
                execute(&h, "preview_frame", &a, Some(out.unwrap_or("preview.png")))?
            } else {
                let faces = number("--directions", p.scene.faces)?;
                let seq = args.iter().any(|s| s == "--sequence");
                let mut a = json!({"path":out.unwrap_or(if faces>1||seq{"render"}else{"render.png"}),"format":if seq{"sequence"}else{"apng"}});
                let n = if faces == 1 {
                    "render_animation"
                } else {
                    a["directions"] = json!(faces);
                    "render_directions"
                };
                execute(&h, n, &a, None)?
            }
        }
        _ => return Err("Unknown command. Use --help.".into()),
    };
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod cli_options {
    use super::command_start;

    #[test]
    fn accepts_global_options_in_either_order_and_rejects_ambiguous_roots() {
        let index =
            |s: &str| command_start(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(index("--batch steps.json --root work"), Ok(0));
        assert_eq!(index("--root work --batch steps.json"), Ok(2));
        assert_eq!(
            index("--read-only --project draft.json --root work --call project_get"),
            Ok(5)
        );
        assert_eq!(index(""), Ok(0));
        assert!(index("--root --call session_info").is_err());
        assert!(index("--root A --call project_get --root B").is_err());
        assert!(index("--call project_get --project").is_err());
        assert!(index("--root A").is_err());
    }
}
