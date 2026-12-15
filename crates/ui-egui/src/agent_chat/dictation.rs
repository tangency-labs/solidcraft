//! Dictation in the Assistant (#10883): the microphone button next to the message box records
//! through the host's [`Recorder`] (the desktop app's microphone) until it is pressed again. While
//! it records, each phrase is cut at the pause after it ([`Phrases`]) and sent on its own to the
//! speech-to-text endpoint chosen in Preferences → AI, so its text comes into the message box while
//! the user goes on speaking. With a server on this computer the phrase under way is also sent
//! about every second as a draft, whose text shows at once and is replaced by the phrase's own
//! when it ends; a hosted service gets each phrase once, as drafts would multiply its cost. The
//! endpoint speaks the OpenAI-compatible
//! `POST {base}/audio/transcriptions`, as whisper.cpp's server, Speaches, LocalAI and hosted
//! services do; it has no streaming, so a phrase is the smallest piece. Each second of audio is
//! sent once. The text goes into the message box for the user to read and send: nothing is sent
//! by itself.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use solidcraft_ui_text::{format as trf, tr};

use super::agents;
use super::backend::{HttpFn, HttpRequest, Secrets};
use crate::SolveApp;

/// The system keychain entry holding the endpoint's key.
pub const KEY_ID: &str = "dictation-endpoint";
/// Most bytes of audio sent in one request (the OpenAI endpoint's own limit is 25 MB).
pub const MAX_AUDIO_BYTES: usize = 25 * 1024 * 1024;
/// Most characters of a transcription put in the message box.
const MAX_TEXT_CHARS: usize = 20_000;
/// How long a transcription may take, in seconds.
const TIMEOUT_S: u64 = 120;
/// Longest dictation: ten minutes, then it stops as if the button was pressed.
const MAX_SECONDS: f64 = 600.0;
/// Most characters of the text before a phrase sent with it as the endpoint's `prompt`, which
/// keeps punctuation and capitals going from one phrase to the next.
const PROMPT_CHARS: usize = 200;
/// A draft of the phrase under way is sent when it has grown by this much since the last one.
const DRAFT_EVERY_S: f64 = 1.0;

/// What the transcribing thread is asked to turn into text (a WAV file).
pub enum Job {
    /// The phrase under way so far: its text is shown until the phrase ends.
    Draft(Vec<u8>),
    /// A finished phrase.
    Phrase(Vec<u8>),
}

/// What the transcribing thread answers, in the order of the jobs.
#[derive(Debug, PartialEq)]
pub enum Heard {
    /// A draft's text; None when it was skipped because a newer job was already waiting.
    Draft(Option<String>),
    Phrase(String),
}

/// The host's microphone. The desktop app records with the system's default input device; the
/// browser build has none.
pub trait Recorder: Send + Sync {
    /// Start recording, or say why it can't (no microphone, no permission).
    fn start(&self) -> Result<Box<dyn Recording>, String>;
}

/// A recording in progress. Dropping it turns the microphone off.
pub trait Recording: Send {
    /// The samples heard since the last call (mono, −1…1) and their rate in Hz. The microphone
    /// stays on.
    fn take(&mut self) -> Result<(Vec<f32>, u32), String>;
}

/// Where dictation is.
#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    /// Recording, or (after the second press) waiting for the last phrases' text.
    Live(Box<Live>),
}

impl State {
    /// The microphone is on.
    pub fn recording(&self) -> bool {
        matches!(self, State::Live(live) if live.recording.is_some())
    }
    /// The microphone is off and the last phrases are being turned into text.
    pub fn transcribing(&self) -> bool {
        matches!(self, State::Live(live) if live.recording.is_none())
    }
}

/// A dictation under way.
pub struct Live {
    /// None once the button was pressed again.
    recording: Option<Box<dyn Recording>>,
    /// Cuts the samples into phrases; made at the first samples, which bring the rate.
    phrases: Option<Phrases>,
    /// Jobs to the transcribing thread, in order; None once the last phrase was sent.
    to_send: Option<Sender<Job>>,
    /// Their text, in the same order.
    texts: Receiver<Result<Heard, String>>,
    /// Drafts are sent (the endpoint is on this computer).
    drafts: bool,
    /// A draft was sent and its answer has not come back.
    draft_waiting: bool,
    /// Samples of the phrase under way at its last draft.
    drafted: usize,
    /// The draft shown at the end of the message box: the character it starts at, and its text.
    shown: Option<(usize, String)>,
    /// Seconds recorded.
    seconds: f64,
    /// Phrases sent, and texts that came back with something in them.
    sent: usize,
    heard: usize,
}

impl Live {
    /// Add what the microphone heard; each phrase it ends goes to the transcribing thread.
    fn listen(&mut self, samples: &[f32], rate: u32) {
        let phrases = self.phrases.get_or_insert_with(|| Phrases::new(rate));
        self.seconds += samples.len() as f64 / f64::from(phrases.rate);
        let done = phrases.push(samples);
        let rate = phrases.rate;
        if !done.is_empty() {
            self.drafted = 0;
        }
        for phrase in done {
            self.send(&phrase, rate);
        }
        self.draft();
    }

    /// Send the phrase under way as a draft, when drafts are on, the last one has come back and
    /// the phrase has grown enough since.
    fn draft(&mut self) {
        let (Some(phrases), Some(tx)) = (&self.phrases, &self.to_send) else { return };
        if !self.drafts || self.draft_waiting {
            return;
        }
        let Some(so_far) = phrases.under_way() else { return };
        if (so_far.len().saturating_sub(self.drafted)) as f64 >= DRAFT_EVERY_S * f64::from(phrases.rate)
            && tx.send(Job::Draft(wav_16k(so_far, phrases.rate))).is_ok()
        {
            self.drafted = so_far.len();
            self.draft_waiting = true;
        }
    }

    /// The button was pressed again: the microphone turns off and the phrase under way is sent.
    fn stop(&mut self) -> Result<(), String> {
        let mut last = Ok(());
        if let Some(mut recording) = self.recording.take() {
            match recording.take() {
                Ok((samples, rate)) => self.listen(&samples, rate),
                Err(e) => last = Err(e),
            }
        }
        if let Some(phrases) = self.phrases.take() {
            let rate = phrases.rate;
            if let Some(phrase) = phrases.finish() {
                self.send(&phrase, rate);
            }
        }
        // The thread ends once it has turned what it has into text.
        self.to_send = None;
        last
    }

    fn send(&mut self, phrase: &[f32], rate: u32) {
        if let Some(tx) = &self.to_send
            && tx.send(Job::Phrase(wav_16k(phrase, rate))).is_ok()
        {
            self.sent += 1;
        }
    }
}

/// The settings a transcription needs, read on the window thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Endpoint {
    /// The base URL, normalised (`http://127.0.0.1:8178/v1`).
    pub base_url: String,
    pub model: String,
    /// ISO-639-1 code; empty: the endpoint detects the language (`auto` in the preferences).
    pub language: String,
    /// A key is stored in the keychain for this endpoint.
    pub key: bool,
}

