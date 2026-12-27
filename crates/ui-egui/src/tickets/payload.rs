//! What a report sends: built from the boxes the user ticked and nothing else. Each attachment's
//! text is the text the dialog shows; the design goes only when its box is ticked.

use serde::Deserialize;
use serde_json::{Value, json};

/// The kind of ticket.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
pub enum Kind {
    #[default]
    Bug,
    Feature,
    Question,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Bug, Kind::Feature, Kind::Question];
    pub fn id(self) -> &'static str {
        match self {
            Self::Bug => "bug",
            Self::Feature => "feature",
            Self::Question => "question",
        }
    }
}

/// The attachment boxes. Everything about the design is off until ticked; the design file
/// is off by default. A crash report's details (`crash`, the report's JSON, never its minidump)
/// start ticked, as the log does: they are what makes a crash fixable, the person sees them and can
/// untick them, and nothing is sent until they press Submit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
pub struct Ticks {
    pub system: bool,
    pub repro: bool,
    pub log: bool,
    pub screenshot: bool,
    pub design: bool,
    pub crash: bool,
    /// The failing operation's kernel case: only the geometry it took, as a rig entry. Off until
    /// ticked, like the design.
    #[serde(default)]
    pub kernel_case: bool,
}

impl Default for Ticks {
    fn default() -> Self {
        Self { system: true, repro: true, log: true, screenshot: true, design: false, crash: true, kernel_case: false }
    }
}

/// The operation that failed, as the command API took it: what a triager replays on the
/// attached design (`solidcraft-cli run replay.json --in design.sc`).
#[derive(Clone, Debug, Default, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
pub struct Failing {
    /// The command id (`solid.fillet`), when the failure came from one.
    pub command: Option<String>,
    /// Its parameters exactly as the command API takes them.
    pub params: Option<Value>,
    pub error: String,
    /// `solidcore-ops`, `solidcore-kernel` or `app`, from the error's type.
    pub origin: Option<String>,
    /// The kernel's error code or type name, when there is one.
    pub code: Option<String>,
    /// The stable code of the kernel call the failure was made from (`repro.failing.code`), by
    /// which the ticket server groups identical failures: present only when it was made from one.
    #[serde(default)]
    pub failure_code: Option<solidcraft_engine::kernel::ErrorCode>,
}

/// What the dialog collected, shown to the user before anything is sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Evidence {
    /// App version, commit, target, OS and GPU: the exact text shown.
    pub system: String,
    /// The same as fields.
    pub system_fields: serde_json::Map<String, Value>,
    pub app_version: String,
    pub os: String,
    /// How the session started and where the design is: `session_start`, the design's hash,
    /// its format version and the undo steps around it. Nothing of its content.
    pub session: serde_json::Map<String, Value>,
    /// The failed operation, when the report is about one.
    pub failing: Option<Failing>,
    /// The commands run before it, oldest first (`repro.steps`), opens and selections included.
    pub steps: Vec<Value>,
    /// The last lines of the log.
    pub log: Vec<String>,
    /// The 3D view as PNG.
    pub screenshot: Option<Vec<u8>>,
    /// The design the report is about: its file name and bytes.
    pub design: Option<(String, Vec<u8>)>,
    /// Where that design came from when it is not the one open (a crash report's copy, a design
    /// left for recovery), or why there is none: the message the dialog shows.
    pub design_from: Option<&'static str>,
    /// A crash report: its id and JSON.
    pub crash: Option<(String, String)>,
    /// Pictures the person attached themselves (an annotated screenshot, a photo): each file's
    /// name and PNG or JPEG bytes, sent as they are, as screenshots.
    pub images: Vec<(String, Vec<u8>)>,
    /// The failed operation rebuilt as a kernel rig case ([`solidcraft_engine::kernel_case`]):
    /// the geometry the failing operation took, not the design.
    pub kernel_case: Option<solidcraft_engine::kernel_case::KernelCase>,
}

/// The most pictures a report takes from the person.
pub const MAX_IMAGES: usize = 5;
/// The largest picture a report takes from the person: the same as the design it attaches.
pub const MAX_IMAGE_BYTES: usize = solidcraft_engine::crash::MAX_DESIGN_BYTES;

/// The type of a picture a report takes, by its bytes rather than its name: PNG or JPEG only.
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else {
        None
    }
}

