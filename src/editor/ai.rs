// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::control::{Event as Request, Server, View};
pub(super) struct Panel {
    pub open: bool,
    pub live: Option<(Server, std::sync::mpsc::Receiver<Request>)>,
    pub reset: bool,
    root: PathBuf,
    read_only: bool,
    error: String,
}
impl Default for Panel {
    fn default() -> Self {
        let root = std::env::current_exe()
            .unwrap_or_default()
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join("AI-Workspace");
        Self {
            open: std::env::args().any(|x| x == "--ai-panel"),
            live: None,
            read_only: true,
            root,
            error: String::new(),
            reset: false,
        }
    }
}
impl Editor {
    fn service_request(&mut self, ctx: &Context, request: Option<Request>) {
        if let Some(event) = request {
            match event {
                Request::Read(s) => {
                    let _ = s.send(View {
                        p: self.p.clone(),
                        frame: self.playhead,
                    });
                }
                Request::Change {
                    before,
                    after,
                    action,
                    ack,
                    deadline,
                } => {
                    let result = if Instant::now() >= deadline
                        || before.p != self.p
                        || self.pending.is_some()
                        || self.loading.is_some()
                        || self.studio.importing()
                        || self.pack.is_some()
                        || self.progress.is_some()
                        || ctx.input(|i| i.pointer.any_down())
                    {
                        Err("Editor busy or project changed. Read current state and retry.".into())
                    } else {
                        let old = self.p.clone();
                        let change = match action.as_str() {
                            "undo" => self.history.pop().map(|p| {
                                self.redo.push(old.clone());
                                p
                            }),
                            "redo" => self.redo.pop().map(|p| {
                                self.history.push(old.clone());
                                p
                            }),
                            _ => {
                                if old != after.p {
                                    self.history.push(old.clone());
                                    if self.history.len() > 100 {
                                        self.history.remove(0);
                                    }
                                    self.redo.clear()
                                }
                                Some(after.p)
                            }
                        };
                        if let Some(p) = change {
                            let replacement = matches!(
                                action.as_str(),
                                "project_open"
                                    | "project_create"
                                    | "weapon_create"
                                    | "candidate_apply"
                                    | "project_restore"
                            );
                            if replacement {
                                self.studio.reuse_scene = false;
                                self.studio.only = false;
                            }
                            if old != p && (replacement || matches!(action.as_str(), "undo" | "redo")) {
                                self.forget_preview();
                            }
                            if workbench::Desk::page_for(&old) != workbench::Desk::page_for(&p) {
                                self.desk.detail = false;
                            }
                            self.p = p;
                            self.sync_project_ui(&old, replacement);
                            self.curve.reset_selection();
                            self.playing = false;
                            self.seek(after.frame);
                            self.ai.reset = action == "simulation_reset";
                            if self.ai.reset
                                || self.frames.is_empty()
                                || old.visual() != self.p.clone().visual()
                            {
                                self.refresh()
                            }
                            self.status = format!("AI  ·  {action}    Ctrl + Z 撤销修改");
                            Ok(())
                        } else {
                            Err("History empty".into())
                        }
                    };
                    let _ = ack.send(result);
                }
            }
            ctx.request_repaint();
        }
    }
    pub(super) fn ai_update(&mut self, ctx: &Context) {
        let request = self.ai.live.as_ref().and_then(|(_, rx)| rx.try_recv().ok());
        self.service_request(ctx, request);
        let panel = &mut self.ai;
        if !panel.open {
            return;
        }
        Window::new("AI 控制  /  MCP")
            .open(&mut panel.open)
            .default_width(405.)
            .default_pos(pos2(18., 76.))
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label("接入当前工程  ·  仅本机  ·  Streamable HTTP");
                ui.separator();
                if let Some((server, _)) = &panel.live {
                    ui.label(if panel.read_only {
                        "只读连接已开启"
                    } else {
                        "可修改当前工程和导出文件"
                    });
                    ui.label(panel.root.display().to_string());
                    ui.horizontal(|ui| {
                        if ui.button("复制 MCP 地址").clicked() {
                            ctx.copy_text(server.url.clone());
                        }
                        if ui.button("复制 JSON 配置").clicked() {
                            ctx.copy_text(
                                serde_json::json!({"mcpServers":{"oreofx":{"url":server.url}}})
                                    .to_string(),
                            );
                        }
                        if ui.button("断开并停用").clicked() {
                            server.cancel();
                            panel.error = "已断开".into();
                        }
                    });
                    ui.weak("地址含临时访问凭据，请只交给信任的本机客户端。");
                    ui.weak("在右上角「导出」中查看或取消 AI 渲染任务。");
                    ui.separator();
                    ui.label("最近调用");
                    for line in server.log() {
                        ui.monospace(line);
                    }
                    if !panel.error.is_empty() {
                        panel.live = None;
                    }
                } else {
                    ui.label("工作目录");
                    ui.horizontal(|ui| {
                        if ui.button("选择文件夹…").clicked()
                            && let Some(p) = rfd::FileDialog::new().pick_folder()
                        {
                            panel.root = p;
                        }
                        ui.add(Label::new(panel.root.display().to_string()).truncate())
                            .on_hover_text(panel.root.display().to_string());
                    });
                    ui.checkbox(&mut panel.read_only, "只读  ·  允许查看工程、预览与分析");
                    if !panel.read_only {
                        ui.colored_label(
                            HOT,
                            "允许编辑、撤销、导入及另存。建议使用独立的工作目录。",
                        );
                    }
                    if ui.button("开启本机 MCP").clicked() {
                        match std::fs::create_dir_all(&panel.root)
                            .map_err(|e| e.to_string())
                            .and_then(|_| {
                                Server::live(
                                    &panel.root,
                                    panel.read_only,
                                    ctx.clone(),
                                    self.worker.pool.clone(),
                                )
                            }) {
                            Ok(s) => {
                                panel.live = Some(s);
                                panel.error.clear();
                            }
                            Err(e) => panel.error = e,
                        }
                    }
                    if !panel.error.is_empty() {
                        ui.label(&panel.error);
                    }
                    ui.separator();
                    ui.label("后台制作  ·  stdio");
                    ui.weak("客户端自动启动独立工程，使用上方的工作目录和只读设置。");
                    if ui.button("复制后台 MCP 配置").clicked() {
                        match std::fs::create_dir_all(&panel.root)
                            .map_err(|e| e.to_string())
                            .and_then(|_| crate::control::config(&panel.root, panel.read_only))
                        {
                            Ok(cfg) => {
                                ctx.copy_text(cfg.to_string());
                                panel.error = "配置已复制".into()
                            }
                            Err(e) => panel.error = e,
                        }
                    }
                }
                if panel.live.is_some() {
                    ui.weak("关闭面板保留连接。退出编辑器后自动停用。");
                }
            });
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_mcp_changes_and_history_select_the_correct_library() {
        use crate::editor::review_ui::tests::run;
        let ctx = Context::default();
        let mut initial = Project::preset(0);
        initial.grid = 128;
        let mut water = initial.clone();
        water.add_layer("splash", 0).unwrap();
        let mut naval = water.clone();
        naval.stack.base.enabled = false;
        naval.simulation = Some(std::sync::Arc::new(serde_json::from_value(serde_json::json!({
            "emitters":[{"name":"spray","count":1}]
        })).unwrap()));
        let mut app = Editor::new(&ctx, None, initial.clone(), None);
        let apply = |app: &mut Editor, action: &str, project: &Project| {
            let (ack, result) = std::sync::mpsc::channel();
            let request = Request::Change {
                before: Box::new(View { p: app.p.clone(), frame: app.playhead }),
                after: Box::new(View { p: project.clone(), frame: 3 }),
                action: action.into(),
                ack,
                deadline: Instant::now() + Duration::from_secs(5),
            };
            app.service_request(&ctx, Some(request));
            result.try_recv().unwrap().unwrap();
            assert_eq!(app.playhead, 3);
        };
        let library = |app: &Editor| {
            (app.studio.examples, app.studio.systems, app.studio.water)
        };
        app.desk.page = 2;
        app.studio.only = true;
        apply(&mut app, "weapon_create", &naval);
        assert_eq!(library(&app), (true, true, false));
        assert_eq!(app.desk.page, 0);
        assert!(!app.studio.only);
        let labels = run(&ctx, &mut app, vec![], vec2(1180., 800.));
        assert!(labels.iter().any(|(text, _)| text.contains("1 个发射器")));
        apply(&mut app, "undo", &naval);
        assert_eq!(library(&app), (false, false, false));
        apply(&mut app, "redo", &initial);
        assert_eq!(library(&app), (true, true, false));
        apply(&mut app, "project_patch", &water);
        assert_eq!(library(&app), (true, false, true));
        apply(&mut app, "project_patch", &naval);
        assert_eq!(library(&app), (true, true, false));
        apply(&mut app, "project_open", &initial);
        assert_eq!(library(&app), (false, false, false));
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn live_http_edits_and_human_undo() {
        use std::io::{Read, Write};
        let ctx = Context::default();
        let mut p = Project::preset(0);
        p.grid = 128;
        let mut app = Editor::new(&ctx, None, p.clone(), None);
        let workspace = std::path::Path::new("test-output");
        std::fs::create_dir_all(workspace).unwrap();
        let live = Server::live(workspace, false, ctx.clone(), app.worker.pool.clone()).unwrap();
        let url = live.0.url.clone();
        app.ai.live = Some(live);
        app.ai.open = true;
        let task = std::thread::spawn(move || {
            let (addr, path) = url
                .strip_prefix("http://")
                .unwrap()
                .split_once('/')
                .unwrap();
            let path = path.replace("mcp", "call");
            for body in [
                r#"{"name":"parameter_set","arguments":{"values":{"fire":2.34,"smoke":1.53}}}"#,
                r#"{"name":"timeline_set","arguments":{"frame":4}}"#,
                r#"{"name":"undo"}"#,
            ] {
                let mut stream = std::net::TcpStream::connect(addr).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(12)))
                    .unwrap();
                write!(stream,"POST /{path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                let mut text = String::new();
                stream.read_to_string(&mut text).unwrap();
                assert!(text.contains(r#""ok":true"#), "{text}");
            }
        });
        let mut changed = false;
        let deadline = Instant::now() + Duration::from_secs(18);
        while !task.is_finished() && Instant::now() < deadline {
            let _ = ctx.run_ui(RawInput::default(), |ui| app.layout(ui));
            changed |= app.p.fire == 2.34
                && app.p.smoke == 1.53
                && app.history.len() == 1
                && app.playhead == 4;
            std::thread::sleep(Duration::from_millis(4));
        }
        task.join().unwrap();
        assert!(changed);
        assert_eq!(app.p, p);
        assert_eq!(app.redo.len(), 1);
        app.ai.live = None;
    }
}