/// The endpoint set in the preferences, or None while none is set.
pub fn endpoint(app: &SolveApp) -> Option<Endpoint> {
    let p = &app.preferences;
    let base_url = agents::normalize_url(&p.dictation_url).ok()?;
    let model = p.dictation_model.trim();
    Some(Endpoint {
        base_url,
        model: if model.is_empty() { "whisper-1".into() } else { model.chars().take(200).collect() },
        language: spoken_language(&p.dictation_language, solidcraft_ui_text::language()),
        key: p.dictation_key,
    })
}

/// The language sent with a recording: the one set in the preferences, else the app's own
/// (`ui`, a locale id such as `it` or `pt-BR`), or none for `auto`, which lets the endpoint
/// detect it. Detecting costs a second pass over the audio in whisper.cpp (about 2 s on a
/// laptop CPU), so the app's language is the default.
pub fn spoken_language(set: &str, ui: &str) -> String {
    let set = set.trim();
    if set.eq_ignore_ascii_case("auto") {
        return String::new();
    }
    if !set.is_empty() {
        return set.chars().take(16).collect();
    }
    match ui.split('-').next().unwrap_or_default() {
        // Whisper names Norwegian `no`.
        "nb" => "no".into(),
        code => code.to_ascii_lowercase(),
    }
}

/// The microphone button is shown: the host can record and send requests, and an endpoint is set.
pub fn available(app: &SolveApp) -> bool {
    app.services.recorder.is_some() && app.services.agent_http.is_some() && endpoint(app).is_some()
}

/// The button (or its shortcut) was pressed: start recording, or stop and send the last phrase.
pub fn toggle(app: &mut SolveApp, ctx: &egui::Context) {
    match &mut app.agent_chat.dictation {
        State::Idle => start(app, ctx),
        State::Live(live) if live.recording.is_some() => {
            let stopped = live.stop();
            let nothing = live.sent == 0;
            if let Err(e) = stopped {
                app.agent_chat.dictation = State::Idle;
                failed(app, trf("ui.dictation_failed", &[("error", &e)]));
            } else if nothing {
                app.agent_chat.dictation = State::Idle;
                app.agent_chat.notice(tr("ui.dictation_nothing_heard"), false);
            }
        }
        // The last phrases are on their way: nothing to do.
        State::Live(_) => {}
    }
}

/// Say why dictation failed. The message replaces the one of the try before, so an error that
/// was put right does not stay in the chat.
fn failed(app: &mut SolveApp, text: String) {
    forget_failure(app);
    app.agent_chat.dictation_error = Some(text.clone());
    app.agent_chat.notice(text, true);
}

/// Take the last dictation error out of the chat: the next try is under way.
fn forget_failure(app: &mut SolveApp) {
    if let Some(old) = app.agent_chat.dictation_error.take() {
        app.agent_chat.items.retain(|item| !matches!(item, super::Item::Notice { text, error: true } if *text == old));
    }
}

fn start(app: &mut SolveApp, ctx: &egui::Context) {
    forget_failure(app);
    let Some(recorder) = app.services.recorder.clone() else {
        failed(app, tr("ui.dictation_no_microphone").to_string());
        return;
    };
    let (Some(endpoint), Some(http)) = (endpoint(app), app.services.agent_http.clone()) else {
        failed(app, tr("ui.dictation_not_set_up").to_string());
        return;
    };
    // The server loads its model while you speak.
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(e) = ensure_server(app) {
        failed(app, trf("ui.dictation_server_failed", &[("error", &e)]));
        return;
    }
    let recording = match recorder.start() {
        Ok(recording) => recording,
        Err(e) => {
            failed(app, trf("ui.dictation_record_failed", &[("error", &e)]));
            return;
        }
    };
    let secrets = app.services.secrets.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let server = app.agent_chat.dictation_server.as_ref().filter(|_| endpoint.base_url == LOCAL_URL).map(|s| s.service.watch());
    let drafts = on_this_computer(&endpoint.base_url);
    let (to_send, jobs) = mpsc::channel::<Job>();
    let (tx, texts) = mpsc::channel();
    let wake = ctx.clone();
    let language = solidcraft_ui_text::language();
    let spawned = std::thread::Builder::new().name("dictation".into()).spawn(move || {
        let _language = solidcraft_ui_text::scope(language);
        let ready = || -> Result<(), String> {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(server) = &server {
                wait_until_ready(server)?;
            }
            Ok(())
        };
        transcribe(&endpoint, secrets.as_deref(), &http, ready, &jobs, &tx, &|| wake.request_repaint());
    });
    match spawned {
        Ok(_) => {
            app.agent_chat.dictation = State::Live(Box::new(Live {
                recording: Some(recording),
                phrases: None,
                to_send: Some(to_send),
                texts,
                drafts,
                draft_waiting: false,
                drafted: 0,
                shown: None,
                seconds: 0.0,
                sent: 0,
                heard: 0,
            }))
        }
        Err(e) => failed(app, trf("ui.dictation_failed", &[("error", &e.to_string())])),
    }
}

/// The endpoint is on this computer, where drafts cost nothing but its own time.
fn on_this_computer(url: &str) -> bool {
    url.trim().to_ascii_lowercase().starts_with("http://") && agents::key_safe_for(url)
}

/// The transcribing thread: each job that comes is sent to the endpoint, one after the other,
/// with the text of the phrases before it as the prompt; each answer goes back in order. A draft
/// with a newer job behind it is skipped (answered `Draft(None)`): only the latest is worth the
/// time. It ends when the last phrase is done (the sender is gone), at the first error of a
/// phrase, or when nobody listens any more. A draft that fails is only logged.
fn transcribe(
    endpoint: &Endpoint,
    secrets: Option<&dyn Secrets>,
    http: &HttpFn,
    ready: impl FnOnce() -> Result<(), String>,
    jobs: &Receiver<Job>,
    texts: &Sender<Result<Heard, String>>,
    wake: &dyn Fn(),
) {
    let mut ready = Some(ready);
    let mut key: Option<Option<String>> = None;
    let mut before = String::new();
    let mut queue = std::collections::VecDeque::new();
    loop {
        if queue.is_empty() {
            match jobs.recv() {
                Ok(job) => queue.push_back(job),
                Err(_) => return,
            }
        }
        queue.extend(jobs.try_iter());
        let Some(job) = queue.pop_front() else { continue };
        let (wav, draft) = match job {
            Job::Draft(_) if !queue.is_empty() => {
                if texts.send(Ok(Heard::Draft(None))).is_err() {
                    return;
                }
                continue;
            }
            Job::Draft(wav) => (wav, true),
            Job::Phrase(wav) => (wav, false),
        };
        let result = (|| {
            if let Some(ready) = ready.take() {
                ready()?;
            }
            let key = match &key {
                Some(key) => key.clone(),
                None => key.insert(endpoint_key(endpoint, secrets)?).clone(),
            };
            run(endpoint, key.as_deref(), http, wav, &before)
        })();
        let answer = match result {
            Ok(text) if draft => Ok(Heard::Draft(Some(text))),
            Err(e) if draft => {
                log::warn!("dictation: a draft failed: {e}");
                Ok(Heard::Draft(None))
            }
            Ok(text) => {
                if !text.is_empty() {
                    before.push(' ');
                    before.push_str(&text);
                    let skip = before.chars().count().saturating_sub(PROMPT_CHARS);
                    before = before.chars().skip(skip).collect();
                }
                Ok(Heard::Phrase(text))
            }
            Err(e) => Err(e),
        };
        let failed = answer.is_err();
        let gone = texts.send(answer).is_err();
        wake();
        if failed || gone {
            return;
        }
    }
}

