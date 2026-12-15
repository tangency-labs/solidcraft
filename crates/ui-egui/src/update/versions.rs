//! Help ▸ Versions… (docs/book/src/guide/updates.md, "Choosing a version"): the published
//! releases, newest first, and a switch to any of them, older or newer than this one.
//!
//! The list is GitHub's release list for the repository the updater already asks (same host,
//! same page and asset checks). Picking a version shows what the switch does before anything
//! happens; Switch then runs the updater's own download, checksum check and install for exactly
//! that release ([`super::install::install_release`]): no other trust path. A copy that a package
//! manager owns gets the command that pins or rolls it back instead, with Copy; the browser app
//! has its channels; a copy managed by a launcher or an organization's feed says who chooses.
//!
//! Before a switch to an older release, the open and recent designs are checked: one saved in a
//! design format that release doesn't read gets a warning (the older version opens it with a
//! warning and leaves out what it doesn't know). It never blocks the switch.
//!
//! A switch to anything but the newest release pins it (`Memo::pinned`): while it runs, no update
//! is offered, until Use latest. Releases from before pins existed honour only "Skip this
//! version", so the switch also skips the newest release for them.
//!
//! `app.versions` and `app.switch_version` (docs/control-protocol.md) give the same list and plan
//! to MCP and the CLI; a switch always waits for the user's Switch in the window.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde::Serialize;
use serde_json::{Value, json};

use super::{FetchError, InstallKind, Release, Status, current_version, install, parse_version, unix_now};
use crate::SolveApp;
use crate::ui_kit;
use crate::ui_kit::BackingTooltipExt as _;

/// Releases per page of the list (about 150 KB of JSON each, so 4 to 5 MB a page).
pub const PER_PAGE: usize = 30;
/// The most a page of the list may be (the host's GET allows this much only for the list).
pub const MAX_LIST_BYTES: usize = 8 << 20;
/// The release list's address, without its page.
pub const LIST_API: &str = "https://api.github.com/repos/tangency-labs/solidcraft/releases?";
/// The list is asked again at most this often (GitHub allows 60 anonymous requests an hour).
const REFRESH_COOLDOWN_S: f64 = 30.0;
/// How many recent designs are checked for their format (each read only at its start).
const RECENT_CHECKED: usize = 12;
/// The highlight's length in the list.
const HIGHLIGHT_CHARS: usize = 90;
/// The browser app's channels (packaging/web-channels.sh); there are no per-version copies.
pub const WEB_CHANNELS: [(&str, &str); 3] = [
    ("versions.web_stable", "https://solidcraft.io/app"),
    ("versions.web_rc", "https://docs.solidcraft.io/app-rc/"),
    ("versions.web_edge", "https://docs.solidcraft.io/app-edge/"),
];

/// A release list in a file (`SOLIDCRAFT_VERSIONS_FEED`, for screenshots), as GitHub answers it.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_feed(path: &Path) -> Option<Vec<Release>> {
    use std::io::Read;
    let mut body = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_LIST_BYTES as u64 + 1).read_to_end(&mut body).ok()?;
    Release::parse_list(&body).inspect_err(|e| log::warn!("SOLIDCRAFT_VERSIONS_FEED: {e}")).ok()
}

/// At start: what a Windows switch left behind when it did not go as planned
/// ([`install::SWITCH_RESULT`] in `staging`), as the message the Versions window shows. The file
/// is removed once read.
pub fn take_switch_result(staging: &Path) -> Option<String> {
    use std::io::Read;
    let path = staging.join(install::SWITCH_RESULT);
    let mut text = String::new();
    std::fs::File::open(&path).ok()?.take(4096).read_to_string(&mut text).ok()?;
    let _ = std::fs::remove_file(&path);
    let r = install::read_switch_result(&text)?;
    Some(match r.state.as_str() {
        "uninstall_failed" => tr!("versions.uninstall_failed", version = &r.target, code = &r.code),
        _ if r.restored() => tr!("versions.restored", version = &r.target, current = &r.current, code = &r.code),
        _ => tr!("versions.restore_failed", version = &r.target, current = &r.current, code = &r.code),
    })
}

/// Page `page` (from 1) of the release list.
pub fn list_url(page: u32) -> String {
    format!("{LIST_API}per_page={PER_PAGE}&page={page}")
}

// ---- which design formats a release reads -----------------------------------------------------

/// One line of `release_formats.txt`.
#[derive(Clone, Debug, PartialEq)]
pub struct FormatEntry {
    pub version: semver::Version,
    /// The last design format it reads in full.
    pub folded: u32,
    /// The pending changes it also reads in a file of the next number.
    pub pending: Vec<String>,
}

/// The design format each release reads, oldest first (`release_formats.txt`).
pub fn format_table() -> &'static [FormatEntry] {
    static TABLE: std::sync::LazyLock<Vec<FormatEntry>> = std::sync::LazyLock::new(|| parse_format_table(include_str!("release_formats.txt")));
    &TABLE
}

/// `release_formats.txt`'s lines: `<version> <format> [<pending change>…]`; `#` starts a comment.
pub fn parse_format_table(text: &str) -> Vec<FormatEntry> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let version = parse_version(words.next()?)?;
            let folded = words.next()?.parse().ok()?;
            Some(FormatEntry { version, folded, pending: words.map(str::to_string).collect() })
        })
        .collect()
}

/// The entry that says what `target` reads: its own line, else the nearest release before it (a
/// release candidate or nightly counts as the release before it, which reads no more).
pub fn format_entry<'a>(table: &'a [FormatEntry], target: &str) -> Option<&'a FormatEntry> {
    let target = parse_version(target)?;
    let mut bare = target.clone();
    bare.build = semver::BuildMetadata::EMPTY;
    table.iter().filter(|e| e.version <= bare).max_by(|a, b| a.version.cmp(&b.version))
}

/// Whether `entry`'s release reads a design of `format` that lists `pending` changes, with
/// nothing left out: an older number, or its own pending number with no change it lacks.
pub fn reads(entry: &FormatEntry, format: u32, pending: Option<&[String]>) -> bool {
    format <= entry.folded
        || (format == entry.folded + 1 && !entry.pending.is_empty() && pending.is_some_and(|names| names.iter().all(|n| entry.pending.contains(n))))
}

