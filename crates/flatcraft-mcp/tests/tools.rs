//! The MCP tools through rmcp's in-memory client.

use std::sync::{Arc, Mutex};

use flatcraft_device::ProfileStore;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Session;
use flatcraft_mcp::{FlatcraftMcp, SharedSession};
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="30"/></svg>"#;

struct Fixture {
    _dir: tempfile::TempDir,
    session: SharedSession,
    client: RunningService<RoleClient, ()>,
}

async fn connect() -> Fixture {
    connect_with(|server| server).await
}

async fn connect_with(setup: impl FnOnce(FlatcraftMcp) -> FlatcraftMcp) -> Fixture {
    connect_on(None, setup).await
}

/// The fixture's session and server: plotters are listed through
/// `finder` when given, else through the system's finder.
async fn connect_on(
    finder: Option<Arc<dyn flatcraft_device::link::Finder>>,
    setup: impl FnOnce(FlatcraftMcp) -> FlatcraftMcp,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let profiles = ProfileStore::load(dir.path()).unwrap();
    // A send never makes the folder: it is there.
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
        .save(dir.path())
        .unwrap();
    let prefs = Preferences::default();
    let config_dir = dir.path().to_path_buf();
    let session = match finder {
        Some(finder) => Session::with_finder(profiles, prefs, false, config_dir, finder),
        None => Session::new(profiles, prefs, false, config_dir),
    };
    let session: SharedSession = Arc::new(Mutex::new(session));
    let server = setup(FlatcraftMcp::new(session.clone(), Arc::new(|| {})));
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server starts");
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.expect("client connects");
    Fixture {
        _dir: dir,
        session,
        client,
    }
}

async fn call(f: &Fixture, tool: &str, args: Value) -> CallToolResult {
    let params = CallToolRequestParams::new(tool.to_string())
        .with_arguments(args.as_object().expect("an object").clone());
    f.client
        .call_tool(params)
        .await
        .expect("a tool result, not a protocol error")
}

fn text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn list_commands_includes_job_send() {
    let f = connect().await;
    let r = call(&f, "list_commands", json!({})).await;
    assert_ne!(r.is_error, Some(true));
    let list: Value = serde_json::from_str(&text(&r)).unwrap();
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"job.send"), "{ids:?}");
    assert!(ids.contains(&"job.save_file"), "{ids:?}");
    let filtered = call(&f, "list_commands", json!({ "filter": "job." })).await;
    let list: Value = serde_json::from_str(&text(&filtered)).unwrap();
    assert!(list.as_array().unwrap().len() < ids.len());
    assert!(list[0]["title"].is_string() && list[0]["description"].is_string());
}

#[tokio::test]
async fn describe_command_inlines_defs() {
    let f = connect().await;
    let r = call(&f, "describe_command", json!({ "id": "document.preview" })).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    assert!(v["description"].is_string());
    let schema = v["schema"].to_string();
    assert!(
        !schema.contains("$ref") && !schema.contains("$defs"),
        "{schema}"
    );
    let bad = call(&f, "describe_command", json!({ "id": "nope" })).await;
    assert_eq!(bad.is_error, Some(true));
}