/// The endpoint's key from the keychain, when it has one.
fn endpoint_key(endpoint: &Endpoint, secrets: Option<&dyn Secrets>) -> Result<Option<String>, String> {
    match (endpoint.key, secrets) {
        (true, Some(store)) => store.get(KEY_ID).map_err(|e| trf("ui.ai_keychain_error", &[("error", &e)])),
        _ => Ok(None),
    }
}

/// One phrase, beside the window: the request, the answer.
fn run(endpoint: &Endpoint, key: Option<&str>, http: &HttpFn, wav: Vec<u8>, before: &str) -> Result<String, String> {
    let seconds = wav.len().saturating_sub(44) as f64 / f64::from(WAV_RATE * 2);
    let bytes = wav.len();
    let request = request(endpoint, key, wav, before)?;
    let started = std::time::Instant::now();
    let answer = http(&request);
    log::info!(
        "dictation: {seconds:.1} s of audio ({bytes} bytes, language {:?}) transcribed in {:.2} s",
        endpoint.language,
        started.elapsed().as_secs_f64()
    );
    let (status, body) = answer?;
    parse(status, &body)
}

/// The request for `wav`, with `before` (the text so far) as the prompt. A key goes along only
/// where it may be sent (HTTPS or this computer).
pub fn request(endpoint: &Endpoint, key: Option<&str>, wav: Vec<u8>, before: &str) -> Result<HttpRequest, String> {
    if wav.is_empty() {
        return Err(tr("ui.dictation_nothing_recorded").to_string());
    }
    if wav.len() > MAX_AUDIO_BYTES {
        return Err(tr("ui.dictation_too_long").to_string());
    }
    let before = before.trim();
    let mut fields = vec![("model", endpoint.model.as_str()), ("response_format", "json")];
    if !endpoint.language.is_empty() {
        fields.push(("language", endpoint.language.as_str()));
    }
    if !before.is_empty() {
        fields.push(("prompt", before));
    }
    let (content_type, body) = multipart(&fields, "dictation.wav", "audio/wav", &wav);
    let mut headers = vec![("Content-Type".to_string(), content_type), ("Accept".to_string(), "application/json".to_string())];
    if let Some(key) = key.filter(|k| !k.is_empty()) {
        if !agents::key_safe_for(&endpoint.base_url) {
            return Err(tr("ui.dictation_key_needs_https").to_string());
        }
        headers.push(("Authorization".to_string(), format!("Bearer {key}")));
    }
    Ok(HttpRequest { method: "POST", url: format!("{}/audio/transcriptions", endpoint.base_url), headers, body: Some(body), timeout_s: TIMEOUT_S })
}

/// A `multipart/form-data` body: the text fields, then the file. Answers the Content-Type (with
/// its boundary) and the body.
pub fn multipart(fields: &[(&str, &str)], file_name: &str, mime: &str, data: &[u8]) -> (String, Vec<u8>) {
    // A boundary that the audio would have to contain by chance: the WAV bytes are not text, and
    // the fields are short values the code chose.
    let boundary = format!("----SolidCraftDictation{:016x}", fnv(data));
    let mut body = Vec::with_capacity(data.len() + 512);
    for (name, value) in fields {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: {mime}\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// The text of the endpoint's answer, or why there is none.
pub fn parse(status: u16, body: &[u8]) -> Result<String, String> {
    let json: Option<serde_json::Value> = serde_json::from_slice(body).ok();
    if !(200..300).contains(&status) {
        let detail = json
            .as_ref()
            .and_then(|v| v.pointer("/error/message").or_else(|| v.get("error")).or_else(|| v.get("detail")))
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| String::from_utf8_lossy(body).chars().take(300).collect());
        return Err(trf("ui.dictation_endpoint_error", &[("status", &status.to_string()), ("error", detail.trim())]));
    }
    let text = match json.as_ref() {
        Some(v) => v.get("text").and_then(|t| t.as_str()).map(str::to_string).ok_or_else(|| tr("ui.dictation_bad_answer").to_string())?,
        // `response_format=text` servers answer the bare text.
        None => String::from_utf8_lossy(body).into_owned(),
    };
    Ok(text.trim().chars().take(MAX_TEXT_CHARS).collect())
}

/// The address the setup steps' server answers on.
pub const LOCAL_URL: &str = "http://127.0.0.1:8178/v1";

/// whisper.cpp's server, started by the app for dictation (Preferences: `dictation_server`) and
/// stopped when the app quits (or the setting changes).
#[cfg(not(target_arch = "wasm32"))]
pub struct Server {
    service: super::process::Service,
    /// What it was started with, to start it again when the settings change.
    argv: Vec<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Server {
    fn drop(&mut self) {
        self.service.handle.stop_service(true);
    }
}

/// The port of [`LOCAL_URL`].
pub const LOCAL_PORT: u16 = 8178;
/// The model the setup steps download.
pub const SMALL_MODEL: &str = "ggml-small.bin";
/// How long the server may take to load its model.
#[cfg(not(target_arch = "wasm32"))]
const SERVER_START: std::time::Duration = std::time::Duration::from_secs(120);

/// The model file for `server`: `model` if set, else [`SMALL_MODEL`] where the setup steps put it
/// (`models/` of the whisper.cpp folder for a build; for a release zip the server's own folder, or
/// the one above it, since the zip keeps the programs in `Release`).
pub fn model_for(server: &std::path::Path, model: &str, exists: impl Fn(&std::path::Path) -> bool) -> Result<std::path::PathBuf, String> {
    let model = model.trim();
    if !model.is_empty() {
        let path = std::path::PathBuf::from(model);
        return if exists(&path) { Ok(path) } else { Err(trf("ui.dictation_model_missing", &[("path", model)])) };
    }
    let dir = server.parent().unwrap_or(std::path::Path::new("."));
    let above = dir.parent();
    let candidates: Vec<std::path::PathBuf> =
        [above.and_then(|d| d.parent()).map(|d| d.join("models")), Some(dir.join("models")), Some(dir.to_path_buf()), above.map(|d| d.to_path_buf())]
            .into_iter()
            .flatten()
            .map(|d| d.join(SMALL_MODEL))
            .collect();
    candidates.iter().find(|p| exists(p)).cloned().ok_or_else(|| {
        let looked = candidates.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ");
        trf("ui.dictation_model_not_found", &[("paths", &looked)])
    })
}

/// The command that starts `server` with `model` on [`LOCAL_PORT`], as the setup steps' last
/// command does.
pub fn server_argv(server: &str, model: &std::path::Path) -> Vec<String> {
    let mut argv = vec![
        server.to_string(),
        "-m".into(),
        model.display().to_string(),
        "--port".into(),
        LOCAL_PORT.to_string(),
        "-l".into(),
        "auto".into(),
        "--inference-path".into(),
        "/v1/audio/transcriptions".into(),
    ];
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        // See RUN_MAC_INTEL.
        argv.push("-ng".into());
    }
    argv
}

/// Something answers on [`LOCAL_PORT`] (a server started by the app or by hand).
#[cfg(not(target_arch = "wasm32"))]
fn listening() -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], LOCAL_PORT));
    std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(150)).is_ok()
}