/// A design the target release would open with a warning.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NewerDesign {
    pub path: String,
    /// The design format it is saved in (or will be, for an open design with unsaved changes).
    pub format: u32,
    /// The last format the target reads in full.
    pub reads_up_to: u32,
}

/// Of `designs` (path, format, pending changes), those `target` would not read whole. A target
/// the table doesn't know (older than its first line) reads none of them.
pub fn newer_designs(table: &[FormatEntry], target: &str, designs: &[(String, u32, Option<Vec<String>>)]) -> Vec<NewerDesign> {
    let entry = format_entry(table, target);
    designs
        .iter()
        .filter(|(_, format, pending)| entry.is_none_or(|e| !reads(e, *format, pending.as_deref())))
        .map(|(path, format, _)| NewerDesign { path: path.clone(), format: *format, reads_up_to: entry.map_or(0, |e| e.folded) })
        .collect()
}

/// The open designs (an open design with unsaved changes as this build will save it) and the
/// most recent ones, each once, with the format each is saved in.
/// Only paths `in_scope` takes are read or named (a confined control or MCP session's folders).
#[cfg(not(target_arch = "wasm32"))]
fn designs_to_check(app: &SolveApp, in_scope: &dyn Fn(&str) -> bool) -> Vec<(String, u32, Option<Vec<String>>)> {
    let this = solidcraft_engine::doc::format::FORMAT;
    let pending = Some(solidcraft_engine::doc::format::pending_names()).filter(|p| !p.is_empty());
    let mut out: Vec<(String, u32, Option<Vec<String>>)> = Vec::new();
    let open = std::iter::once(&app.session).chain(app.docs.background());
    for session in open {
        let Some(path) = session.path.clone().filter(|p| in_scope(p)) else { continue };
        let found = if session.is_dirty() { Some((this, pending.clone())) } else { solidcraft_engine::io::peek_design_format_file(&path) };
        if let Some((format, names)) = found
            && !out.iter().any(|(p, ..)| *p == path)
        {
            out.push((path, format, names));
        }
    }
    for path in app.home.recent.iter().take(RECENT_CHECKED) {
        if !in_scope(path) || out.iter().any(|(p, ..)| p == path) {
            continue;
        }
        if let Some((format, names)) = solidcraft_engine::io::peek_design_format_file(path) {
            out.push((path.clone(), format, names));
        }
    }
    out
}

#[cfg(target_arch = "wasm32")]
fn designs_to_check(_app: &SolveApp, _in_scope: &dyn Fn(&str) -> bool) -> Vec<(String, u32, Option<Vec<String>>)> {
    Vec::new()
}

// ---- the plan ---------------------------------------------------------------------------------

/// How a switch happens on this installation.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum How {
    /// SolidCraft downloads, verifies and installs it, as Update now does. `removes_first`: an
    /// older `.msi` replaces the installed one by removing it first.
    Install { method: &'static str, file: String, size: u64, removes_first: bool },
    /// A package manager or an unpacked archive: download `file` (when there is one) and run the
    /// commands, or unpack it over this copy when there are none.
    Commands { file: Option<String>, download: Option<String>, commands: Vec<String> },
    /// The browser app: its channels; there are no copies of older versions.
    Web { channels: Vec<String> },
    /// A launcher installed and updates this copy.
    Managed { manager: String },
    /// The organization's update feed (policy `UpdateFeedUrl`) decides the version.
    Organization,
    /// This copy can't switch (a development build, a release without its package).
    Unavailable { why: String },
}

/// What a switch to `version` does, shown before it starts and answered to `app.switch_version`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub version: String,
    pub current: String,
    /// `older`, `newer` or `same`.
    pub direction: &'static str,
    /// It is the newest release: switching to it ends a pin.
    pub latest: bool,
    pub how: How,
    /// Designs it would open with a warning (never a reason not to switch).
    pub designs: Vec<NewerDesign>,
    pub notes: String,
}

/// What [`plan_for`] needs to know about this copy.
pub struct Setup<'a> {
    pub kind: &'a InstallKind,
    pub arch: &'a str,
    pub current: &'a str,
    /// The one-click installation this copy has (None: package managed, or the host can't download).
    pub method: Option<&'a install::Method>,
    pub managed: Option<&'a str>,
    /// An organization's update feed is set.
    pub organization: bool,
    /// The newest stable release known.
    pub latest: Option<&'a str>,
}

fn direction(target: &str, current: &str) -> &'static str {
    match (parse_version(target), parse_version(current).map(|c| super::comparable(&c))) {
        (Some(t), Some(c)) if t < c => "older",
        (Some(t), Some(c)) if t > c => "newer",
        _ => "same",
    }
}