#[tokio::test]
async fn execute_import_svg_then_document_shows_object() {
    let f = connect().await;
    let r = call(
        &f,
        "execute",
        json!({ "command": "object.import_svg", "params": { "svg": SVG, "name": "box" } }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let d = call(&f, "document", json!({})).await;
    let state: Value = serde_json::from_str(&text(&d)).unwrap();
    assert_eq!(state["objects"].as_array().unwrap().len(), 1);
    assert_eq!(state["objects"][0]["name"], "box");
    assert!(f.session.lock().unwrap().last_agent_activity.is_some());
}

#[tokio::test]
async fn execute_error_is_a_tool_error() {
    let f = connect().await;
    let r = call(&f, "execute", json!({ "command": "nope" })).await;
    assert_eq!(r.is_error, Some(true));
    assert!(text(&r).contains("Unknown command"), "{}", text(&r));
}

#[tokio::test]
async fn version_reports_plotter_and_window() {
    let f = connect().await;
    let r = call(&f, "version", json!({})).await;
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    assert!(v["version"].is_string());
    assert_eq!(v["plotter"], "file-output-gpgl-cameo2");
    assert_eq!(v["window_open"], false);
}

#[tokio::test]
async fn preview_returns_png_image() {
    use base64::Engine;
    let f = connect().await;
    call(
        &f,
        "execute",
        json!({ "command": "object.import_svg", "params": { "svg": SVG } }),
    )
    .await;
    let r = call(&f, "preview", json!({ "kind": "canvas", "max_px": 128 })).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let img = r
        .content
        .iter()
        .find_map(|c| c.as_image())
        .expect("an image block");
    assert_eq!(img.mime_type, "image/png");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&img.data)
        .unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[tokio::test]
async fn agent_usb_send_headless_is_refused() {
    let f = connect().await;
    call(
        &f,
        "execute",
        json!({ "command": "object.import_svg", "params": { "svg": SVG } }),
    )
    .await;
    let r = call(
        &f,
        "execute",
        json!({ "command": "job.set_plotter", "params": { "id": "silhouette-cameo-2" } }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let r = call(&f, "execute", json!({ "command": "job.send" })).await;
    assert_eq!(r.is_error, Some(true));
    assert!(text(&r).contains("headless"), "{}", text(&r));
}

#[tokio::test]
async fn old_prefs_with_mcp_keys_still_load() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("preferences.toml"),
        "mcp_enabled = false\nmcp_port = 4000\nallow_agent_cuts = true\n",
    )
    .unwrap();
    let p = Preferences::load(dir.path());
    assert!(p.allow_agent_cuts, "the file must load, not fall back");
}

#[tokio::test]
async fn preview_kind_is_an_enum_in_the_schema() {
    let f = connect().await;
    let tools = f.client.list_all_tools().await.unwrap();
    let t = tools.iter().find(|t| t.name == "preview").unwrap();
    let schema = serde_json::to_string(&*t.input_schema).unwrap();
    assert!(
        schema.contains("canvas") && schema.contains("path") && schema.contains("simulation"),
        "{schema}"
    );
    assert!(!schema.contains("$ref"), "{schema}");
}

#[tokio::test]
async fn huge_max_px_is_a_tool_error() {
    let f = connect().await;
    let r = call(&f, "preview", json!({ "kind": "canvas", "max_px": 100000 })).await;
    assert_eq!(r.is_error, Some(true), "{}", text(&r));
}

#[tokio::test]
async fn a_panic_under_the_lock_does_not_stop_the_server() {
    let f = connect().await;
    let s = f.session.clone();
    let _ = std::thread::spawn(move || {
        let _g = s.lock().unwrap();
        panic!("boom");
    })
    .join();
    assert!(f.session.is_poisoned());
    let r = call(&f, "version", json!({})).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
}

#[tokio::test]
async fn read_only_tools_do_not_fire_on_change() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let f = connect().await;
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let server = FlatcraftMcp::new(
        f.session.clone(),
        Arc::new(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        }),
    );
    let (sio, cio) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        let r = server.serve(sio).await.unwrap();
        let _ = r.waiting().await;
    });
    let client = ().serve(cio).await.unwrap();
    for (tool, args) in [
        ("version", json!({})),
        ("list_commands", json!({})),
        ("describe_command", json!({ "id": "job.send" })),
        ("document", json!({})),
        ("preview", json!({ "kind": "canvas" })),
    ] {
        let p = CallToolRequestParams::new(tool.to_string())
            .with_arguments(args.as_object().unwrap().clone());
        client.call_tool(p).await.unwrap();
    }
    assert_eq!(n.load(Ordering::SeqCst), 0);
    let p = CallToolRequestParams::new("execute".to_string()).with_arguments(
        json!({ "command": "document.state" })
            .as_object()
            .unwrap()
            .clone(),
    );
    client.call_tool(p).await.unwrap();
    assert_eq!(n.load(Ordering::SeqCst), 1);
}

#[test]
fn inline_defs_handles_nesting_repeats_siblings_and_cycles() {
    use flatcraft_mcp::server::inline_defs;
    let schema = json!({
        "type": "object",
        "properties": {
            "a": { "$ref": "#/$defs/Outer" },
            "b": { "$ref": "#/$defs/Outer", "description": "second use" }
        },
        "$defs": {
            "Outer": { "type": "object", "properties": { "i": { "$ref": "#/$defs/Inner" } } },
            "Inner": { "type": "integer" }
        }
    });
    let out = inline_defs(schema);
    assert!(!out.to_string().contains("$ref") && out.get("$defs").is_none());
    assert_eq!(out["properties"]["a"]["properties"]["i"]["type"], "integer");
    assert_eq!(out["properties"]["b"]["properties"]["i"]["type"], "integer");
    assert_eq!(out["properties"]["b"]["description"], "second use");

    let cyclic = json!({
        "$ref": "#/$defs/Node",
        "$defs": { "Node": { "type": "object", "properties": { "next": { "$ref": "#/$defs/Node" } } } }
    });
    let out = inline_defs(cyclic);
    assert!(out.get("$defs").is_some(), "cycle keeps its defs: {out}");
    assert_eq!(out["type"], "object");
}

