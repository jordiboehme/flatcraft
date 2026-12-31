//! The MCP tools on top of the command registry.

use std::sync::{Arc, Mutex};

use flatcraft_engine::commands::sources::{self, CheckResult};
use flatcraft_engine::handwriting::Pace;
use flatcraft_engine::registry;
use flatcraft_engine::session::{CommandError, Origin, Session};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{OnChange, SharedSession};

/// What the server tells a connecting agent.
pub const INSTRUCTIONS: &str = "FlatCraft prepares and sends cutting plotter jobs. \
Every length is in millimetres. The origin 0,0 is the 0,0 of the grid printed on the selected mat, x runs right and y runs down. \
On a mat, or on a roll with Start at the origin off, objects must stay inside the cutting area, which the document tool (document.state) reports as cutting_area_mm. \
On a roll (document.state mat.kind roll) the cutting area is as long as the design; limit_area_mm is how far it may grow. \
On a roll the job starts at the origin by default: the cut moves, the objects in the document do not (job.set_start_at_origin). Then only the size of the whole job counts and not where the objects lie, also beside the roll or at negative coordinates. \
A machine can list its blades and pens (machines.list): steps.set with tool_id picks one for a step, only the person adds or changes them, and tool_note and values_note of a step say what to tell the person. \
Use list_commands to find commands, describe_command for the parameters of one, execute to run it, \
document to read the state and preview to see the result as a PNG. \
Materials: materials.list finds a material (search text, type, brand) with the person's own setting and FlatCraft's suggestion for a machine; \
materials.get shows one in full (facts, tips, notes, the suggestion per pool and the rated cuts); materials.status counts the database; \
set a step's material with job.set_material and try values with job.set_overrides. When nothing is known about a material, or a cut went wrong, \
materials.force_ladder adds a force ladder around the suggestion for the person to cut and rate. Only the person rates cuts, saves a setting, \
writes material notes or makes own materials, in the window. \
job.send sends the active document to a machine (machines.list names them). Without a machine_id it goes where the Send button in Prepare says: \
the machine the person picked for it in the window, which you cannot change; with no pick or no window, the machine of its plotter used last. \
File Output and export machines write their files at once and the call returns them. \
job.save_file saves what a plotter would get as files instead, for example for a USB stick: nothing is cut, so you need no permission. \
A machine saves into its own folder: machines.list shows each machine's save_mode (remember or ask) and its folder (or \"no folder yet\"). \
To set a machine's folder, ask the person for one and run machines.set_folder; add create_folder: true only when the person agreed to create a folder that does not exist. \
A machine set to ask on every send keeps that: it is the person's choice, and machines.set_folder refuses it. \
A send to a machine with no usable folder (it asks on every send, has no folder yet, or its folder is gone) is queued and waits for the person to pick a folder at the window \
(jobs.get shows state waiting and \"Waiting for you: pick a folder\"); jobs.start does not answer it, but you may cancel it. \
Without a window nobody can pick, so such a send is refused: set a folder with machines.set_folder first. \
A job on a plotter or the test machine waits at its start check. Read the check first with jobs.get (machine, mat, material, material_colour: the colour of the sheet or pen to load, for the first step only this says it, tool and blade setting, hand_actions: what the person does by hand, machine_changes: what FlatCraft changes on its own), tell the person what it says, \
and only then confirm it with jobs.start. jobs.start works only if the person turned on 'Allow agents to start jobs'; otherwise the person starts the job at the FlatCraft window, \
and without a window the send is refused. You may always pause, stop or cancel a job (jobs.pause, jobs.stop, jobs.cancel). jobs.list shows the queue and the history. \
journal.list finds the jobs of the past (by date, machine, material or text), with their files and settings, so you can answer how something was made. \
When the person tells you something about a cut (\"note: the vinyl lifted\"), journal.note keeps it with the job; you can only add notes, never change or remove them. \
The cut list in Jobs collects designs, also from several projects, to cut them in one job: cut_list.get reads it, cut_list.add puts a copy of a design on it (nothing is cut), \
and cut_list.cut_together packs the ones you name onto one sheet and sends them by the rules of job.send; tell the person what it returns in left. \
The person may leave the vinyl on the mat and cut the next design beside the last one: earlier.get lists the jobs that were cut on such a sheet and which the person ticked. \
Ask which of them are on the sheet, then name them in around of arrange.auto, object.place_beside or cut_list.cut_together: it counts for that call only. Only the person ticks jobs, and the check before the cut goes by the ticks. \
Problems come as issues you can act on: object.import and object.import_svg return report.issues, document.check checks objects again, \
and job.preview returns issues (with ready false instead of an error) when nothing can be cut, objects are off the mat or the job is too large for the roll. \
When an import's reply has colours, ask the person whether each colour should be its own step, then run object.split_by_colour. \
Each issue has a stable code, a severity (info, warning or error), object_ids, paths, message (the text the person sees), hint, \
and fixes: a list of {label, description, command, args}; run a fix with execute {command, params: args}. No fix means: follow the hint. \
Codes: open_paths, hairline, below_min_feature, fill_ignored, thin_slivers, outside_area, larger_than_area, job_too_large, missing_font, clip_ignored, images_skipped, \
dashes_unusable, parts_left_out, no_paths, nothing_traced, trace_downscaled, dpi_ignored, shapes_dropped, floating_islands, strokes_cut_once, objects_close, objects_overlap, group_objects_close, weld_split, offset_vanished, offset_parts_lost, offset_band_thin, shapes_cross, shapes_hidden, auto_arrange_overflow, auto_copy_overflow, bridge_thin, bridge_unused, dash_too_short, too_many_dashes, line_styles_unused, lines_cut_nowhere, handwriting_blade, on_earlier_cut, points_left_out (import report and document.check; objects_close, objects_overlap and group_objects_close are hints \
about close objects, never blocking, with \"Ignore for this object pair\" (document.ignore_issue) or \"Ignore for this group\" (document.ignore_group_hint)); an issue with hidden: true is one the person hid in this project: leave it alone unless they ask; \
empty_document, hidden, skipped, cut_alone, too_small (job.preview, nothing to cut; cut_alone: a test pattern a job.send with ids cut on its own already, put it back with job.put_back). describe_command document.check explains each code. \
When a cut went wrong, run job.troubleshoot {symptom: not_through, tore_or_dragged, pieces_moved or wrong_place_or_size}: it returns the checklist \
the window's \"It didn't cut right...\" helper shows, in order, so give the same advice in the same order. Its items have fixes in the same shape; \
speed, force and passes fixes change only this job's overrides, never the material or the plotter preset. Propose them to the person: you may run them, but the person decides when a cut starts. \
When something went wrong with a plotter or a job, debug.report writes a zip the person can attach to a bug report; debug.report_inline shows the same report to you.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListArgs {
    /// Only commands whose id, title or description contains this text (case-insensitive).
    #[serde(default)]
    pub filter: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DescribeArgs {
    /// Command id, like `object.move`.
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExecuteArgs {
    /// Command id, like `object.move`.
    pub command: String,
    /// The command's parameters as an object (see describe_command). Omit for none.
    #[serde(default)]
    pub params: Option<Value>,
}

/// What to draw. "canvas": media, cutting area and what is cut of the objects. "path": planned toolpaths in cut order. "simulation": the simulated blade tip coloured by deviation (job.simulate).
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum PreviewKind {
    Canvas,
    Path,
    Simulation,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewArgs {
    pub kind: PreviewKind,
    /// Larger image side in px, 64 to 4096 (default 1024).
    #[serde(default)]
    pub max_px: Option<u32>,
}

/// Runs `document.check_sources` for an agent without holding the session
/// lock while files are hashed. Tests replace it.
pub type SourceChecker = Arc<dyn Fn(&Mutex<Session>) -> (CheckResult, bool) + Send + Sync>;

/// The MCP server. Cheap to clone.
#[derive(Clone)]
pub struct FlatcraftMcp {
    session: SharedSession,
    on_change: OnChange,
    source_check: SourceChecker,
    tool_router: ToolRouter<Self>,
}

fn text_ok(value: &Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(value.to_string())])
}