/// The plan for `release` on `setup`'s installation, with the designs `designs` checked.
pub fn plan_for(release: &Release, setup: &Setup<'_>, designs: Vec<NewerDesign>) -> Plan {
    let version = release.version().to_string();
    let direction = direction(&version, setup.current);
    let asset = release.asset_for(setup.kind, setup.arch);
    let file = asset.map(|a| a.name.clone());
    let download = asset.map(|a| a.url.clone());
    let older = direction == "older";
    let flatpak_file = format!("solidcraft-linux-{}.flatpak", if setup.arch == "aarch64" { "aarch64" } else { "x86_64" });
    let how = if let Some(manager) = setup.managed {
        How::Managed { manager: manager.to_string() }
    } else if setup.organization {
        How::Organization
    } else {
        match setup.kind {
            InstallKind::Web => How::Web { channels: WEB_CHANNELS.iter().map(|(_, url)| url.to_string()).collect() },
            InstallKind::Dev => How::Unavailable { why: tr!("versions.dev").to_string() },
            InstallKind::Flatpak(id) => How::Commands {
                download: release.assets.iter().find(|a| a.name == flatpak_file).map(|a| a.url.clone()).or_else(|| Some(release.page.clone())),
                file: Some(flatpak_file.clone()),
                commands: if setup.latest.is_some_and(|l| super::same_version(l, &version)) {
                    vec![format!("flatpak mask --remove {id}"), format!("flatpak update {id}")]
                } else {
                    vec![format!("flatpak install --reinstall ./{flatpak_file}"), format!("flatpak mask {id}")]
                },
            },
            // The Snap Store holds only the newest release (`snap revert` goes back one revision,
            // whatever that was): any other version is its downloaded `.snap`, installed as a local
            // revision, which the store never refreshes; the newest returns to the store's.
            InstallKind::Snap { store: true } => {
                if setup.latest.is_some_and(|l| super::same_version(l, &version)) {
                    How::Commands {
                        file: None,
                        download: None,
                        commands: vec!["sudo snap refresh --unhold solidcraft".into(), "sudo snap refresh --amend solidcraft".into()],
                    }
                } else {
                    let name = file.clone().unwrap_or_else(|| super::asset_name(setup.kind, setup.arch, &version).unwrap_or_default());
                    How::Commands {
                        file: Some(name.clone()),
                        download: download.clone().or_else(|| Some(release.page.clone())),
                        commands: vec![format!("sudo snap install --dangerous ./{name}")],
                    }
                }
            }
            InstallKind::Snap { store: false } | InstallKind::Deb { .. } | InstallKind::Rpm => {
                let name = file.clone().unwrap_or_else(|| super::asset_name(setup.kind, setup.arch, &version).unwrap_or_default());
                let command = match setup.kind {
                    InstallKind::Deb { .. } if older => format!("sudo apt install --allow-downgrades ./{name}"),
                    InstallKind::Deb { .. } => format!("sudo apt install ./{name}"),
                    InstallKind::Rpm if older => format!("sudo dnf downgrade ./{name}"),
                    InstallKind::Rpm => format!("sudo dnf install ./{name}"),
                    _ => format!("sudo snap install --dangerous ./{name}"),
                };
                // From SolidCraft's apt repository, `apt upgrade` would put the latest back over an
                // older release: hold it there, as the Flatpak is masked, and release the hold to
                // go forward again.
                let commands = match setup.kind {
                    InstallKind::Deb { repo: true } if older => vec![command, "sudo apt-mark hold solidcraft".into()],
                    InstallKind::Deb { repo: true } => vec!["sudo apt-mark unhold solidcraft".into(), command],
                    _ => vec![command],
                };
                How::Commands { file: Some(name), download: download.clone().or_else(|| Some(release.page.clone())), commands }
            }
            _ => match (setup.method, asset) {
                (Some(method), Some(asset)) => How::Install {
                    method: method_name(method),
                    file: asset.name.clone(),
                    size: asset.size,
                    removes_first: older && matches!(method, install::Method::Msi { .. }),
                },
                // A tarball, or a copy whose host can't download: the file, unpacked or run by hand.
                (_, Some(_)) => How::Commands { file, download, commands: Vec::new() },
                (_, None) => How::Unavailable { why: tr!("versions.no_package", version = &version, kind = setup.kind.label()) },
            },
        }
    };
    Plan {
        current: setup.current.to_string(),
        direction,
        latest: setup.latest.is_some_and(|l| super::same_version(l, &version)),
        how,
        designs: if older { designs } else { Vec::new() },
        notes: release.page.clone(),
        version,
    }
}

fn method_name(method: &install::Method) -> &'static str {
    match method {
        install::Method::AppImage(_) => "appimage",
        install::Method::Msi { .. } => "msi",
        install::Method::PortableZip(_) => "portable_zip",
        install::Method::Exe(_) => "exe",
        install::Method::Dmg => "dmg",
    }
}

// ---- the running state ------------------------------------------------------------------------

/// A release in the list, with its first line of notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub release: Release,
    pub highlight: String,
}

/// The first line of release notes worth showing, as plain text cut to a line: the first item
/// under a "Highlights" heading (every release's notes open with the same introduction and an
/// installation section), else the first item, else the first paragraph.
pub fn highlight(notes: &str) -> String {
    use super::{Block, Span};
    let blocks = super::parse_markdown(notes);
    let plain = |spans: &[Span]| {
        spans
            .iter()
            .map(|span| match span {
                Span::Text(t) | Span::Strong(t) | Span::Code(t) | Span::Link { text: t, .. } => t.as_str(),
            })
            .collect::<String>()
    };
    let after_highlights = blocks
        .iter()
        .position(|b| matches!(b, Block::Heading(spans) if plain(spans).trim().eq_ignore_ascii_case("highlights")))
        .and_then(|at| blocks.iter().skip(at).find_map(|b| if let Block::Item(_, spans) = b { Some(spans.clone()) } else { None }));
    let first_item = || blocks.iter().find_map(|b| if let Block::Item(_, spans) = b { Some(spans.clone()) } else { None });
    let first_paragraph = || blocks.iter().find_map(|b| if let Block::Paragraph(spans) = b { Some(spans.clone()) } else { None });
    let text = after_highlights
        .or_else(first_item)
        .or_else(first_paragraph)
        .unwrap_or_default()
        .into_iter()
        .map(|span| match span {
            Span::Text(t) | Span::Strong(t) | Span::Code(t) | Span::Link { text: t, .. } => t,
        })
        .collect::<String>();
    let text = text.trim();
    if text.chars().count() > HIGHLIGHT_CHARS {
        format!("{}…", text.chars().take(HIGHLIGHT_CHARS - 1).collect::<String>().trim_end())
    } else {
        text.to_string()
    }
}

type Job = (Receiver<Result<install::Outcome, String>>, Arc<install::Progress>);

#[derive(Default)]
pub struct Versions {
    /// The Versions window is open.
    pub open: bool,
    /// Show pre-releases (release candidates, nightlies, a minor's first builds) too.
    pub prereleases: bool,
    /// The releases read so far, newest first.
    pub entries: Vec<Entry>,
    /// Pages read (0: none yet).
    pages: u32,
    /// The last page was full: there may be more.
    pub more: bool,
    pub status: Status,
    rx: Option<Receiver<Result<Vec<Release>, FetchError>>>,
    last_fetch: f64,
    /// The version picked in the list, and what switching to it does.
    pub plan: Option<Plan>,
    /// The switch in progress.
    job: Option<Job>,
    /// The last switch's result, for the version it was to.
    pub installed: Option<(String, Result<install::Outcome, String>)>,
    /// What the last start found of a switch that did not go as planned ([`take_switch_result`]).
    pub notice: Option<String>,
    /// A test's release list, in place of GitHub's (`SOLIDCRAFT_UPDATE_FEED` does the same for
    /// the latest release).
    pub feed: Option<Vec<Release>>,
}