#[tokio::test]
async fn check_sources_hashes_without_the_session_lock() {
    use flatcraft_engine::commands::sources::check_unlocked_with;
    use std::sync::atomic::{AtomicBool, Ordering};
    let hashed = Arc::new(AtomicBool::new(false));
    let seen = hashed.clone();
    let f = connect_with(move |server| {
        server.with_source_check(move |session| {
            check_unlocked_with(session, |plan| {
                assert!(session.try_lock().is_ok(), "the lock is free while hashing");
                seen.store(true, Ordering::SeqCst);
                plan.run()
            })
        })
    })
    .await;
    let file = f._dir.path().join("a.svg");
    std::fs::write(&file, SVG).unwrap();
    let id = f
        .session
        .lock()
        .unwrap()
        .execute(
            "object.import",
            json!({ "path": file }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    std::fs::write(&file, SVG.replace("x=\"20\"", "x=\"21\"")).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .unwrap();
    let r = call(
        &f,
        "execute",
        json!({ "command": "document.check_sources", "params": {} }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    assert_eq!(v["changed"], json!([id]), "{v}");
    assert!(
        hashed.load(Ordering::SeqCst),
        "the MCP check took the unlocked path"
    );
}

#[test]
fn instructions_put_the_origin_on_the_mat_grid() {
    let text = flatcraft_mcp::server::INSTRUCTIONS;
    assert!(text.contains("grid"), "{text}");
    assert!(text.contains("cutting_area_mm"), "{text}");
    assert!(!text.contains("top-left corner of the media"), "{text}");
    assert!(!text.contains('\u{2014}'), "no em-dash");
}

#[test]
fn instructions_name_the_report_codes() {
    let text = flatcraft_mcp::server::INSTRUCTIONS;
    for code in flatcraft_engine::report::Code::ALL {
        assert!(text.contains(code.as_str()), "{} missing", code.as_str());
    }
    assert!(!text.contains("dashes_ignored"), "{text}");
    assert!(text.contains("fixes"), "{text}");
    assert!(text.contains("document.check"), "{text}");
}

async fn exec(f: &Fixture, command: &str, params: Value) -> Value {
    let r = call(
        f,
        "execute",
        json!({ "command": command, "params": params }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{command}: {}", text(&r));
    serde_json::from_str(&text(&r)).unwrap()
}

/// An agent reads the import report, runs the offered fix with one
/// execute call, and the issue is gone.
#[tokio::test]
async fn an_agent_runs_the_fix_of_an_import_report() {
    let f = connect().await;
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="1" height="1"/></svg>"#;
    let r = exec(
        &f,
        "object.import_svg",
        json!({ "svg": svg, "name": "dot" }),
    )
    .await;
    let issue = &r["report"]["issues"][0];
    assert_eq!(issue["code"], "below_min_feature");
    assert_eq!(issue["severity"], "warning");
    assert_eq!(issue["object_ids"], json!([r["id"]]));
    let fix = &issue["fixes"][0];
    exec(&f, fix["command"].as_str().unwrap(), fix["args"].clone()).await;
    let c = exec(&f, "document.check", json!({})).await;
    assert_eq!(c["issues"], json!([]), "{c}");
}

/// job.preview of a job with nothing to cut is data with the reasons,
/// not a tool error.
#[tokio::test]
async fn nothing_to_cut_comes_back_as_reasons_with_fixes() {
    let f = connect().await;
    let r = exec(
        &f,
        "object.import_svg",
        json!({ "svg": SVG, "name": "box" }),
    )
    .await;
    exec(
        &f,
        "object.set_cut",
        json!({ "ids": [r["id"]], "cut": false }),
    )
    .await;
    let p = exec(&f, "job.preview", json!({})).await;
    assert_eq!(p["ready"], false);
    assert_eq!(p["nothing_to_cut"], true);
    let issue = &p["issues"][0];
    assert_eq!(issue["code"], "skipped");
    assert_eq!(
        issue["message"],
        "'box' is set to Skip, so the job leaves it out."
    );
    let fix = &issue["fixes"][0];
    assert_eq!(fix["command"], "object.set_cut");
    exec(&f, "object.set_cut", fix["args"].clone()).await;
    let p = exec(&f, "job.preview", json!({})).await;
    assert_eq!(p["ready"], true, "{p}");
}

#[test]
fn instructions_point_to_the_troubleshooter() {
    let text = flatcraft_mcp::server::INSTRUCTIONS;
    assert!(text.contains("job.troubleshoot"), "{text}");
    for s in flatcraft_engine::troubleshoot::Symptom::ALL {
        assert!(text.contains(s.as_str()), "{} missing", s.as_str());
    }
    assert!(!text.contains('\u{2014}'));
}

/// An agent gets the same checklist the window shows, runs a fix with
/// one execute (the job override changes, the preset does not), and
/// still cannot send to a USB plotter on its own.
#[tokio::test]
async fn an_agent_troubleshoots_like_the_window() {
    use flatcraft_engine::troubleshoot::{Symptom, checklist};
    let f = connect().await;
    exec(
        &f,
        "object.import_svg",
        json!({ "svg": SVG, "name": "box" }),
    )
    .await;
    let c = exec(&f, "job.troubleshoot", json!({ "symptom": "not_through" })).await;
    let want = {
        let s = f.session.lock().unwrap();
        let input = flatcraft_engine::job::JobInput::of(&s).unwrap();
        let good = s.last_good(s.doc().id());
        checklist(&input, Symptom::NotThrough, good.as_ref())
    };
    // The command adds what the material database knows (your setting,
    // the suggestion, its range, the source and a force ladder fix); the
    // rest is the window's list.
    let mut window = c.clone();
    let set = window["settings"].as_object_mut().unwrap();
    for key in ["source", "your_setting", "suggestion", "range"] {
        assert!(set.remove(key).is_some(), "{key}");
    }
    for item in window["items"].as_array_mut().unwrap() {
        let fixes = item["fixes"].as_array_mut().unwrap();
        fixes.retain(|f| f["command"] != "materials.force_ladder");
    }
    assert_eq!(window, serde_json::to_value(&want).unwrap());
    let force = c["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["check"] == "force")
        .unwrap();
    let fix = &force["fixes"][0];
    assert_eq!(fix["label"], "Force +2");
    assert_eq!(fix["command"], "job.set_overrides");
    let before = c["settings"]["force"].as_u64().unwrap();
    let out = exec(&f, "job.set_overrides", fix["args"].clone()).await;
    assert_eq!(out["force"], before + 2);
    // A USB cut still needs the person.
    exec(&f, "job.set_plotter", json!({ "id": "silhouette-cameo-2" })).await;
    let r = call(
        &f,
        "execute",
        json!({ "command": "job.send", "params": {} }),
    )
    .await;
    assert_eq!(r.is_error, Some(true), "{}", text(&r));
}

/// It needs nobody at the window, since nothing moves.
#[tokio::test]
async fn an_agent_saves_the_job_of_a_plotter_as_a_file() {
    let f = connect().await;
    {
        let mut s = f.session.lock().unwrap();
        let all = s.profiles.plotters();
        let info = all.iter().find(|p| p.id == "silhouette-cameo-2").unwrap();
        s.machines.add(info, false);
        s.machines.save(f._dir.path()).unwrap();
    }
    exec(&f, "job.set_plotter", json!({ "id": "silhouette-cameo-2" })).await;
    exec(
        &f,
        "object.import_svg",
        json!({ "name": "fox", "svg": SVG }),
    )
    .await;
    let save =
        |to: std::path::PathBuf| json!({ "command": "job.save_file", "params": { "path": to } });
    // The output folder of these tests lies in the config folder.
    let r = call(&f, "execute", save(f._dir.path().join("output/fox.gpgl"))).await;
    assert_eq!(r.is_error, Some(true));
    assert!(text(&r).contains("config directory"), "{}", text(&r));
    let out = tempfile::tempdir().unwrap();
    let to = out.path().join("fox.gpgl");
    let r = call(&f, "execute", save(to.clone())).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let r: Value = serde_json::from_str(&text(&r)).unwrap();
    assert_eq!(r["files"][0]["path"], json!(to));
    assert_eq!(r["bytes"], std::fs::metadata(&to).unwrap().len());
}

#[tokio::test]
async fn long_agent_commands_leave_the_session_lock_free() {
    use flatcraft_engine::session::UnlockedHook;
    let f = connect().await;
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    let weak = Arc::downgrade(&f.session);
    f.session.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
        let s = weak.upgrade().expect("the session lives");
        assert!(s.try_lock().is_ok(), "the lock is free while {id} computes");
        log.lock().unwrap().push(id.to_string());
    })));
    let mut img = image::GrayImage::from_pixel(300, 300, image::Luma([255]));
    for y in 50..250 {
        for x in 50..250 {
            img.put_pixel(x, y, image::Luma([0]));
        }
    }
    let png = f._dir.path().join("square.png");
    img.save(&png).unwrap();
    let r = call(
        &f,
        "execute",
        json!({ "command": "object.import", "params": { "path": png } }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let id = serde_json::from_str::<Value>(&text(&r)).unwrap()["id"].clone();
    let r = call(
        &f,
        "execute",
        json!({ "command": "object.retrace", "params": { "id": id, "settings": { "threshold": 90 } } }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let r = call(&f, "preview", json!({ "kind": "canvas", "max_px": 128 })).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    assert_eq!(
        *seen.lock().unwrap(),
        ["object.import", "object.retrace", "document.preview"]
    );
    let s = f.session.lock().unwrap();
    assert_eq!(s.doc().document.objects.len(), 1);
    assert_eq!(s.doc().undo.undo_len(), 2, "one undo step per command");
    assert!(s.last_agent_activity.is_some());
}

/// An agent simulates the job through execute: off the session lock, with
/// the grade and the metrics, and the run is kept in the document.
#[tokio::test]
async fn execute_job_simulate_returns_grade() {
    let f = connect().await;
    let plotters = f._dir.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("host.toml"),
        "id = \"host\"\nname = \"host\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.3\n",
    )
    .unwrap();
    f.session.lock().unwrap().profiles.reload().unwrap();
    exec(&f, "job.set_plotter", json!({ "id": "host" })).await;
    exec(
        &f,
        "object.import_svg",
        json!({ "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="50" height="50"/></svg>"#, "name": "square" }),
    )
    .await;
    let r = exec(&f, "job.simulate", json!({})).await;
    assert_eq!(r["mode"], "host", "{r}");
    assert_eq!(r["simulated"], true);
    assert_eq!(r["grade"], "good", "{r}");
    assert!(r["metrics"]["max_hausdorff_mm"].as_f64().is_some());
    assert!(f.session.lock().unwrap().last_sim().is_some());
    let r = exec(&f, "job.compare_strategies", json!({})).await;
    assert_eq!(r["strategies"].as_array().unwrap().len(), 3, "{r}");
    let r = call(
        &f,
        "preview",
        json!({ "kind": "simulation", "max_px": 128 }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    assert!(r.content.iter().any(|c| c.as_image().is_some()));
}

/// The MCP server sends project.save through its own path (save_unlocked)
/// and document.export off the lock (unlocked::execute). Both still refuse
/// an agent's write into the FlatCraft config directory and write nothing.
#[tokio::test]
async fn agent_writes_into_the_config_dir_are_refused() {
    let f = connect().await;
    let config = f.session.lock().unwrap().config_dir.clone();
    let r = call(
        &f,
        "execute",
        json!({ "command": "object.import_svg", "params": { "svg": SVG, "name": "box" } }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let project = config.join("sneaky.flatcraft");
    let r = call(
        &f,
        "execute",
        json!({ "command": "project.save", "params": { "path": project } }),
    )
    .await;
    assert_eq!(r.is_error, Some(true), "{}", text(&r));
    assert!(text(&r).contains("config directory"), "{}", text(&r));
    assert!(!project.exists());
    let svg = config.join("sneaky.svg");
    let r = call(
        &f,
        "execute",
        json!({ "command": "document.export", "params": { "path": svg, "format": "svg" } }),
    )
    .await;
    assert_eq!(r.is_error, Some(true), "{}", text(&r));
    assert!(text(&r).contains("config directory"), "{}", text(&r));
    assert!(!svg.exists());
}

/// A fixture whose session lists plotters through a `FakeFinder` with no
/// plotter, so no test touches the real USB bus.
async fn connect_without_usb() -> Fixture {
    use flatcraft_device::link::fake::FakeFinder;
    connect_on(Some(Arc::new(FakeFinder::new(Vec::new()))), |server| server).await
}

/// debug.report builds and writes the zip off the session lock, and an
/// agent's report into the config directory is refused and not written.
#[tokio::test]
async fn debug_report_runs_off_the_lock_and_refuses_the_config_dir() {
    use flatcraft_engine::session::UnlockedHook;
    let f = connect_without_usb().await;
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    let weak = Arc::downgrade(&f.session);
    let config = {
        let mut s = f.session.lock().unwrap();
        s.unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
            let s = weak.upgrade().expect("the session lives");
            assert!(s.try_lock().is_ok(), "the lock is free while {id} builds");
            log.lock().unwrap().push(id.to_string());
        })));
        s.config_dir.clone()
    };
    let sneaky = config.join("x.zip");
    let r = call(
        &f,
        "execute",
        json!({ "command": "debug.report", "params": { "path": sneaky } }),
    )
    .await;
    assert_eq!(r.is_error, Some(true), "{}", text(&r));
    assert!(text(&r).contains("config directory"), "{}", text(&r));
    assert!(!sneaky.exists());
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("report.zip");
    let r = call(
        &f,
        "execute",
        json!({ "command": "debug.report", "params": { "path": path } }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    assert_eq!(v["bytes"], json!(std::fs::metadata(&path).unwrap().len()));
    let r = call(
        &f,
        "execute",
        json!({ "command": "debug.report_inline", "params": { "rows": 10 } }),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    assert_eq!(
        v["report"]["format"],
        json!("flatcraft-debug-report"),
        "{v}"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        ["debug.report", "debug.report_inline"],
        "both built off the lock"
    );
    assert!(
        flatcraft_mcp::server::INSTRUCTIONS
            .contains("debug.report_inline shows the same report to you")
    );
}

/// Agents read a job's start check (jobs.get) before they confirm it
/// (jobs.start), and the old "the person confirms the send" wording is
/// gone: an agent's knife job waits for the person at its check.
#[test]
fn the_mcp_instructions_say_to_read_the_check_first() {
    let text = flatcraft_mcp::server::INSTRUCTIONS;
    let get = text.find("jobs.get").expect("names jobs.get");
    let start = text.find("jobs.start").expect("names jobs.start");
    assert!(get < start, "jobs.get comes first: {text}");
    assert!(text.contains("check"), "{text}");
    assert!(text.contains("machines.list"), "{text}");
    assert!(text.contains("machines.set_folder"), "{text}");
    assert!(text.contains("create_folder"), "{text}");
    assert!(text.contains("no folder yet"), "{text}");
    assert!(text.contains("pick a folder"), "{text}");
    assert!(
        !text.contains("with a window open the person confirms it"),
        "{text}"
    );
    assert!(!text.contains('\u{2014}'), "no em-dash");
}

/// A design with holes: a body, a window hole with an island in it, a belly
/// hole `{belly}` mm from the top, and an open line.
fn donkey(belly: u32) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H80V50H0Z" fill="#000"/>
<path d="M5 5H25V25H5Z" fill="#000"/>
<path d="M10 10H20V20H10Z" fill="#000"/>
<path d="M30 {belly}H50V{}H30Z" fill="#000"/>
<path d="M60 10L75 10" fill="none" stroke="#000" stroke-width="0.5"/>
</svg>"##,
        belly + 6
    )
}

/// The pixels of a preview's image.
async fn preview_pixels(f: &Fixture) -> image::RgbaImage {
    use base64::Engine;
    let r = call(f, "preview", json!({ "kind": "canvas", "max_px": 1024 })).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
    let img = r.content.iter().find_map(|c| c.as_image()).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&img.data)
        .unwrap();
    image::load_from_memory(&bytes).unwrap().to_rgba8()
}

/// The preview draws a twin of the document off the session lock. With a
/// shape edit it draws the edited shapes, exactly as a design drawn that
/// way from the start, and the document itself stays as it was.
#[tokio::test]
async fn preview_draws_the_shape_edits_and_leaves_the_document() {
    use flatcraft_engine::session::UnlockedHook;
    let f = connect().await;
    let id = exec(
        &f,
        "object.import_svg",
        json!({ "svg": donkey(40), "name": "donkey" }),
    )
    .await["id"]
        .clone();
    let unedited = preview_pixels(&f).await;
    // The belly hole up 2 mm.
    exec(
        &f,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    )
    .await;
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    let weak = Arc::downgrade(&f.session);
    f.session.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
        let s = weak.upgrade().expect("the session lives");
        assert!(s.try_lock().is_ok(), "the lock is free while {id} draws");
        log.lock().unwrap().push(id.to_string());
    })));
    let before = {
        let s = f.session.lock().unwrap();
        let o = &s.doc().document.objects[0];
        (
            o.geometry.clone(),
            o.shapes.clone(),
            o.transform,
            s.doc().undo.undo_len(),
            s.doc().dirty,
        )
    };
    let edited = preview_pixels(&f).await;
    assert_eq!(
        *seen.lock().unwrap(),
        ["document.preview"],
        "drawn on a twin"
    );
    {
        let s = f.session.lock().unwrap();
        let o = &s.doc().document.objects[0];
        assert!(
            Arc::ptr_eq(&before.0, &o.geometry),
            "the geometry is the same"
        );
        assert_eq!(before.1, o.shapes);
        assert_eq!(before.2, o.transform);
        assert_eq!(before.3, s.doc().undo.undo_len());
        assert_eq!(before.4, s.doc().dirty);
    }

    // The same design drawn with the belly 2 mm higher from the start.
    let g = connect().await;
    exec(
        &g,
        "object.import_svg",
        json!({ "svg": donkey(38), "name": "donkey" }),
    )
    .await;
    let drawn = preview_pixels(&g).await;
    assert_eq!(edited.dimensions(), drawn.dimensions());
    assert!(
        edited == drawn,
        "the preview shows the edited shapes in place"
    );
    assert!(edited != unedited, "the edit shows in the preview");
}

#[test]
fn instructions_name_the_materials_commands() {
    let text = flatcraft_mcp::server::INSTRUCTIONS;
    for id in [
        "materials.list",
        "materials.get",
        "materials.status",
        "materials.force_ladder",
    ] {
        assert!(text.contains(id), "{id} missing");
        assert!(flatcraft_engine::registry::get(id).is_some(), "{id}");
    }
    assert!(text.contains("Only the person rates cuts"), "{text}");
    assert!(!text.contains('\u{2014}'), "no em-dash");
}

#[test]
fn instructions_name_the_journal() {
    let text = flatcraft_mcp::server::INSTRUCTIONS;
    assert!(
        text.contains("jobs.list shows the queue and the history. journal.list finds the jobs of the past (by date, machine, material or text), with their files and settings, so you can answer how something was made. "),
        "{text}"
    );
}

#[test]
fn instructions_name_journal_note() {
    let text = flatcraft_mcp::server::INSTRUCTIONS;
    assert!(
        text.contains("When the person tells you something about a cut (\"note: the vinyl lifted\"), journal.note keeps it with the job; you can only add notes, never change or remove them."),
        "{text}"
    );
    assert!(!text.contains('\u{2014}'));
}

#[test]
fn instructions_say_how_tools_work() {
    let text = flatcraft_mcp::server::INSTRUCTIONS;
    assert!(text.contains("blades and pens"), "{text}");
    assert!(text.contains("tool_id"), "{text}");
    assert!(
        text.contains("only the person adds or changes them"),
        "{text}"
    );
}

/// Writing by hand takes seconds: the server answers other calls
/// meanwhile, and refuses a second handwriting.
#[tokio::test]
async fn agents_write_off_the_lock() {
    use flatcraft_engine::handwriting::{BUSY_AGENT, Handwriter, LineWriter, Strokes};
    use std::sync::mpsc;
    use std::time::Duration;
    const WAIT: Duration = Duration::from_secs(60);
    let f = connect().await;
    let (entered_tx, entered) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let ends = Mutex::new((entered_tx, release_rx));
    let pen: LineWriter = Arc::new(move |_, _, _, _| {
        let ends = ends.lock().unwrap();
        ends.0.send(()).unwrap();
        let _ = ends.1.recv_timeout(WAIT);
        Ok(Strokes {
            paths: Arc::new(vec![vec![[0.0, -1.0], [2.0, 0.0]]]),
            hard_to_read: false,
        })
    });
    f.session.lock().unwrap().handwriter = Arc::new(Handwriter::made_up("pen", pen));
    let args = json!({
        "command": "object.handwriting",
        "params": { "lines": ["Liebe Marta"], "at": { "x": 50.0, "y": 60.0 } },
    });
    let other = async {
        tokio::task::spawn_blocking(move || entered.recv_timeout(WAIT))
            .await
            .unwrap()
            .expect("it writes");
        let version = call(&f, "version", json!({})).await;
        assert_ne!(version.is_error, Some(true), "{}", text(&version));
        let second = call(&f, "execute", args.clone()).await;
        assert_eq!(second.is_error, Some(true));
        assert!(text(&second).contains(BUSY_AGENT), "{}", text(&second));
        release.send(()).unwrap();
    };
    let (written, ()) = tokio::join!(call(&f, "execute", args.clone()), other);
    assert_ne!(written.is_error, Some(true), "{}", text(&written));
    let reply: Value = serde_json::from_str(&text(&written)).unwrap();
    assert_eq!(reply["written"], json!([1]));
}

/// A client that cancels its call stops the writing: nobody waits for it
/// any more, and the next one can write.
#[tokio::test]
async fn a_cancelled_call_stops_the_writing() {
    use flatcraft_engine::handwriting::{Handwriter, LineWriter, Strokes};
    use rmcp::model::{CallToolRequest, ClientRequest};
    use rmcp::service::PeerRequestOptions;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    const WAIT: Duration = Duration::from_secs(20);
    let f = connect().await;
    let (events_tx, events) = mpsc::channel();
    let events_tx = Mutex::new(events_tx);
    let pen: LineWriter = Arc::new(move |_, _, _, control| {
        let events = events_tx.lock().unwrap();
        events.send("writes").unwrap();
        // The network looks at its control between two steps, too.
        let end = Instant::now() + WAIT;
        while !control.is_cancelled() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        let cancelled = control.is_cancelled();
        events
            .send(if cancelled { "stopped" } else { "went on" })
            .unwrap();
        Ok(Strokes {
            paths: Arc::new(vec![vec![[0.0, -1.0], [2.0, 0.0]]]),
            hard_to_read: false,
        })
    });
    let handwriter = Arc::new(Handwriter::made_up("pen", pen));
    f.session.lock().unwrap().handwriter = handwriter.clone();
    let args = json!({
        "command": "object.handwriting",
        "params": { "lines": ["one", "two"], "at": { "x": 50.0, "y": 60.0 } },
    });
    let params =
        CallToolRequestParams::new("execute").with_arguments(args.as_object().unwrap().clone());
    let request = ClientRequest::CallToolRequest(CallToolRequest::new(params));
    let running = f
        .client
        .send_cancellable_request(request, PeerRequestOptions::default())
        .await
        .unwrap();
    let next = async |events: mpsc::Receiver<&'static str>| {
        tokio::task::spawn_blocking(move || (events.recv_timeout(2 * WAIT), events))
            .await
            .unwrap()
    };
    let (first, events) = next(events).await;
    assert_eq!(first, Ok("writes"));
    running.cancel(None).await.unwrap();
    let (then, _events) = next(events).await;
    assert_eq!(then, Ok("stopped"));
    // The second line is not started, and nothing is stored.
    let end = Instant::now() + WAIT;
    while handwriter.busy().is_some() {
        assert!(Instant::now() < end, "the turn is free again");
        tokio::task::yield_now().await;
    }
    let s = f.session.lock().unwrap();
    assert!(s.doc().document.objects.is_empty());
}

/// The cut list over the wire: put a design on it, read it, cut it twice in
/// one job.
#[tokio::test]
async fn an_agent_uses_the_cut_list() {
    let f = connect().await;
    // The output folder of the fixture lies in the config folder.
    let out = tempfile::tempdir().unwrap();
    {
        let mut s = f.session.lock().unwrap();
        s.machines = flatcraft_engine::machines::Machines::seeded(Some(out.path().into()));
        s.machines.save(f._dir.path()).unwrap();
    }
    let r = call(&f, "list_commands", json!({ "filter": "cut_list." })).await;
    for id in ["get", "add", "set", "remove", "cut_together"] {
        let id = format!("cut_list.{id}");
        assert!(text(&r).contains(&id), "{id}: {}", text(&r));
    }
    let svg = json!({ "svg": SVG, "name": "box" });
    exec(&f, "object.import_svg", svg).await;
    let added = exec(&f, "cut_list.add", json!({ "name": "Fox" })).await;
    let id = &added["id"];
    let got = exec(&f, "cut_list.get", json!({})).await;
    assert_eq!(got["entries"], json!([added]));
    let made = exec(
        &f,
        "cut_list.cut_together",
        json!({ "entries": [{ "id": id, "count": 2 }] }),
    )
    .await;
    assert_eq!(made["placed"][0]["count"], 2, "{made}");
    assert_eq!(made["state"], "done", "{made}");
    let r = call(
        &f,
        "execute",
        json!({ "command": "cut_list.set", "params": { "id": id, "count": 0 } }),
    )
    .await;
    assert_eq!(r.is_error, Some(true));
    assert!(
        text(&r).contains("count must be from 1 to 500"),
        "{}",
        text(&r)
    );
    exec(&f, "cut_list.remove", json!({ "id": id })).await;
    let got = exec(&f, "cut_list.get", json!({})).await;
    assert_eq!(got["entries"], json!([]));
}

/// With a ticked job an agent's command goes around what that job cut, and
/// names a job whose outline is gone.
#[tokio::test]
async fn an_agent_goes_around_earlier_cuts() {
    use flatcraft_engine::{cutlog::JobEnd, earlier, jobs, outlines, session::Origin};
    const CAMEO: &str = "silhouette-cameo-2";
    let f = connect().await;
    let id = {
        let mut s = f.session.lock().unwrap();
        let info = flatcraft_device::PresetInfo {
            id: CAMEO.into(),
            name: "Kitchen".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        s.machines.add(&info, false);
        s.machines.save(f._dir.path()).unwrap();
        for (command, params) in [
            ("job.set_plotter", json!({ "id": CAMEO })),
            ("job.set_media", json!({ "id": "mat-12x12" })),
            (
                "job.set_material",
                json!({ "id": "adhesive-vinyl-permanent" }),
            ),
            (
                "steps.set",
                json!({ "id": 1, "speed": 5, "force": 10, "passes": 1 }),
            ),
            ("object.import_svg", json!({ "svg": SVG, "name": "box" })),
        ] {
            s.execute(command, params, Origin::User).unwrap();
        }
        let doc = s.doc().id();
        let machine = s.destination(doc).unwrap().machine.unwrap();
        let job = jobs::freeze(&s, doc, &machine, None, None).unwrap();
        outlines::write(f._dir.path(), &job, "then-0", &JobEnd::Done).unwrap();
        let key = earlier::key(&s).unwrap();
        earlier::set(&mut s, &key, true).unwrap();
        let picked = earlier::Look::of(&s).unwrap();
        let picked = picked.pick(&["then-0".into(), "gone-0".into()]);
        earlier::set_jobs(&mut s, picked).unwrap();
        s.doc().document.objects[0].id.0
    };
    let execute = async |command: &str, params: Value| -> Value {
        let r = call(
            &f,
            "execute",
            json!({ "command": command, "params": params }),
        )
        .await;
        assert_ne!(r.is_error, Some(true), "{command}: {}", text(&r));
        serde_json::from_str(&text(&r)).unwrap()
    };
    // The box lies where the job cut one.
    let check = execute("document.check", json!({})).await.to_string();
    assert!(check.contains("on_earlier_cut"), "{check}");
    assert!(!check.contains("not read yet"), "{check}");
    let near = execute("object.move", json!({ "ids": [id], "dx_mm": 1.0 })).await;
    assert_eq!(near["earlier_cuts"]["too_near"], json!([id]), "{near}");
    let moved = execute("arrange.next_to_earlier_cuts", json!({})).await;
    assert_eq!(moved["placed"], "moved", "{moved}");
    let arranged = execute("arrange.auto", json!({ "ids": [id] })).await;
    let earlier = &arranged["earlier_cuts"];
    assert_eq!(earlier["too_near"], json!([]), "{arranged}");
    let missing = earlier["missing"].as_array().unwrap();
    assert_eq!(missing.len(), 1, "{arranged}");
    let warnings = earlier["warnings"].to_string();
    assert!(warnings.contains("I do not know where"), "{warnings}");
    // It reads what is ticked, and names a job itself for one call.
    let told = execute("earlier.get", json!({})).await;
    assert_eq!(told["on"], true, "{told}");
    let ticked = &told["sheets"][0]["ticked"];
    assert_eq!(*ticked, json!(["then-0", "gone-0"]), "{told}");
    let named = json!({ "ids": [id], "around": ["then-0"] });
    let placed = execute("object.place_beside", named).await;
    assert_eq!(placed["around"]["jobs"][0]["id"], "then-0", "{placed}");
    assert_eq!(placed["around"]["too_near"], json!([]), "{placed}");
    assert_eq!(execute("earlier.get", json!({})).await, told);
}