/// One file to upload.
#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
pub struct File {
    pub name: String,
    pub content_type: String,
    pub kind: String,
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// The upload the server opened for it, once it did (to resume).
    #[serde(default)]
    pub upload: Option<String>,
    #[serde(default)]
    pub done: bool,
}

/// A report ready to send, or waiting in the queue: the ticket and its files. Holds no token.
#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
pub struct Outgoing {
    pub ticket: Value,
    pub files: Vec<File>,
    /// The ticket's number once the server filed it (a resumed report then only uploads).
    #[serde(default)]
    pub filed: Option<u64>,
    /// The dialog whose form it was sent from in this run (0: none, or an earlier run's): what
    /// tells two reports with the same text apart (#26540).
    #[serde(skip)]
    pub form: u64,
}

/// What the user typed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    pub app: String,
    pub kind: Kind,
    pub title: String,
    pub description: String,
}

/// The longest title the server takes.
pub const MAX_TITLE: usize = 200;
pub const MAX_DESCRIPTION: usize = 20_000;

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The failed operation's JSON as the ticket carries it.
pub fn failing_json(f: &Failing) -> Value {
    let mut v = json!({ "error": cut(&f.error, 20_000) });
    if let Some(c) = &f.command {
        v["command"] = json!(c);
    }
    if let Some(p) = &f.params {
        v["params"] = p.clone();
    }
    if let Some(o) = &f.origin {
        v["error_origin"] = json!(o);
    }
    if let Some(c) = &f.code {
        v["error_code"] = json!(c);
    }
    if let Some(c) = &f.failure_code {
        v["code"] = json!({"call": c.call, "kind": c.kind, "operation": c.operation});
    }
    v
}

/// The text of "The failed operation", as the dialog shows it: exactly what is sent, `design`
/// when the design's box is ticked.
pub fn repro_text(evidence: &Evidence, design: bool) -> String {
    solidcraft_engine::doc::json_layout::to_pretty_json(&repro_json(evidence, design)).unwrap_or_default()
}

/// What "The failed operation" sends: the session, the recent steps and the failed operation.
/// A step's parameters and file name (names of things in the design) go only with the design
/// (`design`), whose history holds them anyway.
pub fn repro_json(evidence: &Evidence, design: bool) -> Value {
    let mut v = Value::Object(evidence.session.clone());
    if !evidence.steps.is_empty() {
        let steps = evidence.steps.iter().map(|s| {
            let mut s = s.clone();
            if !design && let Some(o) = s.as_object_mut() {
                o.remove("params");
                o.remove("file");
            }
            s
        });
        v["steps"] = Value::Array(steps.collect());
    }
    if let Some(f) = &evidence.failing {
        v["failing"] = failing_json(f);
    }
    v
}

/// Who agreed to the attachments: the person at the dialog, or an agent's call (with whoever
/// confirmed the design or crash report, if anyone did).
#[derive(Clone, Debug, PartialEq)]
pub enum Via {
    Dialog,
    Agent { confirmed_by: Option<String> },
}

/// The report for `form` with the boxes in `ticks` and nothing more.
pub fn build(form: &Form, ticks: Ticks, evidence: &Evidence, client: &str) -> Outgoing {
    build_via(form, ticks, evidence, client, &Via::Dialog)
}