impl Versions {
    /// A switch is downloading.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The listed release of `version`.
    pub fn find(&self, version: &str) -> Option<&Release> {
        self.entries.iter().map(|e| &e.release).find(|r| super::same_version(r.version(), version))
    }

    /// The newest stable release listed.
    pub fn latest(&self) -> Option<&Release> {
        self.entries.iter().map(|e| &e.release).filter(|r| !r.prerelease).max_by(|a, b| parse_version(&a.tag).cmp(&parse_version(&b.tag)))
    }

    /// The rows shown: stable releases, and pre-releases when asked for (this version always).
    pub fn shown(&self) -> impl Iterator<Item = &Entry> {
        let current = current_version();
        self.entries.iter().filter(move |e| self.prereleases || !e.release.prerelease || super::same_version(e.release.version(), current))
    }
}

/// The list can be read here: the host has an HTTP client (or a test list is set) and nothing
/// stops update checks (the policy, `SOLIDCRAFT_UPDATE_CHECK=0`). The Flatpak has no network.
fn can_list(app: &mut SolveApp) -> bool {
    app.updater.versions.feed.is_some()
        || (!super::STORE_BUILD
            && !app.updater.off
            && app.policy.mandatory.check_for_updates() != Some(false)
            && app.services.http_get.is_some()
            && app.updater.kind().checks())
}

/// Open the window and read the first page (Help ▸ Versions…).
pub fn open(app: &mut SolveApp, ctx: &egui::Context) {
    app.updater.versions.open = true;
    if app.updater.versions.entries.is_empty() {
        fetch(app, ctx, 1);
    }
}

/// Read page `page` of the list (1 starts over).
fn fetch(app: &mut SolveApp, ctx: &egui::Context, page: u32) {
    let now = unix_now();
    let v = &mut app.updater.versions;
    if v.rx.is_some() || (page == 1 && now - v.last_fetch < REFRESH_COOLDOWN_S && !v.entries.is_empty()) {
        return;
    }
    if now < app.preferences.update.rate_limited_until {
        let wait = (app.preferences.update.rate_limited_until - now).max(0.0) as u64;
        app.updater.versions.status = Status::Failed(FetchError::RateLimited { retry_after_s: wait }.to_string());
        return;
    }
    if !can_list(app) {
        return;
    }
    let v = &mut app.updater.versions;
    v.last_fetch = now;
    if page == 1 {
        v.pages = 0;
    }
    if let Some(list) = v.feed.clone() {
        v.pages = 1;
        v.more = false;
        v.entries = list.into_iter().map(|release| Entry { highlight: highlight(&release.notes), release }).collect();
        v.status = Status::Idle;
        return;
    }
    let Some(get) = app.services.http_get.clone() else { return };
    let (tx, rx) = std::sync::mpsc::channel();
    v.rx = Some(rx);
    v.status = Status::Checking;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("versions-list".into()).spawn(move || {
            let _ = tx.send(get(&list_url(page)).and_then(|body| Release::parse_list(&body)));
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            app.updater.versions.rx = None;
            app.updater.versions.status = Status::Failed(e.to_string());
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, tx, get);
        app.updater.versions.rx = None;
        app.updater.versions.status = Status::Idle;
    }
}

/// Per frame: collect a page of the list and a finished switch.
pub fn poll(app: &mut SolveApp) {
    if let Some(rx) = &app.updater.versions.rx {
        let result = match rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(FetchError::Failed("the list stopped".into()))),
        };
        if let Some(result) = result {
            let v = &mut app.updater.versions;
            v.rx = None;
            match result {
                Ok(list) => {
                    if v.pages == 0 {
                        v.entries.clear();
                    }
                    v.pages += 1;
                    v.more = list.len() >= PER_PAGE;
                    for release in list {
                        if v.find(release.version()).is_none() {
                            v.entries.push(Entry { highlight: highlight(&release.notes), release });
                        }
                    }
                    v.status = Status::Idle;
                }
                Err(e) => {
                    v.status = Status::Failed(e.to_string());
                    if let FetchError::RateLimited { retry_after_s } = &e {
                        app.preferences.update.rate_limited_until = unix_now() + (*retry_after_s as f64).clamp(60.0, super::CHECK_INTERVAL_S);
                    }
                }
            }
        }
    }
    let Some((rx, progress)) = &app.updater.versions.job else { return };
    let result = match rx.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("the switch stopped".into()),
    };
    // Cancelled: the worker stopped short of installing (a switch it finished anyway counts).
    let cancelled = progress.cancel.load(std::sync::atomic::Ordering::Relaxed) && result.is_err();
    app.updater.versions.job = None;
    if cancelled {
        return;
    }
    let version = app.updater.versions.plan.as_ref().map(|p| p.version.clone()).unwrap_or_default();
    let older_msi = app.updater.versions.plan.as_ref().is_some_and(|p| matches!(p.how, How::Install { removes_first: true, .. }));
    // Remembered once the new version is in place (or its installer is ready), never for a
    // switch that failed.
    if result.is_ok()
        && let Some(plan) = app.updater.versions.plan.clone()
    {
        remember(app, &plan);
    }
    super::take_outcome(app, &result, !older_msi);
    app.updater.versions.installed = Some((version, result));
}

/// The plan for `version` on this installation (`None`: not in the list).
pub fn plan(app: &mut SolveApp, version: &str) -> Option<Plan> {
    plan_in(app, version, &|_| true)
}