/// Start the server set in the preferences, unless it is running already or dictation goes
/// elsewhere. A server someone started by hand on the port is used as it is.
#[cfg(not(target_arch = "wasm32"))]
fn ensure_server(app: &mut SolveApp) -> Result<(), String> {
    let program = app.preferences.dictation_server.trim().to_string();
    if program.is_empty() || endpoint(app).is_none_or(|e| e.base_url != LOCAL_URL) {
        app.agent_chat.dictation_server = None;
        return Ok(());
    }
    let path = std::path::PathBuf::from(&program);
    if !path.is_file() {
        return Err(trf("ui.dictation_server_missing", &[("path", &program)]));
    }
    let model = model_for(&path, &app.preferences.dictation_server_model, |p| p.is_file())?;
    let argv = server_argv(&program, &model);
    if let Some(server) = &app.agent_chat.dictation_server
        && server.argv == argv
        && server.service.handle.running()
    {
        return Ok(());
    }
    // Stopped first, so the port is free for the new one.
    app.agent_chat.dictation_server = None;
    if listening() {
        return Ok(());
    }
    let cwd = path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    log::info!("dictation: starting {argv:?}");
    let service = super::process::Service::spawn(&argv, &cwd)?;
    app.agent_chat.dictation_server = Some(Server { service, argv });
    Ok(())
}