pub fn build_via(form: &Form, ticks: Ticks, evidence: &Evidence, client: &str, via: &Via) -> Outgoing {
    // A box with nothing behind it sends nothing, and the consent record says so.
    let ticks = Ticks {
        system: ticks.system && !evidence.system.is_empty(),
        repro: ticks.repro,
        log: ticks.log && !evidence.log.is_empty(),
        screenshot: ticks.screenshot && evidence.screenshot.is_some(),
        design: ticks.design && evidence.design.is_some(),
        crash: ticks.crash && evidence.crash.is_some(),
        kernel_case: ticks.kernel_case && evidence.kernel_case.is_some(),
    };
    let kinds: Vec<&str> = [
        (ticks.system, "system"),
        (ticks.repro, "repro"),
        (ticks.log, "log"),
        // The person's own pictures go as screenshots: they chose each one.
        (ticks.screenshot || !evidence.images.is_empty(), "screenshot"),
        (ticks.design, "design"),
        (ticks.crash, "crash"),
        (ticks.kernel_case, "kernel_case"),
    ]
    .into_iter()
    .filter_map(|(on, k)| on.then_some(k))
    .collect();
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // A ticked kernel case box is the person's "build a test case from this": the case (and the
    // model, if it goes too) may be kept privately in SolidCraft's test set (`retain`), which the
    // box's note says. Nothing else the app sends is: the model alone reproduces this report only.
    // The public CC0 test case (`public_test_case`) is never chosen here: the report's page asks
    // it, and that page has the last word on both.
    let mut consent = json!({
        "kinds": kinds,
        "at": solidcraft_engine::crash::utc(now),
        "client": client,
        "agreements": {"retain": ticks.kernel_case, "public_test_case": false},
    });
    match via {
        Via::Dialog => consent["via"] = json!("dialog"),
        Via::Agent { confirmed_by } => {
            consent["via"] = json!("agent");
            if let Some(who) = confirmed_by {
                consent["confirmed_by"] = json!(who);
            }
        }
    }
    let mut ticket = json!({
        "app": if form.app.is_empty() { super::api::DEFAULT_APP } else { form.app.as_str() },
        "title": cut(form.title.trim(), MAX_TITLE),
        "body": cut(&form.description, MAX_DESCRIPTION),
        "type": form.kind.id(),
        "consent": consent,
    });
    if ticks.system {
        let mut system = evidence.system_fields.clone();
        system.insert("text".into(), json!(evidence.system));
        ticket["system"] = Value::Object(system);
        ticket["appVersion"] = json!(cut(&evidence.app_version, 100));
        ticket["os"] = json!(cut(&evidence.os, 100));
    }
    if ticks.repro {
        ticket["repro"] = repro_json(evidence, ticks.design);
    }
    // The kernel case goes with what names it; the ticket's repro says which build it ran on.
    if ticks.kernel_case
        && let Some(case) = &evidence.kernel_case
    {
        let (solidcraft, solidcore) = commits(case);
        let meta = json!({"name": case.name, "solidcraft": solidcraft, "solidcore": solidcore});
        match ticket.get_mut("repro").and_then(|r| r.get_mut("failing")) {
            Some(failing) => failing["kernel_case"] = meta,
            None => ticket["repro"]["failing"] = json!({"kernel_case": meta}),
        }
    }
    let mut files = Vec::new();
    let mut add = |name: String, content_type: &str, kind: &str, bytes: Vec<u8>| {
        // The server takes no empty file.
        if bytes.is_empty() {
            return;
        }
        files.push(File { name, content_type: content_type.into(), kind: kind.into(), bytes, upload: None, done: false });
    };
    if ticks.log {
        add("log.txt".into(), "text/plain", "log", evidence.log.join("\n").into_bytes());
    }
    if ticks.screenshot
        && let Some(png) = &evidence.screenshot
    {
        add("screenshot.png".into(), "image/png", "screenshot", png.clone());
    }
    for (name, bytes) in evidence.images.iter().take(MAX_IMAGES) {
        if bytes.len() <= MAX_IMAGE_BYTES
            && let Some(content_type) = image_type(bytes)
        {
            add(cut(name, 200), content_type, "screenshot", bytes.clone());
        }
    }
    if ticks.design
        && let Some((name, bytes)) = &evidence.design
    {
        add(name.clone(), "application/octet-stream", "design", bytes.clone());
    }
    if ticks.crash
        && let Some((id, json)) = &evidence.crash
    {
        add(format!("crash-{id}.json"), "application/json", "crash", json.clone().into_bytes());
    }
    if ticks.kernel_case
        && let Some(case) = &evidence.kernel_case
    {
        add(case.entry_name(), "application/json", "kernel_case", case.entry.clone());
        add(case.bodies_name(), "application/gzip", "kernel_case", case.bodies.clone());
    }
    Outgoing { ticket, files, filed: None, form: 0 }
}

/// The SolidCraft and solidcore commits a kernel case ran on, as its entry names them.
fn commits(case: &solidcraft_engine::kernel_case::KernelCase) -> (String, String) {
    let entry: Value = serde_json::from_slice(&case.entry).unwrap_or_default();
    let text = |k: &str| entry.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    (text("solidcraft"), text("solidcore"))
}

/// A size as people read it.
pub fn size_text(bytes: usize) -> String {
    let b = bytes as f64;
    if b < 1024.0 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    }
}