/// [`plan`] naming (and reading) only the designs whose paths `in_scope` takes.
fn plan_in(app: &mut SolveApp, version: &str, in_scope: &dyn Fn(&str) -> bool) -> Option<Plan> {
    let release = app.updater.versions.find(version)?.clone();
    let latest = app.updater.versions.latest().map(|r| r.version().to_string());
    let kind = app.updater.kind().clone();
    let managed = app.updater.managed_by().map(str::to_string);
    let method = super::install_method(app);
    let older = direction(release.version(), current_version()) == "older";
    let designs = if older { newer_designs(format_table(), release.version(), &designs_to_check(app, in_scope)) } else { Vec::new() };
    let setup = Setup {
        kind: &kind,
        arch: std::env::consts::ARCH,
        current: current_version(),
        method: method.as_ref(),
        managed: managed.as_deref(),
        organization: app.policy.update_feed_url().is_some(),
        latest: latest.as_deref(),
    };
    Some(plan_for(&release, &setup, designs))
}

/// Pick `version` in the list: show its plan (nothing starts).
pub fn select(app: &mut SolveApp, version: &str) -> Option<Plan> {
    let plan = plan(app, version)?;
    app.updater.versions.plan = Some(plan.clone());
    app.updater.versions.installed = None;
    Some(plan)
}

/// Remember the choice: a pin to anything but the newest release, and the newest skipped for
/// releases that know only "Skip this version"; the newest release ends both.
fn remember(app: &mut SolveApp, plan: &Plan) {
    let memo = &mut app.preferences.update;
    if plan.latest {
        memo.pinned.clear();
        memo.skipped.clear();
        memo.remind_after = 0.0;
    } else {
        memo.pinned = plan.version.clone();
        if let Some(latest) = app.updater.versions.latest() {
            memo.skipped = latest.version().to_string();
            memo.pin_skipped = memo.skipped.clone();
        }
    }
}