/// Wait for the server the app started to take requests, or say why it stopped.
#[cfg(not(target_arch = "wasm32"))]
fn wait_until_ready(server: &super::process::ServiceWatch) -> Result<(), String> {
    let started = std::time::Instant::now();
    loop {
        if listening() {
            return Ok(());
        }
        if !server.running() {
            let why = server.last_line().unwrap_or_default();
            return Err(trf("ui.dictation_server_stopped", &[("error", &why)]));
        }
        if started.elapsed() > SERVER_START {
            return Err(tr("ui.dictation_server_slow").to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// One step of setting up whisper.cpp's server on this computer: what to do (a message id) and
/// the command to copy, if the step has one.
pub struct SetupStep {
    pub text: &'static str,
    pub command: Option<&'static str>,
}

const RUN_UNIX: &str = "./build/bin/whisper-server -m models/ggml-small.bin --port 8178 -l auto --inference-path /v1/audio/transcriptions";
/// On an Intel Mac whisper.cpp's Metal backend is 5 to 10 times slower than the CPU (measured on
/// a 2018 MacBook Pro): `-ng` keeps it off the GPU.
const RUN_MAC_INTEL: &str = "./build/bin/whisper-server -m models/ggml-small.bin --port 8178 -l auto --inference-path /v1/audio/transcriptions -ng";
const BUILD_UNIX: &str = "git clone --depth 1 https://github.com/ggml-org/whisper.cpp && cd whisper.cpp && cmake -B build -DCMAKE_BUILD_TYPE=Release && cmake --build build -j 4 --target whisper-server";

/// The steps that set up whisper.cpp's server on this system, for Preferences → AI → Dictation:
/// build it (Linux, macOS) or download its release (Windows), download the multilingual `small`
/// model, start it on [`LOCAL_URL`]. On Windows the link is the list of releases: the one GitHub
/// calls latest has had no files since v1.9.3, the zips are in the numbered builds.
/// The message that says which file is the server program on this system.
pub fn setup_server_text() -> &'static str {
    if cfg!(target_os = "windows") { "ui.dictation_setup_server_windows" } else { "ui.dictation_setup_server" }
}

pub fn setup_steps() -> Vec<SetupStep> {
    if cfg!(target_os = "windows") {
        vec![
            SetupStep { text: "ui.dictation_setup_download_windows", command: Some("https://github.com/ggml-org/whisper.cpp/releases") },
            SetupStep {
                text: "ui.dictation_setup_model",
                command: Some("Invoke-WebRequest https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin -OutFile ggml-small.bin"),
            },
            SetupStep {
                text: "ui.dictation_setup_run",
                command: Some(".\\whisper-server.exe -m ggml-small.bin --port 8178 -l auto --inference-path /v1/audio/transcriptions"),
            },
        ]
    } else {
        vec![
            SetupStep {
                text: if cfg!(target_os = "macos") { "ui.dictation_setup_build_macos" } else { "ui.dictation_setup_build_unix" },
                command: Some(BUILD_UNIX),
            },
            SetupStep { text: "ui.dictation_setup_model", command: Some("sh ./models/download-ggml-model.sh small") },
            SetupStep {
                text: "ui.dictation_setup_run",
                command: Some(if cfg!(all(target_os = "macos", target_arch = "x86_64")) { RUN_MAC_INTEL } else { RUN_UNIX }),
            },
        ]
    }
}

/// The sample rate of the WAV files sent: what speech-to-text models work at.
pub const WAV_RATE: u32 = 16_000;

/// Mono samples (−1…1) taken at `rate` Hz as a WAV file: 16 kHz, mono, 16-bit PCM. Resampled
/// linearly, which is enough for speech.
pub fn wav_16k(samples: &[f32], rate: u32) -> Vec<u8> {
    let rate = rate.max(1);
    let out_len = usize::try_from(u64::try_from(samples.len()).unwrap_or(u64::MAX).saturating_mul(u64::from(WAV_RATE)) / u64::from(rate))
        .unwrap_or(0)
        .min(MAX_AUDIO_BYTES / 2);
    let step = f64::from(rate) / f64::from(WAV_RATE);
    let mut pcm = Vec::with_capacity(out_len * 2);
    for i in 0..out_len {
        let at = i as f64 * step;
        let k = at.floor() as usize;
        let frac = (at - at.floor()) as f32;
        let a = samples.get(k).copied().unwrap_or(0.0);
        let b = samples.get(k + 1).copied().unwrap_or(a);
        let v = a + (b - a) * frac;
        let v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
        pcm.extend_from_slice(&((v * f32::from(i16::MAX)).round() as i16).to_le_bytes());
    }
    let data_len = u32::try_from(pcm.len()).unwrap_or(u32::MAX);
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&data_len.saturating_add(36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&WAV_RATE.to_le_bytes());
    wav.extend_from_slice(&(WAV_RATE * 2).to_le_bytes()); // bytes per second
    wav.extend_from_slice(&2u16.to_le_bytes()); // bytes per frame
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm);
    wav
}

/// What a frame of dictation came to.
enum Polled {
    Going,
    Done { heard: bool },
    Failed(String),
}

/// Each frame: take what the microphone heard, cut the phrases it ends, and put the texts that
/// came back into the message box, after what is there.
pub fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    // The microphone never stays on behind a closed panel: closing the chat (or turning AI
    // features off) drops the recording, and nothing more is sent.
    if app.agent_chat.dictation.recording() && !(app.agent_chat.open && super::shown(app)) {
        if let State::Live(mut live) = std::mem::take(&mut app.agent_chat.dictation) {
            unshow(&mut app.agent_chat.input, &mut live.shown);
        }
        return;
    }
    let chat = &mut app.agent_chat;
    let State::Live(live) = &mut chat.dictation else { return };
    let mut polled = Polled::Going;
    if let Some(recording) = live.recording.as_mut() {
        match recording.take() {
            Ok((samples, rate)) => live.listen(&samples, rate),
            Err(e) => polled = Polled::Failed(e),
        }
        if live.seconds >= MAX_SECONDS
            && let Err(e) = live.stop()
        {
            polled = Polled::Failed(e);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    while matches!(polled, Polled::Going) {
        match live.texts.try_recv() {
            Ok(Ok(Heard::Draft(text))) => {
                live.draft_waiting = false;
                if let Some(text) = text {
                    unshow(&mut chat.input, &mut live.shown);
                    if !text.is_empty() {
                        let at = chat.input.chars().count();
                        insert(&mut chat.input, &text, &mut chat.caret_to);
                        live.shown = Some((at, chat.input.chars().skip(at).collect()));
                    }
                }
                live.draft();
            }
            Ok(Ok(Heard::Phrase(text))) => {
                unshow(&mut chat.input, &mut live.shown);
                if text.is_empty() {
                    chat.caret_to = Some(chat.input.chars().count());
                } else {
                    live.heard += 1;
                    insert(&mut chat.input, &text, &mut chat.caret_to);
                }
            }
            Ok(Err(e)) => polled = Polled::Failed(e),
            Err(TryRecvError::Empty) => break,
            // The thread ended: all phrases are in once the microphone is off.
            Err(TryRecvError::Disconnected) if live.recording.is_none() => polled = Polled::Done { heard: live.heard > 0 },
            Err(TryRecvError::Disconnected) => polled = Polled::Failed(tr("ui.dictation_no_answer").to_string()),
        }
    }
    match polled {
        Polled::Going => {}
        Polled::Done { heard } => {
            unshow(&mut chat.input, &mut live.shown);
            chat.dictation = State::Idle;
            if !heard {
                chat.notice(tr("ui.dictation_nothing_heard"), false);
            }
        }
        Polled::Failed(e) => {
            unshow(&mut chat.input, &mut live.shown);
            chat.dictation = State::Idle;
            failed(app, trf("ui.dictation_failed", &[("error", &e)]));
        }
    }
}

/// Length of the frames whose loudness [`Phrases`] measures, in milliseconds.
const FRAME_MS: u32 = 20;
/// A quiet stretch this long after speech ends a phrase.
const PAUSE_MS: u32 = 700;
/// A phrase shorter than this is not cut at a pause: it waits for more speech.
const MIN_PHRASE_MS: u32 = 1_000;
/// Speech shorter than this in all (a click, a breath) is not a phrase and is not sent.
const MIN_SPEECH_MS: u32 = 250;
/// Quiet kept before the first speech, so the start of the first word is not lost.
const LEAD_MS: u32 = 300;
/// A phrase never runs longer than this (speech-to-text models hear 30 s at a time): it is cut at
/// the quietest frame of its last part.
const MAX_PHRASE_MS: u32 = 25_000;
/// The quietest frame is looked for after this much of a long phrase.
const LONG_PHRASE_MS: u32 = 15_000;
/// Speech is this much louder than the room's own noise…
const SPEECH_OVER_NOISE: f32 = 3.0;
/// …and at least this loud (RMS, about −50 dBFS).
const MIN_SPEECH_RMS: f32 = 0.003;

/// Cuts a recording into phrases at the pauses between them, by loudness alone: frames well above
/// the room's noise (which it follows as it goes) are speech, and a long enough quiet stretch after
/// speech ends a phrase. Quiet without speech is never sent.
pub struct Phrases {
    rate: u32,
    frame: usize,
    /// The phrase under way; `measured` of its samples are in whole frames already measured.
    samples: Vec<f32>,
    measured: usize,
    speech_frames: usize,
    quiet_frames: usize,
    /// The room's noise (RMS).
    noise: f32,
    /// In a long phrase: the quietest frame's loudness and the sample it ends at.
    quietest: Option<(f32, usize)>,
}

impl Phrases {
    pub fn new(rate: u32) -> Self {
        let rate = rate.max(1_000);
        let frame = usize::try_from(rate * FRAME_MS / 1_000).unwrap_or(320).max(1);
        Phrases {
            rate,
            frame,
            samples: Vec::new(),
            measured: 0,
            speech_frames: 0,
            quiet_frames: 0,
            noise: MIN_SPEECH_RMS / SPEECH_OVER_NOISE,
            quietest: None,
        }
    }

    fn frames(&self, ms: u32) -> usize {
        usize::try_from(ms / FRAME_MS).unwrap_or(usize::MAX)
    }

    fn samples_in(&self, ms: u32) -> usize {
        self.frames(ms).saturating_mul(self.frame)
    }

    /// Add samples; answers the phrases they end, oldest first.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        let mut done = Vec::new();
        self.samples.extend(samples.iter().map(|s| if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 }));
        while self.measured + self.frame <= self.samples.len() {
            let frame = &self.samples[self.measured..self.measured + self.frame];
            let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
            let noise = self.noise;
            let speech = rms > (noise * SPEECH_OVER_NOISE).max(MIN_SPEECH_RMS);
            // The noise starts low, so speech from the first moment is heard. It follows quieter
            // frames at once and louder ones slowly (a fan in about ten seconds), so a long
            // phrase does not become the room's noise.
            let follow = if rms < noise {
                1.0
            } else if speech {
                0.002
            } else {
                0.05
            };
            self.noise = noise + (rms - noise) * follow;
            self.measured += self.frame;
            if speech {
                self.speech_frames += 1;
                self.quiet_frames = 0;
            } else {
                self.quiet_frames += 1;
            }
            if self.measured >= self.samples_in(LONG_PHRASE_MS) && self.quietest.is_none_or(|(q, _)| rms <= q) {
                self.quietest = Some((rms, self.measured));
            }
            if self.speech_frames == 0 {
                // Nothing said yet: keep only a short lead.
                let lead = self.samples_in(LEAD_MS);
                if self.measured > lead {
                    let drop = self.measured - lead;
                    self.samples.drain(..drop);
                    self.measured = lead;
                }
            } else if self.quiet_frames >= self.frames(PAUSE_MS) && self.measured >= self.samples_in(MIN_PHRASE_MS) {
                let end = self.measured;
                done.extend(self.cut(end));
            } else if self.measured >= self.samples_in(MAX_PHRASE_MS) {
                let end = self.quietest.map_or(self.measured, |(_, at)| at);
                done.extend(self.cut(end));
            }
        }
        done
    }

    /// The phrase up to sample `end`, if there was speech enough in it; what follows starts the
    /// next one.
    fn cut(&mut self, end: usize) -> Option<Vec<f32>> {
        let rest = self.samples.split_off(end.min(self.samples.len()));
        let phrase = std::mem::replace(&mut self.samples, rest);
        let speech = self.speech_frames >= self.frames(MIN_SPEECH_MS);
        // The frames after the cut are measured again as the start of the next phrase.
        self.measured = 0;
        self.speech_frames = 0;
        self.quiet_frames = 0;
        self.quietest = None;
        speech.then_some(phrase)
    }

    /// The phrase under way so far, if there is speech enough in it.
    pub fn under_way(&self) -> Option<&[f32]> {
        (self.speech_frames >= self.frames(MIN_SPEECH_MS)).then_some(self.samples.as_slice())
    }

    /// The recording ended: the phrase under way, if there was speech enough in it.
    pub fn finish(mut self) -> Option<Vec<f32>> {
        let end = self.samples.len();
        self.cut(end)
    }
}

/// Take the draft shown at the end of `input` away, unless the user has changed it.
fn unshow(input: &mut String, shown: &mut Option<(usize, String)>) {
    let Some((at, text)) = shown.take() else { return };
    let byte = input.char_indices().nth(at).map_or(input.len(), |(b, _)| b);
    if input[byte..] == text {
        input.truncate(byte);
    }
}

/// Add `text` after `input`, with a space between them, and put the caret after it.
fn insert(input: &mut String, text: &str, caret: &mut Option<usize>) {
    if !input.is_empty() && !input.ends_with(char::is_whitespace) {
        input.push(' ');
    }
    input.push_str(text);
    *caret = Some(input.chars().count());
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use cad_geom::det::DetMath;

    fn local() -> Endpoint {
        Endpoint { base_url: "http://127.0.0.1:8178/v1".into(), model: "whisper-1".into(), language: "it".into(), key: false }
    }

    #[test]
    fn the_request_posts_the_audio_and_the_fields_as_a_form() {
        let r = request(&local(), None, b"RIFFdata".to_vec(), "").unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.url, "http://127.0.0.1:8178/v1/audio/transcriptions");
        let (_, content_type) = r.headers.iter().find(|(h, _)| h == "Content-Type").unwrap();
        let boundary = content_type.strip_prefix("multipart/form-data; boundary=").unwrap();
        let body = String::from_utf8_lossy(r.body.as_ref().unwrap()).into_owned();
        assert!(body.starts_with(&format!("--{boundary}\r\n")));
        assert!(body.ends_with(&format!("\r\n--{boundary}--\r\n")));
        assert!(body.contains("name=\"model\"\r\n\r\nwhisper-1\r\n"));
        assert!(body.contains("name=\"language\"\r\n\r\nit\r\n"));
        assert!(body.contains("name=\"file\"; filename=\"dictation.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFdata\r\n"));
        assert!(!r.headers.iter().any(|(h, _)| h == "Authorization"));
    }

    #[test]
    fn the_model_is_found_where_the_setup_steps_put_it() {
        crate::i18n::install();
        let built = std::path::Path::new("/w/whisper.cpp/build/bin/whisper-server");
        let in_models = |p: &std::path::Path| p == std::path::Path::new("/w/whisper.cpp/models/ggml-small.bin");
        assert_eq!(model_for(built, "", in_models).unwrap(), std::path::Path::new("/w/whisper.cpp/models/ggml-small.bin"));
        let zip = std::path::Path::new("C:/whisper/whisper-server.exe");
        let beside = |p: &std::path::Path| p == std::path::Path::new("C:/whisper/ggml-small.bin");
        assert_eq!(model_for(zip, "", beside).unwrap(), std::path::Path::new("C:/whisper/ggml-small.bin"));
        // The release zip keeps the programs in `Release`: a model downloaded into the unzipped
        // folder, one level up, is found too (seen on Windows with whisper-bin-x64.zip).
        let in_release = std::path::Path::new("C:/whisper-bin-x64/Release/whisper-server.exe");
        let above = |p: &std::path::Path| p == std::path::Path::new("C:/whisper-bin-x64/ggml-small.bin");
        assert_eq!(model_for(in_release, "", above).unwrap(), std::path::Path::new("C:/whisper-bin-x64/ggml-small.bin"));
        // The places looked in are plain paths, with no `..` in them.
        assert!(!model_for(in_release, "", |_| false).unwrap_err().contains(".."));
        // A model set by hand wins, and must exist.
        assert_eq!(model_for(built, " /m/base.bin ", |_| true).unwrap(), std::path::Path::new("/m/base.bin"));
        assert!(model_for(built, "/m/base.bin", |_| false).unwrap_err().contains("/m/base.bin"));
        // Nothing found: the message says where it looked.
        assert!(model_for(built, "", |_| false).unwrap_err().contains("ggml-small.bin"));
    }

    #[test]
    fn an_error_put_right_leaves_the_chat_at_the_next_try() {
        crate::i18n::install();
        // No recorder and no endpoint: each press fails, and only the last error stays.
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let ctx = egui::Context::default();
        let errors = |app: &SolveApp| app.agent_chat.items.iter().filter(|i| matches!(i, super::super::Item::Notice { error: true, .. })).count();
        start(&mut app, &ctx);
        assert_eq!(errors(&app), 1);
        start(&mut app, &ctx);
        assert_eq!(errors(&app), 1, "the error of the try before is replaced");
        // Another notice with other words is not dictation's to remove.
        app.agent_chat.notice("something else", true);
        forget_failure(&mut app);
        assert_eq!(errors(&app), 1);
        assert!(app.agent_chat.dictation_error.is_none());
    }

    #[test]
    fn the_server_starts_as_the_setup_steps_start_it() {
        let argv = server_argv("/w/whisper-server", std::path::Path::new("/w/ggml-small.bin"));
        let line = argv.join(" ");
        assert!(line.starts_with("/w/whisper-server -m /w/ggml-small.bin --port 8178 -l auto --inference-path /v1/audio/transcriptions"));
        assert_eq!(LOCAL_URL, format!("http://127.0.0.1:{LOCAL_PORT}/v1"));
        // The command shown in the setup steps starts the same server.
        for step in setup_steps() {
            if step.text == "ui.dictation_setup_run" {
                let shown = step.command.unwrap();
                assert!(shown.contains("--port 8178 -l auto --inference-path /v1/audio/transcriptions"), "{shown}");
                assert_eq!(shown.ends_with(" -ng"), line.ends_with(" -ng"));
            }
        }
    }

    #[test]
    fn the_spoken_language_defaults_to_the_apps() {
        assert_eq!(spoken_language("", "it"), "it");
        assert_eq!(spoken_language("  ", "pt-BR"), "pt");
        assert_eq!(spoken_language("", "zh-TW"), "zh");
        assert_eq!(spoken_language("", "nb"), "no");
        assert_eq!(spoken_language("de", "it"), "de");
        assert_eq!(spoken_language(" Auto ", "it"), "");
        assert_eq!(spoken_language(&"x".repeat(40), "it").len(), 16);
    }

    #[test]
    fn no_language_lets_the_endpoint_detect_it() {
        let r = request(&Endpoint { language: String::new(), ..local() }, None, b"RIFF".to_vec(), "").unwrap();
        assert!(!String::from_utf8_lossy(r.body.as_ref().unwrap()).contains("name=\"language\""));
    }

    #[test]
    fn a_key_goes_only_over_https_or_to_this_computer() {
        let r = request(&local(), Some("sk-1"), b"RIFF".to_vec(), "").unwrap();
        assert!(r.headers.contains(&("Authorization".to_string(), "Bearer sk-1".to_string())));
        let remote = Endpoint { base_url: "http://192.168.1.5:8000/v1".into(), ..local() };
        assert!(request(&remote, Some("sk-1"), b"RIFF".to_vec(), "").is_err());
        assert!(request(&remote, None, b"RIFF".to_vec(), "").is_ok());
    }

    #[test]
    fn empty_or_huge_recordings_are_not_sent() {
        assert!(request(&local(), None, Vec::new(), "").is_err());
        assert!(request(&local(), None, vec![0; MAX_AUDIO_BYTES + 1], "").is_err());
    }

    #[test]
    fn the_answer_is_the_text_trimmed() {
        assert_eq!(parse(200, br#"{"text":" Crea un cubo di 20 mm.\n"}"#).unwrap(), "Crea un cubo di 20 mm.");
        assert_eq!(parse(200, b" plain text answer \n").unwrap(), "plain text answer");
        assert!(parse(200, br#"{"other":1}"#).is_err());
    }

    #[test]
    fn an_endpoint_error_says_what_the_endpoint_said() {
        // The message comes from the catalogs, which this test may be the first to need.
        crate::i18n::install();
        let e = parse(401, br#"{"error":{"message":"Invalid API key"}}"#).unwrap_err();
        assert!(e.contains("401") && e.contains("Invalid API key"), "{e}");
        let e = parse(500, b"boom").unwrap_err();
        assert!(e.contains("500") && e.contains("boom"), "{e}");
    }

    #[test]
    fn a_recording_becomes_a_16_khz_mono_wav() {
        // One second at 48 kHz: a 16 kHz file of one second, 16000 samples of 2 bytes.
        let samples: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.01).det_sin() * 0.5).collect();
        let wav = wav_16k(&samples, 48_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 32_000);
        assert_eq!(wav.len(), 44 + 32_000);
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
    }

    #[test]
    fn hostile_samples_and_rates_make_a_valid_file() {
        for rate in [0, 1, 8_000, 44_100, 192_000] {
            let wav = wav_16k(&[f32::NAN, f32::INFINITY, -5.0, 5.0, 0.25], rate);
            assert!(wav.len() >= 44 && (wav.len() - 44).is_multiple_of(2));
        }
        let loud = wav_16k(&[5.0; 16], 16_000);
        assert_eq!(i16::from_le_bytes(loud[44..46].try_into().unwrap()), i16::MAX);
        assert_eq!(wav_16k(&[], 48_000).len(), 44);
    }

    #[test]
    fn the_text_goes_after_what_is_typed() {
        let mut input = "Make a plate".to_string();
        let mut caret = None;
        insert(&mut input, "100 by 70 mm", &mut caret);
        assert_eq!(input, "Make a plate 100 by 70 mm");
        assert_eq!(caret, Some(input.chars().count()));
        let mut empty = String::new();
        insert(&mut empty, "ciao", &mut caret);
        assert_eq!(empty, "ciao");
    }

    /// `ms` of speech or of faint noise (a quiet room) at 16 kHz. Speech is a 200 Hz tone in
    /// syllables: 200 ms loud, 50 ms soft, as words are.
    fn sound(ms: u32, loud: bool) -> Vec<f32> {
        let n = (16 * ms) as usize;
        let syllable = |i: usize| if i % 4_000 < 3_200 { 0.3 } else { 0.015 };
        (0..n).map(|i| if loud { (i as f32 * 0.0785).det_sin() * syllable(i) } else { ((i * 7919 % 13) as f32 / 13.0 - 0.5) * 0.002 }).collect()
    }

    fn phrases_of(parts: &[(u32, bool)], chunk: usize) -> Vec<Vec<f32>> {
        let all: Vec<f32> = parts.iter().flat_map(|(ms, loud)| sound(*ms, *loud)).collect();
        let mut phrases = Phrases::new(16_000);
        let mut done: Vec<Vec<f32>> = all.chunks(chunk).flat_map(|c| phrases.push(c)).collect();
        done.extend(phrases.finish());
        done
    }

    #[test]
    fn phrases_are_cut_at_the_pauses_while_speaking() {
        // Quiet, a 2 s phrase, a pause, a 1.5 s phrase, quiet: two phrases, the first one sent
        // before the second is spoken. Taken a frame at a time or in big pieces alike.
        for chunk in [160, 4_800] {
            let all: Vec<f32> = [(1_000, false), (2_000, true), (1_000, false), (1_500, true), (1_000, false)]
                .iter()
                .flat_map(|(ms, loud)| sound(*ms, *loud))
                .collect();
            let mut phrases = Phrases::new(16_000);
            let first_spoken_by = 16 * (1_000 + 2_000 + 1_000);
            let mut at = Vec::new();
            for (k, c) in all.chunks(chunk).enumerate() {
                for p in phrases.push(c) {
                    at.push(((k + 1) * chunk, p.len()));
                }
            }
            assert_eq!(at.len(), 2, "chunk {chunk}: {at:?}");
            assert!(at[0].0 <= first_spoken_by, "the first phrase waits for the second: {at:?}");
            // The first phrase: its lead, the 2 s of speech and the pause, no more.
            assert!(at[0].1 >= 16 * 2_000 && at[0].1 <= 16 * (300 + 2_000 + 1_000), "{at:?}");
            assert!(phrases.finish().is_none());
        }
    }

    #[test]
    fn quiet_and_clicks_are_not_sent() {
        assert!(phrases_of(&[(5_000, false)], 800).is_empty());
        assert!(phrases_of(&[(1_000, false), (100, true), (3_000, false)], 800).is_empty());
        assert!(phrases_of(&[], 800).is_empty());
    }

    #[test]
    fn the_phrase_under_way_is_sent_at_the_stop() {
        let done = phrases_of(&[(500, false), (1_200, true)], 800);
        assert_eq!(done.len(), 1);
        assert!(done[0].len() >= 16 * 1_200);
    }

    #[test]
    fn talking_without_a_pause_is_cut_before_the_model_hears_too_much() {
        let done = phrases_of(&[(60_000, true)], 1_600);
        assert!(done.len() >= 3, "{}", done.len());
        assert!(done.iter().all(|p| p.len() <= 16 * MAX_PHRASE_MS as usize));
        assert_eq!(done.iter().map(Vec::len).sum::<usize>(), 16 * 60_000);
    }

    #[test]
    fn a_steady_noise_becomes_the_rooms_noise() {
        // A fan or a vacuum cleaner that starts: not speech after a few seconds, so it is not sent
        // for ever.
        let hum: Vec<f32> = (0..16 * 60_000).map(|i| (i as f32 * 0.0785).det_sin() * 0.2).collect();
        let mut phrases = Phrases::new(16_000);
        let done: Vec<Vec<f32>> = hum.chunks(1_600).flat_map(|c| phrases.push(c)).collect();
        assert!(done.len() <= 1 && done.iter().all(|p| p.len() <= 16 * 10_000), "{:?}", done.iter().map(Vec::len).collect::<Vec<_>>());
        assert!(phrases.finish().is_none());
    }

    #[test]
    fn hostile_samples_and_rates_are_cut_without_trouble() {
        for rate in [0, 1, 8_000, 192_000] {
            let mut phrases = Phrases::new(rate);
            drop(phrases.push(&[f32::NAN, f32::INFINITY, -5.0, 5.0]));
            drop(phrases.finish());
        }
    }

    fn fake_http(seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>) -> HttpFn {
        std::sync::Arc::new(move |r: &HttpRequest| {
            let body = String::from_utf8_lossy(r.body.as_deref().unwrap_or_default()).into_owned();
            let mut seen = seen.lock().unwrap();
            seen.push(body.clone());
            match seen.len() {
                1 => Ok((200, br#"{"text":"Crea un cubo."}"#.to_vec())),
                2 => Ok((200, br#"{"text":""}"#.to_vec())),
                3 => Ok((200, br#"{"text":"Lato 20 mm."}"#.to_vec())),
                _ => Ok((500, b"boom".to_vec())),
            }
        })
    }

    #[test]
    fn the_phrases_come_back_in_order_with_the_text_before_them() {
        crate::i18n::install();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (to_send, phrases) = mpsc::channel();
        let (tx, texts) = mpsc::channel();
        for _ in 0..3 {
            to_send.send(Job::Phrase(b"RIFF".to_vec())).unwrap();
        }
        drop(to_send);
        transcribe(&local(), None, &fake_http(seen.clone()), || Ok(()), &phrases, &tx, &|| ());
        drop(tx);
        let got: Vec<_> = texts.iter().collect();
        let phrase = |t: &str| Ok(Heard::Phrase(t.to_string()));
        assert_eq!(got, vec![phrase("Crea un cubo."), phrase(""), phrase("Lato 20 mm.")]);
        let seen = seen.lock().unwrap();
        assert!(!seen[0].contains("name=\"prompt\""));
        assert!(seen[2].contains("name=\"prompt\"\r\n\r\nCrea un cubo.\r\n"), "{}", seen[2]);
    }

    #[test]
    fn the_first_error_ends_the_dictation() {
        crate::i18n::install();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![String::new(); 3]));
        let (to_send, phrases) = mpsc::channel();
        let (tx, texts) = mpsc::channel();
        for _ in 0..3 {
            to_send.send(Job::Phrase(b"RIFF".to_vec())).unwrap();
        }
        transcribe(&local(), None, &fake_http(seen.clone()), || Ok(()), &phrases, &tx, &|| ());
        drop(tx);
        let got: Vec<_> = texts.iter().collect();
        assert_eq!(got.len(), 1);
        assert!(got[0].is_err());
        assert_eq!(seen.lock().unwrap().len(), 4, "no phrase is sent after the error");
        // A server that never got ready says so before any phrase is sent.
        to_send.send(Job::Phrase(b"RIFF".to_vec())).unwrap();
        drop(to_send);
        let (tx, texts) = mpsc::channel();
        transcribe(&local(), None, &fake_http(seen.clone()), || Err("not ready".into()), &phrases, &tx, &|| ());
        drop(tx);
        assert_eq!(texts.iter().collect::<Vec<_>>(), vec![Err("not ready".to_string())]);
        assert_eq!(seen.lock().unwrap().len(), 4);
    }

    #[test]
    fn a_draft_with_a_newer_job_behind_it_is_skipped() {
        crate::i18n::install();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (to_send, jobs) = mpsc::channel();
        let (tx, texts) = mpsc::channel();
        to_send.send(Job::Draft(b"RIFF1".to_vec())).unwrap();
        to_send.send(Job::Draft(b"RIFF2".to_vec())).unwrap();
        to_send.send(Job::Phrase(b"RIFF3".to_vec())).unwrap();
        to_send.send(Job::Draft(b"RIFF4".to_vec())).unwrap();
        drop(to_send);
        transcribe(&local(), None, &fake_http(seen.clone()), || Ok(()), &jobs, &tx, &|| ());
        drop(tx);
        let got: Vec<_> = texts.iter().collect();
        // The two first drafts are stale behind the phrase; the last one is done.
        assert_eq!(
            got,
            vec![Ok(Heard::Draft(None)), Ok(Heard::Draft(None)), Ok(Heard::Phrase("Crea un cubo.".into())), Ok(Heard::Draft(Some(String::new())))]
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].contains("RIFF3") && seen[1].contains("RIFF4"));
        // A draft gets the phrases before it as the prompt.
        assert!(seen[1].contains("name=\"prompt\"\r\n\r\nCrea un cubo.\r\n"));
    }

    #[test]
    fn a_failed_draft_does_not_end_the_dictation() {
        crate::i18n::install();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![String::new(); 3]));
        let (to_send, jobs) = mpsc::channel();
        let (tx, texts) = mpsc::channel();
        to_send.send(Job::Draft(b"RIFF".to_vec())).unwrap();
        drop(to_send);
        transcribe(&local(), None, &fake_http(seen), || Ok(()), &jobs, &tx, &|| ());
        drop(tx);
        assert_eq!(texts.iter().collect::<Vec<_>>(), vec![Ok(Heard::Draft(None))]);
    }

    #[test]
    fn drafts_go_only_to_a_server_on_this_computer() {
        assert!(on_this_computer("http://127.0.0.1:8178/v1"));
        assert!(on_this_computer("http://localhost:8000/v1"));
        assert!(!on_this_computer("https://api.openai.com/v1"));
        assert!(!on_this_computer("http://192.168.1.5:8000/v1"));
    }

    #[test]
    fn a_draft_is_replaced_unless_the_user_changed_it() {
        let mut input = "Fai un cubo".to_string();
        let mut shown = Some((4, "un cubo".to_string()));
        unshow(&mut input, &mut shown);
        assert_eq!(input, "Fai ");
        assert!(shown.is_none());
        let mut input = "Fai un cubo rosso".to_string();
        let mut shown = Some((4, "un cubo".to_string()));
        unshow(&mut input, &mut shown);
        assert_eq!(input, "Fai un cubo rosso", "edited by hand: left as it is");
        let mut input = "è più".to_string();
        let mut shown = Some((2, "più".to_string()));
        unshow(&mut input, &mut shown);
        assert_eq!(input, "è ");
        let mut input = String::new();
        let mut shown = Some((5, "x".to_string()));
        unshow(&mut input, &mut shown);
        assert_eq!(input, "");
    }
}