fn text_err(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

fn error_result(e: &CommandError) -> CallToolResult {
    text_err(e.to_string())
}

#[tool_router]
impl FlatcraftMcp {
    pub fn new(session: SharedSession, on_change: OnChange) -> Self {
        Self {
            session,
            on_change,
            source_check: Arc::new(sources::check_unlocked),
            tool_router: Self::tool_router(),
        }
    }

    /// Runs the agent's `document.check_sources` with `f` instead of
    /// [`sources::check_unlocked`] (tests).
    pub fn with_source_check(
        mut self,
        f: impl Fn(&Mutex<Session>) -> (CheckResult, bool) + Send + Sync + 'static,
    ) -> Self {
        self.source_check = Arc::new(f);
        self
    }

    /// `document.check_sources` without params: stat and compare under the
    /// lock, hash without it, on tokio's blocking pool.
    async fn check_sources(&self) -> CallToolResult {
        let session = Arc::clone(&self.session);
        let check = Arc::clone(&self.source_check);
        let done = tokio::task::spawn_blocking(move || {
            session
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .mark_agent_activity();
            check(&session).0.to_json()
        })
        .await;
        match done {
            Ok(v) => text_ok(&v),
            Err(_) => text_err("The call stopped with an internal error"),
        }
    }

    /// `project.save` with the thumbnail drawn and the file written
    /// without the session lock, so the window keeps drawing meanwhile.
    async fn save(&self, params: Value) -> CallToolResult {
        let session = Arc::clone(&self.session);
        let on_change = Arc::clone(&self.on_change);
        let done = tokio::task::spawn_blocking(move || {
            let r =
                flatcraft_engine::commands::project::save_unlocked(&session, params, Origin::Agent);
            on_change();
            r
        })
        .await;
        match done {
            Ok(Ok(v)) => text_ok(&v),
            Ok(Err(e)) => error_result(&e),
            Err(_) => text_err("The call stopped with an internal error"),
        }
    }

    /// Runs the command `id` with its slow part off the session lock
    /// ([`flatcraft_engine::unlocked::execute`]) on tokio's blocking pool,
    /// so the window keeps drawing while an agent imports, traces, opens,
    /// plans or draws. Tells the GUI afterwards only if `notify`. A call
    /// the client cancels (`context`), or whose connection ends, stops
    /// writing by hand; any other command runs to its end.
    async fn unlocked(
        &self,
        context: RequestContext<RoleServer>,
        notify: bool,
        id: String,
        params: Value,
    ) -> Result<Result<Value, CommandError>, CallToolResult> {
        let session = Arc::clone(&self.session);
        let on_change = Arc::clone(&self.on_change);
        let pace = Arc::new(Pace::new());
        let stop = Arc::clone(&pace);
        let watch = tokio::spawn(async move {
            context.ct.cancelled().await;
            stop.stop();
        });
        let done = tokio::task::spawn_blocking(move || {
            let r = flatcraft_engine::unlocked::execute_stoppable(
                &session,
                &id,
                params,
                Origin::Agent,
                pace,
            );
            if notify {
                on_change();
            }
            r
        })
        .await;
        watch.abort();
        done.map_err(|_| text_err("The call stopped with an internal error"))
    }

    /// Runs `f` on the session on tokio's blocking pool. The lock is never held
    /// across an await. Marks the agent activity; tells the GUI afterwards only if `notify`.
    async fn with_session<T: Send + 'static>(
        &self,
        notify: bool,
        f: impl FnOnce(&mut Session) -> T + Send + 'static,
    ) -> Result<T, CallToolResult> {
        let session = Arc::clone(&self.session);
        let on_change = Arc::clone(&self.on_change);
        tokio::task::spawn_blocking(move || {
            let mut s = session.lock().unwrap_or_else(|p| p.into_inner());
            s.mark_agent_activity();
            let out = f(&mut s);
            drop(s);
            if notify {
                on_change();
            }
            out
        })
        .await
        .map_err(|_| text_err("The call stopped with an internal error"))
    }

    #[tool(
        description = "App version, the active plotter and material, and whether a FlatCraft window is open. No input."
    )]
    async fn version(&self) -> CallToolResult {
        match self
            .with_session(false, |s| {
                let job = &s.doc().document.job;
                json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "plotter": job.plotter_id,
                    "material": job.primary().material_id,
                    "window_open": s.has_ui,
                })
            })
            .await
        {
            Ok(v) => text_ok(&v),
            Err(e) => e,
        }
    }

    #[tool(
        description = "List the commands: id, title and a one-line description. Optional filter: text that the id, title or description contains."
    )]
    async fn list_commands(&self, Parameters(args): Parameters<ListArgs>) -> CallToolResult {
        let filter = args
            .filter
            .map(|f| f.to_lowercase())
            .filter(|f| !f.is_empty());
        let list: Vec<Value> = registry::all()
            .iter()
            .filter(|c| {
                filter.as_ref().is_none_or(|f| {
                    [c.id(), c.title(), c.description()]
                        .iter()
                        .any(|t| t.to_lowercase().contains(f.as_str()))
                })
            })
            .map(|c| {
                json!({
                    "id": c.id(),
                    "title": c.title(),
                    "description": first_sentence(c.description()),
                })
            })
            .collect();
        // Not a session call, but still agent activity.
        let _ = self.with_session(false, |_| ()).await;
        text_ok(&Value::Array(list))
    }

    #[tool(
        description = "The full description and the JSON schema of one command's parameters. Input: id. The schema has its definitions inlined (no $ref)."
    )]
    async fn describe_command(&self, Parameters(args): Parameters<DescribeArgs>) -> CallToolResult {
        let _ = self.with_session(false, |_| ()).await;
        let Some(c) = registry::get(&args.id) else {
            return error_result(&CommandError::UnknownCommand(args.id));
        };
        let schema = serde_json::to_value(c.params_schema()).unwrap_or(Value::Null);
        text_ok(&json!({
            "id": c.id(),
            "title": c.title(),
            "description": c.description(),
            "mutates_document": c.mutates_document(),
            "schema": inline_defs(schema),
        }))
    }

    #[tool(
        description = "Run a command (see list_commands and describe_command) as an agent. Input: command, params (an object). Returns the command's JSON; a failure is a tool error with the reason."
    )]
    async fn execute(
        &self,
        Parameters(args): Parameters<ExecuteArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let params = args.params.unwrap_or_else(|| json!({}));
        let params = if params.is_null() { json!({}) } else { params };
        let command = args.command;
        if command == "document.check_sources" && params.as_object().is_some_and(|o| o.is_empty()) {
            return self.check_sources().await;
        }
        if command == "project.save" {
            return self.save(params).await;
        }
        // `job.send` plans and simulates off the lock for a simulator.
        // The files of earlier cuts are read off it too.
        if flatcraft_engine::unlocked::may_run_unlocked(&command)
            || flatcraft_engine::earlier::may_read(&command)
        {
            return match self.unlocked(context, true, command, params).await {
                Ok(Ok(v)) => text_ok(&v),
                Ok(Err(e)) => error_result(&e),
                Err(e) => e,
            };
        }
        match self
            .with_session(true, move |s| s.execute(&command, params, Origin::Agent))
            .await
        {
            Ok(Ok(v)) => text_ok(&v),
            Ok(Err(e)) => error_result(&e),
            Err(e) => e,
        }
    }

    #[tool(description = "The state of the active document (document.state). No input.")]
    async fn document(&self) -> CallToolResult {
        match self
            .with_session(false, |s| {
                s.execute("document.state", json!({}), Origin::Agent)
            })
            .await
        {
            Ok(Ok(v)) => text_ok(&v),
            Ok(Err(e)) => error_result(&e),
            Err(e) => e,
        }
    }

    #[tool(
        description = "Draw the active document as a PNG image. Input: kind ('canvas', 'path' or 'simulation'), optional max_px (64 to 4096, default 1024)."
    )]
    async fn preview(
        &self,
        Parameters(args): Parameters<PreviewArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let mut params = json!({ "kind": match args.kind { PreviewKind::Canvas => "canvas", PreviewKind::Path => "path", PreviewKind::Simulation => "simulation" } });
        if let Some(px) = args.max_px {
            params["max_px"] = json!(px);
        }
        let r = match self
            .unlocked(context, false, "document.preview".into(), params)
            .await
        {
            Ok(r) => r,
            Err(e) => return e,
        };
        match r {
            Ok(v) => {
                let Some(png) = v["png_base64"].as_str() else {
                    return text_err("The preview has no image");
                };
                CallToolResult::success(vec![
                    ContentBlock::image(png, "image/png"),
                    ContentBlock::text(
                        json!({ "width": v["width"], "height": v["height"] }).to_string(),
                    ),
                ])
            }
            Err(e) => error_result(&e),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for FlatcraftMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("flatcraft", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// The first sentence of a description, for lists.
fn first_sentence(text: &str) -> &str {
    match text.find(". ") {
        Some(i) => &text[..=i],
        None => text,
    }
}

/// Replaces every `{"$ref": "#/$defs/X"}` by the definition and drops `$defs`.
/// Some MCP clients cannot follow `$ref`, so the schema stands alone. A cyclic
/// definition keeps its `$ref` (and the `$defs` stay) after a few levels.
pub fn inline_defs(mut schema: Value) -> Value {
    let defs = schema
        .as_object_mut()
        .and_then(|o| o.remove("$defs"))
        .unwrap_or(Value::Null);
    let mut out = resolve(schema, &defs, 0);
    if contains_ref(&out)
        && let (Some(o), Value::Object(_)) = (out.as_object_mut(), &defs)
    {
        o.insert("$defs".into(), defs);
    }
    out
}

fn contains_ref(v: &Value) -> bool {
    match v {
        Value::Object(o) => o.contains_key("$ref") || o.values().any(contains_ref),
        Value::Array(a) => a.iter().any(contains_ref),
        _ => false,
    }
}

fn resolve(v: Value, defs: &Value, depth: u32) -> Value {
    match v {
        Value::Object(mut o) => {
            if depth < 8
                && let Some(Value::String(r)) = o.get("$ref")
                && let Some(name) = r.strip_prefix("#/$defs/")
                && let Some(def) = defs.get(name)
            {
                let mut target = resolve(def.clone(), defs, depth + 1);
                // Keep sibling keywords such as a description next to the $ref.
                if let Value::Object(t) = &mut target {
                    o.remove("$ref");
                    for (k, val) in o {
                        t.insert(k, resolve(val, defs, depth + 1));
                    }
                }
                return target;
            }
            Value::Object(
                o.into_iter()
                    .map(|(k, val)| (k, resolve(val, defs, depth)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.into_iter().map(|x| resolve(x, defs, depth)).collect()),
        other => other,
    }
}