/// Switch (the user confirmed the plan): download, verify and install exactly that release.
pub fn switch(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(plan) = app.updater.versions.plan.clone() else { return };
    if !matches!(plan.how, How::Install { .. }) || app.updater.versions.job.is_some() || app.updater.job.is_some() {
        return;
    }
    let (Some(release), Some(method), Some(get), Some(download)) = (
        app.updater.versions.find(&plan.version).cloned(),
        super::install_method(app),
        app.services.http_get.clone(),
        app.services.http_download.clone(),
    ) else {
        return;
    };
    // Going back on Windows removes this version before the older one installs: this version's
    // own package comes first, verified, as the way back (install::msi_downgrade).
    let wayback = if matches!(plan.how, How::Install { removes_first: true, .. }) {
        match app.updater.versions.find(current_version()).cloned() {
            Some(release) => Some(release),
            None => {
                let why = format!("this version ({}) is not in the release list, so its installer can't be kept as the way back", current_version());
                app.updater.versions.installed = Some((plan.version.clone(), Err(why)));
                return;
            }
        }
    } else {
        None
    };
    let kind = app.updater.kind().clone();
    let progress = Arc::new(install::Progress::default());
    let (tx, rx) = std::sync::mpsc::channel();
    app.updater.versions.installed = None;
    app.updater.versions.job = Some((rx, progress.clone()));
    #[cfg(not(target_arch = "wasm32"))]
    {
        let ctx = ctx.clone();
        let staging = std::env::temp_dir().join("solidcraft-update");
        let net = install::Net { get, download, feed: None, feed_url: None };
        let spawned = std::thread::Builder::new().name("versions-switch".into()).spawn(move || {
            let arch = std::env::consts::ARCH;
            // Each version in its own folder: the packages have the same file name.
            let result = install::install_release(&release, &kind, &method, arch, &net, &staging.join(&release.tag), &progress);
            let result = match (result, wayback) {
                (Ok(install::Outcome::Installer(_, args)), Some(back)) => {
                    let way = install::install_release(&back, &kind, &method, arch, &net, &staging.join(format!("wayback-{}", back.tag)), &progress);
                    match (way, args.get(1), std::env::current_exe()) {
                        (Ok(install::Outcome::Installer(_, back_args)), Some(target), Ok(exe)) => match back_args.get(1) {
                            Some(wayback) => {
                                let per_user = matches!(method, install::Method::Msi { per_user: true });
                                let folder = exe.parent().map(Path::to_path_buf).unwrap_or_default();
                                let (program, args) = install::msi_downgrade(&install::MsiSwitch {
                                    target: Path::new(target),
                                    wayback: Path::new(wayback),
                                    target_version: release.version(),
                                    current_version: back.version(),
                                    per_user,
                                    folder: &folder,
                                    exe: &exe,
                                    result: &staging.join(install::SWITCH_RESULT),
                                });
                                Ok(install::Outcome::Installer(program, args))
                            }
                            None => Err("the way back could not be prepared; nothing was changed".into()),
                        },
                        (Err(e), ..) => {
                            Err(format!("{}'s installer, kept as the way back, could not be fetched ({e}); nothing was changed", back.version()))
                        }
                        _ => Err("the installer could not be prepared; nothing was changed".into()),
                    }
                }
                (result, _) => result,
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            app.updater.versions.job = None;
            app.updater.versions.installed = Some((plan.version.clone(), Err(e.to_string())));
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, tx, release, method, get, download, kind, progress);
        app.updater.versions.job = None;
    }
}

/// Cancel the switch downloading. Its job stays until the worker has stopped ([`poll`]), so
/// [`Versions::busy`] holds and no other switch or update starts beside it.
pub fn cancel_switch(app: &mut SolveApp) {
    if let Some((_, progress)) = &app.updater.versions.job {
        progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Use latest: end the pin and pick the newest release.
pub fn use_latest(app: &mut SolveApp) {
    app.preferences.update.pinned.clear();
    app.preferences.update.skipped.clear();
    app.preferences.update.pin_skipped.clear();
    app.preferences.update.remind_after = 0.0;
    if let Some(latest) = app.updater.versions.latest().map(|r| r.version().to_string())
        && !super::same_version(&latest, current_version())
    {
        select(app, &latest);
    }
}

// ---- control ----------------------------------------------------------------------------------

fn entry_json(e: &Entry, latest: Option<&str>) -> Value {
    json!({
        "version": e.release.version(),
        "date": e.release.date(),
        "prerelease": e.release.prerelease,
        "latest": latest.is_some_and(|l| super::same_version(l, e.release.version())),
        "current": super::same_version(e.release.version(), current_version()),
        "highlight": e.highlight,
        "notes": e.release.page,
    })
}

/// `app.versions {prereleases?, more?}`: the releases read so far (the first call starts reading
/// them: `loading`), this version and the pin. `more` reads the next page.
pub fn control_list(app: &mut SolveApp, ctx: &egui::Context, p: &Value) -> Result<Value, String> {
    if let Some(on) = p.get("prereleases").and_then(Value::as_bool) {
        app.updater.versions.prereleases = on;
    }
    if app.updater.versions.entries.is_empty() {
        fetch(app, ctx, 1);
    } else if p.get("more").and_then(Value::as_bool) == Some(true) && app.updater.versions.more {
        let next = app.updater.versions.pages + 1;
        fetch(app, ctx, next);
    }
    let can = can_list(app);
    let v = &app.updater.versions;
    let latest = v.latest().map(|r| r.version().to_string());
    let error = match &v.status {
        Status::Failed(e) => Some(e.clone()),
        _ => None,
    };
    let pinned = &app.preferences.update.pinned;
    Ok(json!({
        "current": current_version(),
        "install": app.updater.kind.as_ref().map(InstallKind::label),
        "pinned": Some(pinned).filter(|p| !p.is_empty()),
        "latest": latest,
        "loading": v.rx.is_some(),
        "more": v.more,
        "available": can,
        "error": error,
        "releases": v.shown().map(|e| entry_json(e, latest.as_deref())).collect::<Vec<_>>(),
    }))
}

/// `app.switch_version {version}`: open Versions with `version` picked and answer what switching
/// to it does. Nothing starts until the user presses Switch in the window.
pub fn control_switch(app: &mut SolveApp, ctx: &egui::Context, p: &Value, in_chat_turn: bool) -> Result<Value, String> {
    // A session confined to folders (`--allow-path`) hears only of its own designs; the window
    // still lists them all.
    let scope = crate::control::request_scope_for_request(&app.session, "app.switch_version", p, in_chat_turn)?;
    if app.updater.versions.busy() {
        return Err("a switch is downloading; wait for it or cancel it in Help ▸ Versions".into());
    }
    let version = p.get("version").and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).ok_or("`version` is required")?;
    if parse_version(version).is_none() {
        return Err(format!("`{}` is not a version", version.chars().take(40).collect::<String>()));
    }
    open(app, ctx);
    if app.updater.versions.rx.is_some() && app.updater.versions.find(version).is_none() {
        return Ok(json!({"loading": true, "hint": "the release list is still loading; ask again"}));
    }
    let mut plan =
        select(app, version).ok_or_else(|| format!("{version} is not in the release list (app.versions lists them; `more` reads older ones)"))?;
    if let Some(scope) = &scope
        && let Some(scoped) = plan_in(app, version, &|path| scope.check(path).is_ok())
    {
        plan = scoped;
    }
    let mut out = serde_json::to_value(&plan).map_err(|e| e.to_string())?;
    out["confirm"] = json!("the user confirms in Help ▸ Versions");
    Ok(out)
}

// ---- the window -------------------------------------------------------------------------------

/// What the footer does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Browse,
    Ready,
    Downloading,
    Restart,
    ReadyDmg,
    Started,
}

/// The Versions window.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.updater.versions.open {
        return;
    }
    // Opened at start by a switch's result: read the list as Help ▸ Versions does.
    if app.updater.versions.entries.is_empty() && app.updater.versions.rx.is_none() && app.updater.versions.last_fetch == 0.0 {
        fetch(app, ctx, 1);
    }
    let notice = app.updater.versions.notice.clone();
    let can = can_list(app);
    let kind = app.updater.kind().clone();
    let pinned = Some(app.preferences.update.pinned.clone()).filter(|p| app.preferences.update.pinned_to(current_version()) && !p.is_empty());
    let current = current_version().to_string();
    let state = match &app.updater.versions.installed {
        _ if app.updater.versions.job.is_some() => State::Downloading,
        Some((_, Ok(install::Outcome::Restart(_)))) => State::Restart,
        Some((_, Ok(install::Outcome::DmgReady(_)))) => State::ReadyDmg,
        Some((_, Ok(install::Outcome::Installer(..)))) => State::Started,
        _ if app.updater.versions.plan.as_ref().is_some_and(|p| matches!(p.how, How::Install { .. }) && p.direction != "same") => State::Ready,
        _ => State::Browse,
    };
    let plan = app.updater.versions.plan.clone();
    let switch_label = plan.as_ref().map(|p| tr!("versions.switch", version = &p.version)).unwrap_or_default();
    let (ok, cancel) = match state {
        State::Ready => (switch_label.as_str(), tr!("ui.close")),
        State::Downloading => ("", tr!("ui.cancel")),
        State::Restart => (tr!("update.restart"), tr!("update.restart_later")),
        State::ReadyDmg => (tr!("update.quit_and_update"), tr!("ui.close")),
        State::Browse | State::Started => ("", tr!("ui.close")),
    };
    let blocked = app.updater.job.is_some();
    let mut picked: Option<String> = None;
    let mut more = false;
    let mut retry = false;
    let mut latest_clicked = false;
    let mut copied = false;
    let mut opened: Option<String> = None;
    let mut prereleases = app.updater.versions.prereleases;
    let id = egui::Id::unique("sc_versions");
    let v = &app.updater.versions;
    let latest = v.latest().map(|r| r.version().to_string());
    let rows: Vec<(String, String, String, bool, bool)> = v
        .shown()
        .map(|e| {
            let version = e.release.version().to_string();
            let is_latest = latest.as_deref().is_some_and(|l| super::same_version(l, &version));
            (version, e.release.date().to_string(), e.highlight.clone(), is_latest, e.release.prerelease)
        })
        .collect();
    let (status, loading, has_more) = (v.status.clone(), v.rx.is_some(), v.more);
    let progress = v.job.as_ref().map(|(_, p)| {
        let done = p.done.load(std::sync::atomic::Ordering::Relaxed);
        let total = p.total.load(std::sync::atomic::Ordering::Relaxed).max(1);
        (done, total)
    });
    let failed = match &v.installed {
        Some((_, Err(e))) => Some(e.clone()),
        _ => None,
    };
    let (closed, answer) =
        ui_kit::Window::new(id, "update", tr!("versions.title")).cards(2.2).actions(ok, cancel, None).wrap_actions().show(ctx, !blocked, |ui| {
            if let Some(notice) = &notice {
                ui_kit::text(ui, notice, ui_kit::Text::Report("versions_notice", true));
            }
            ui_kit::text(ui, &tr!("versions.you_have", version = &current, kind = kind.label()), ui_kit::Text::Note("versions_have"));
            if let Some(pin) = &pinned {
                ui.horizontal_wrapped(|ui| {
                    ui_kit::text(ui, &tr!("versions.pinned", version = pin), ui_kit::Text::Report("versions_pinned", false));
                    let b = ui_kit::button(ui, tr!("versions.use_latest"), ui_kit::Button::Small);
                    crate::scenario::publish_target("versions:use_latest", b.rect);
                    latest_clicked = b.clicked();
                });
            }
            if kind == InstallKind::Web {
                ui_kit::text(ui, tr!("versions.web"), ui_kit::Text::Report("versions_web", false));
                for (label, url) in WEB_CHANNELS {
                    ui.hyperlink_to(solidcraft_ui_text::tr_by_id(label), url).backing_on_hover_text(url);
                }
                return;
            }
            if let InstallKind::Flatpak(app_id) = &kind {
                // The Flatpak has no network permission: it can't read the list.
                ui_kit::text(ui, tr!("versions.flatpak"), ui_kit::Text::Report("versions_flatpak", false));
                for cmd in ["flatpak install --reinstall ./solidcraft-linux-x86_64.flatpak".to_string(), format!("flatpak mask {app_id}")] {
                    ui_kit::label_actions(ui, &cmd, |ui| {
                        if ui_kit::button(ui, tr!("update.copy"), ui_kit::Button::Small).clicked() {
                            ui.ctx().copy_text(cmd.clone());
                        }
                    });
                }
                if ui_kit::button(ui, tr!("update.release_page"), ui_kit::Button::Normal).clicked() {
                    opened = Some("https://github.com/tangency-labs/solidcraft/releases".into());
                }
                return;
            }
            if !can {
                ui_kit::text(ui, tr!("versions.unavailable"), ui_kit::Text::Report("versions_unavailable", false));
                return;
            }
            let toggle = ui_kit::checkbox(ui, tr!("versions.show_prereleases"), &mut prereleases);
            crate::scenario::publish_target("versions:prereleases", toggle.rect);
            let columns = [
                ui_kit::Column::new(tr!("versions.version"), 0.7).flex(),
                // Latest, This version or Pre-release, as a badge.
                ui_kit::Column::new("", 0.9).flex(),
                ui_kit::Column::new(tr!("versions.released"), 0.8).flex(),
                ui_kit::Column::new(tr!("versions.highlight"), 2.4).flex(),
            ];
            let empty = if loading { tr!("update.checking") } else { tr!("versions.none") };
            egui::ScrollArea::vertical().id_salt("versions_list").max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                ui_kit::table_fitted(ui, "versions", &columns, empty, |ui, table| {
                    table.headers(ui, |_, _| false);
                    for (version, date, text, is_latest, pre) in &rows {
                        let selected = plan.as_ref().is_some_and(|p| p.version == *version);
                        let row = table.row(ui, version, selected, |row| {
                            row.cell(|ui| ui_kit::text(ui, version, ui_kit::Text::Cell));
                            row.cell(|ui| {
                                if super::same_version(version, &current) {
                                    ui_kit::settings_badge(ui, tr!("versions.current"), false);
                                } else if *is_latest {
                                    ui_kit::settings_badge(ui, tr!("versions.latest"), false);
                                } else if *pre {
                                    ui_kit::settings_badge(ui, tr!("versions.prerelease"), true);
                                }
                            });
                            row.cell(|ui| ui_kit::text(ui, date, ui_kit::Text::Cell));
                            row.cell(|ui| ui_kit::text(ui, text, ui_kit::Text::Cell).backing_on_hover_text(text));
                        });
                        crate::scenario::publish_target(&format!("versions:row:{version}"), row.rect);
                        if row.clicked() {
                            picked = Some(version.clone());
                        }
                    }
                });
                if has_more && !loading {
                    let b = ui_kit::button(ui, tr!("versions.more"), ui_kit::Button::Small);
                    crate::scenario::publish_target("versions:more", b.rect);
                    more = b.clicked();
                }
            });
            if let Status::Failed(e) = &status {
                ui.horizontal_wrapped(|ui| {
                    ui_kit::text(ui, &tr!("update.failed", error = e), ui_kit::Text::Report("versions_failed", true));
                    retry = ui_kit::button(ui, tr!("update.check_now"), ui_kit::Button::Small).clicked();
                });
            }
            if let Some(plan) = &plan {
                plan_view(ui, plan, &mut copied, &mut opened);
            }
            match (state, progress, &failed) {
                (State::Downloading, Some((done, total)), _) => {
                    let mb = |b: u64| format!("{:.1}", b as f64 / 1_048_576.0);
                    ui_kit::text(
                        ui,
                        &tr!("update.downloading", done = &mb(done), total = &mb(total)),
                        ui_kit::Text::Report("versions_downloading", false),
                    );
                    ui_kit::progress(ui, "versions_download", done as f32 / total as f32);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                }
                (State::Restart, ..) => {
                    let version = plan.as_ref().map(|p| p.version.as_str()).unwrap_or_default();
                    ui_kit::text(ui, &tr!("update.installed", version = version), ui_kit::Text::Report("versions_installed", false));
                }
                (State::Started, ..) => {
                    ui_kit::text(ui, tr!("update.installer_started"), ui_kit::Text::Report("versions_installer", false));
                }
                (State::ReadyDmg, ..) => {
                    ui_kit::text(ui, tr!("update.dmg_ready"), ui_kit::Text::Report("versions_dmg", false));
                }
                (_, _, Some(e)) => {
                    ui_kit::text(ui, &tr!("versions.failed", error = e), ui_kit::Text::Report("versions_failed_install", true));
                }
                _ => {}
            }
            if blocked {
                ui_kit::text(ui, tr!("versions.update_running"), ui_kit::Text::Note("versions_blocked"));
            }
        });
    if let Some(area) = ctx.memory(|m| m.area_rect(id)) {
        crate::scenario::publish_rect("versions:window", area);
    }
    app.updater.versions.prereleases = prereleases;
    if let Some(url) = opened {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
    if copied && let Some(plan) = app.updater.versions.plan.clone() {
        // Copying the command is as far as SolidCraft sees a package-managed switch go: remember
        // it as if it ran (a start of any other version forgets the pin).
        remember(app, &plan);
    }
    // While a switch downloads, its plan stays the one on screen.
    let busy = app.updater.versions.busy();
    if latest_clicked && !busy {
        use_latest(app);
    }
    if let Some(version) = picked.filter(|_| !busy) {
        select(app, &version);
    }
    if more {
        let next = app.updater.versions.pages + 1;
        fetch(app, ctx, next);
    }
    if retry {
        app.updater.versions.last_fetch = 0.0;
        fetch(app, ctx, 1);
    }
    match (state, answer) {
        (State::Ready, ui_kit::Action::Ok) => switch(app, ctx),
        (State::Restart, ui_kit::Action::Ok) => {
            if let Some((_, Ok(install::Outcome::Restart(program)))) = app.updater.versions.installed.clone() {
                super::restart_into(app, program);
            }
        }
        (State::ReadyDmg, ui_kit::Action::Ok) => {
            if let Some((_, Ok(install::Outcome::DmgReady(dmg)))) = app.updater.versions.installed.clone()
                && !super::open_dmg_on_quit(app, &dmg)
            {
                app.updater.versions.installed = None;
            }
        }
        (State::Downloading, ui_kit::Action::Cancel) => cancel_switch(app),
        (_, ui_kit::Action::Cancel) => {
            app.updater.versions.open = false;
            app.updater.versions.notice = None;
        }
        _ if closed => {
            app.updater.versions.open = false;
            app.updater.versions.notice = None;
        }
        _ => {}
    }
}

/// The picked version: what switching to it does, and the designs it would warn about.
fn plan_view(ui: &mut egui::Ui, plan: &Plan, copied: &mut bool, opened: &mut Option<String>) {
    ui.add_space(solidcraft_theme::Tokens::get().space_8);
    let heading = match plan.direction {
        "older" => tr!("versions.plan_older", version = &plan.version),
        "newer" => tr!("versions.plan_newer", version = &plan.version),
        _ => tr!("versions.plan_same", version = &plan.version),
    };
    ui_kit::text(ui, &heading, ui_kit::Text::Heading("versions_plan"));
    match &plan.how {
        How::Install { method, file, size, removes_first } => {
            let mb = format!("{:.0}", *size as f64 / 1_048_576.0);
            ui_kit::text(ui, &tr!("versions.install", file = file, size = &mb), ui_kit::Text::Note("versions_how"));
            let then = match *method {
                "msi" if *removes_first => tr!("versions.then_msi_older", current = &plan.current, version = &plan.version),
                "msi" => tr!("versions.then_msi").to_string(),
                "dmg" => tr!("versions.then_dmg").to_string(),
                _ => tr!("versions.then_restart").to_string(),
            };
            ui_kit::text(ui, &then, ui_kit::Text::Note("versions_then"));
        }
        How::Commands { file, download, commands } => {
            if commands.is_empty() {
                ui_kit::text(ui, &tr!("versions.unpack", file = file.as_deref().unwrap_or_default()), ui_kit::Text::Note("versions_how"));
            } else {
                ui_kit::text(ui, tr!("versions.commands"), ui_kit::Text::Note("versions_how"));
                for cmd in commands {
                    ui_kit::label_actions(ui, cmd, |ui| {
                        let b = ui_kit::button(ui, tr!("update.copy"), ui_kit::Button::Small);
                        if b.clicked() {
                            ui.ctx().copy_text(cmd.clone());
                            *copied = true;
                        }
                    });
                }
            }
            if let Some(url) = download {
                let label = file.as_deref().map(|f| tr!("versions.download", file = f)).unwrap_or_else(|| tr!("update.release_page").to_string());
                if ui_kit::button(ui, &label, ui_kit::Button::Normal).backing_on_hover_text(url).clicked() {
                    *opened = Some(url.clone());
                }
            }
        }
        How::Web { .. } => {}
        How::Managed { manager } => {
            ui_kit::text(ui, &tr!("versions.managed", manager = manager), ui_kit::Text::Note("versions_how"));
        }
        How::Organization => {
            ui_kit::text(ui, tr!("versions.organization"), ui_kit::Text::Note("versions_how"));
        }
        How::Unavailable { why } => {
            ui_kit::text(ui, why, ui_kit::Text::Note("versions_how"));
        }
    }
    if !plan.designs.is_empty() {
        ui_kit::text(ui, &tr!("versions.newer_designs", version = &plan.version), ui_kit::Text::Report("versions_designs", true));
        for d in plan.designs.iter().take(5) {
            let name = Path::new(&d.path).file_name().map_or(d.path.clone(), |n| n.to_string_lossy().to_string());
            ui_kit::text(ui, &format!("• {name}"), ui_kit::Text::Note("versions_design")).backing_on_hover_text(&d.path);
        }
        if plan.designs.len() > 5 {
            let rest = (plan.designs.len() - 5).to_string();
            ui_kit::text(ui, &tr!("versions.and_more", count = &rest), ui_kit::Text::Note("versions_design_more"));
        }
    }
    if !plan.latest && plan.direction != "same" && matches!(plan.how, How::Install { .. } | How::Commands { .. }) {
        ui_kit::text(ui, &tr!("versions.pin_note", version = &plan.version), ui_kit::Text::Note("versions_pin_note"));
    }
    let notes = ui_kit::button(ui, tr!("versions.notes"), ui_kit::Button::Small).backing_on_hover_text(&plan.notes);
    crate::scenario::publish_target("versions:notes", notes.rect);
    if notes.clicked() {
        *opened = Some(plan.notes.clone());
    }
}
