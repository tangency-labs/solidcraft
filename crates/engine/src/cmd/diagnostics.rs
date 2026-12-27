//! Crash reports, for agents and people (see `crate::crash` and docs/crash-reports.md): list
//! them, read one, delete them. They live on this computer and are never sent anywhere. And the
//! profiler (`solidcraft_profile`, docs/perf.md): where the time goes, SMLib's calls to commands.

use serde_json::Value;

use super::CommandSpec;
use crate::params::{bad, str_};
use crate::schema::diagnostics::{
    CrashReport, CrashReportList, CrashReportParams, CrashReportsClearParams, CrashReportsCleared, CrashReportsParams, CrashTestParams,
    CrashTestResult, ReportIssueParams, ReportIssueReply, ReportIssueStatusParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session, crash};

const LIST_CONTRACT: TypedContract<CrashReportsParams> = TypedContract::new();
const READ_CONTRACT: TypedContract<CrashReportParams> = TypedContract::new();
const CLEAR_CONTRACT: TypedContract<CrashReportsClearParams> = TypedContract::new();
const CRASH_TEST_CONTRACT: TypedContract<CrashTestParams> = TypedContract::new();
const REPORT_CONTRACT: TypedContract<ReportIssueParams> = TypedContract::new();
const REPORT_STATUS_CONTRACT: TypedContract<ReportIssueStatusParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("diagnostics.report_issue", "Report an Issue", crate::checked!("diagnostics.report_issue", report_issue))
        .icon("bug_report")
        .noundo()
        .contract(&REPORT_CONTRACT)
        .output(output_schema_for::<ReportIssueReply>)
        .params(
            "title: string; description?: string; type?: bug | feature | question; app?: slug (default solidcraft); system?, repro?, \
             log?, screenshot?: bool (default true); design?, crash?: bool (default false). Files a problem report on \
             tickets.solidcraft.io for the person: the app gathers what the report dialog would, sends it as a draft and opens it \
             in their browser to review and file. Ask the person first. design and crash are never sent on an agent's word: \
             the design goes when the person left the report dialog's model box ticked (their saved choice; design omitted \
             follows it, design: false leaves it out); otherwise asking for it, or for crash, shows the report dialog for the \
             person to tick them. Returns {report, status, message?, url?, ticket?, \
             dropped?}; follow it with diagnostics.report_issue_status. Needs the SolidCraft app (not headless)",
        ),
    CommandSpec::new("diagnostics.report_issue_status", "Report Status", crate::checked!("diagnostics.report_issue_status", report_issue_status))
        .icon("bug_report")
        .noundo()
        .contract(&REPORT_STATUS_CONTRACT)
        .output(output_schema_for::<ReportIssueReply>)
        .params(
            "report: id from diagnostics.report_issue. Returns {report, status, message?, url?, ticket?, dropped?}: status pending, \
             awaiting_user (the report dialog waits for the person), sending, opened (in their browser to file), filed, queued \
             (offline) or failed",
        ),
    CommandSpec::new("diagnostics.crash_reports", "Crash Reports", crate::checked!("diagnostics.crash_reports", list))
        .any_part()
        .icon("bug_report")
        .noundo()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<CrashReportList>)
        .params(
            "limit?: number (default 20). Lists this computer's crash reports, newest first: {dir, reports: [{id, kind, time, message, \
             command, count, version, path, replayable}]}. kind: command_panic | panic | kernel_panic_recovered | unclean_exit | device_lost | device_lost_recovered (a lost graphics device replaced in the same session, with its renderer). \
             Read one with diagnostics.crash_report; reproduce it with `solidcraft-cli crashes replay <id>`",
        ),
    CommandSpec::new("diagnostics.crash_report", "Crash Report", crate::checked!("diagnostics.crash_report", read))
        .any_part()
        .icon("bug_report")
        .noundo()
        .contract(&READ_CONTRACT)
        .output(output_schema_for::<CrashReport>)
        .params(
            "id: report id. The whole report: message, location, backtrace, app version and commit, system, the command that \
             crashed and the recent ones, notes, and design_path / replay_path when the crash can be replayed \
             (`solidcraft-cli run <replay_path> --in <design_path>`)",
        ),
    CommandSpec::new("diagnostics.crash_reports.clear", "Delete Crash Reports", crate::checked!("diagnostics.crash_reports.clear", clear))
        .any_part()
        .icon("delete")
        .noundo()
        .contract(&CLEAR_CONTRACT)
        .output(output_schema_for::<CrashReportsCleared>)
        .params("id?: one report (default: all). Returns {deleted}"),
    CommandSpec::new("diagnostics.profile", "Profile", crate::checked!("diagnostics.profile", profile))
        .any_part()
        .icon("bug_report")
        .noundo()
        .contract(&PROFILE_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::diagnostics::ProfileReport>)
        .params(
            "enabled?: bool (start or stop recording); reset?: bool (forget what was recorded); top?: rows (default 20, 0: all); \
             trace?: path (write the recorded spans as a Chrome trace-event file, for chrome://tracing or Perfetto). Returns what \
             was recorded before enabled and reset apply: {compiled, enabled, wall_ms, spans, dropped, by_category: [{category, \
             self_ms, share}], rows: [{category, name, count, total_ms, self_ms, max_ms}], rows_total, trace?}, the rows the most \
             self time first. Categories: solidcore (the kernel's calls), kernel, feature (one per feature \
             computed, by its type), doc, command, import (STEP/IGES stages), io. Self time is a span's time less the spans \
             inside it; total counts its outermost run only. Recording also starts with SOLIDCRAFT_PROFILE=1, the CLI's \
             --profile and the app's preference; off, it costs nothing measurable. Read-only",
        ),
    CommandSpec::new("diagnostics.validation", "Validation", crate::checked!("diagnostics.validation", validation))
        .any_part()
        .icon("bug_report")
        .noundo()
        .contract(&VALIDATION_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::diagnostics::ValidationReply>)
        .params(
            "mode?: each_step | each_feature | off (default: leave it). When the kernel's full check runs on the features computed \
             from now on: after every sweep, boolean and blend (each_step), once on the bodies each feature makes or changes \
             (each_feature, the default; a body it refuses still fails its feature, with the check's reason), or never (off, \
             experimental). Results already there stand until their features are computed again (timeline.compute_all). \
             The app's preference of the same name sets it. prove?: bool (default false: check the bodies now, proving the faces \
             built with Certify Geometry off first, and finding bodies two of whose faces cross: an edge that runs through the \
             inside of a face). Returns {mode, previous, proved?: {bodies, proved, checked, unchecked, not_proved}, crossings?: \
             [{body, edge, face, at}]}",
        ),
    CommandSpec::new("diagnostics.crash_test", "Crash Test", crate::checked!("diagnostics.crash_test", crash_test))
        .any_part()
        .icon("bug_report")
        .noundo()
        .enabled(crash_test_enabled)
        .contract(&CRASH_TEST_CONTRACT)
        .output(output_schema_for::<CrashTestResult>)
        .params(
            "mode: panic | kernel | worker | worker_raw | abort. Checks that crash reports work: panic = an internal error in this \
             command (caught; the design is unchanged), kernel = one inside the geometry kernel (caught), worker / worker_raw = \
             one on a Rayon worker, caught inside / outside the kernel's guard, abort = the app ends at once (reported at the \
             next start). Only when the SOLIDCRAFT_CRASH_TEST environment variable is set",
        ),
];

fn dir(cmd: &str) -> Result<std::path::PathBuf> {
    crash::default_dir().ok_or_else(|| bad(cmd, "no crash folder on this system"))
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    solidcraft_doc::json_layout::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn list(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "diagnostics.crash_reports";
    let d = dir(cmd)?;
    let limit = p.get("limit").and_then(Value::as_u64).map_or(20, |n| n.min(1000)) as usize;
    let mut reports = crash::list(&d);
    reports.truncate(limit);
    reply(cmd, CrashReportList { dir: d.to_string_lossy().into_owned(), reports, param_warnings: Vec::new() })
}

fn read(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "diagnostics.crash_report";
    let id = str_(p, "id").ok_or_else(|| bad(cmd, "`id` is required (see diagnostics.crash_reports)"))?;
    // `crash::read` gives only a report that is a JSON object.
    let report = match crash::read(&dir(cmd)?, id).map_err(|e| bad(cmd, e))? {
        Value::Object(report) => report,
        _ => return Err(bad(cmd, format!("no crash report `{id}`"))),
    };
    reply(cmd, CrashReport { report, param_warnings: Vec::new() })
}

fn clear(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "diagnostics.crash_reports.clear";
    let d = dir(cmd)?;
    reply(cmd, CrashReportsCleared { deleted: crash::clear(&d, str_(p, "id")), param_warnings: Vec::new() })
}

fn crash_test_enabled(_: &Session) -> std::result::Result<(), String> {
    if solidcraft_geom::env::var_os("CRASH_TEST").is_some() { Ok(()) } else { Err("set SOLIDCRAFT_CRASH_TEST to use the crash test".into()) }
}

/// `diagnostics.crash_test`: the one deliberate panic. It proves the crash reports work, and runs
/// only when asked for with SOLIDCRAFT_CRASH_TEST. `mode` picks where the internal error happens
/// ([`CrashTestMode`](crate::schema::diagnostics::CrashTestMode)); every mode but `abort` ends
/// in a caught error.
#[allow(clippy::panic)]
fn crash_test(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "diagnostics.crash_test";
    match str_(p, "mode") {
        Some("panic") => std::panic::panic_any(String::from("crash test: an internal error in a command")),
        Some("kernel") => {
            solidcraft_kernel::crash_test()?;
            Err(EngineError::Other("crash test: the kernel error was not caught".into()))
        }
        Some("worker") => {
            solidcraft_kernel::crash_test_worker_panic("an internal error in the kernel on a worker")?;
            Err(EngineError::Other("crash test: the kernel error was not caught".into()))
        }
        Some("worker_raw") => {
            solidcraft_kernel::crash_test_worker_panic_raw("a worker panic in a command")?;
            Err(EngineError::Other("crash test: the worker panic was not resumed".into()))
        }
        Some("abort") => std::process::abort(),
        _ => Err(bad(cmd, "`mode` must be panic, kernel, worker, worker_raw or abort")),
    }
}

const PROFILE_CONTRACT: crate::schema::TypedContract<crate::schema::diagnostics::ProfileParams> = crate::schema::TypedContract::new();

const VALIDATION_CONTRACT: crate::schema::TypedContract<crate::schema::diagnostics::ValidationParams> = crate::schema::TypedContract::new();

fn validation(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "diagnostics.validation";
    let mode = match p.get("mode") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .and_then(solidcraft_kernel::Validation::parse)
                .ok_or_else(|| bad(cmd, format!("`mode` {}", crate::schema::diagnostics::VALIDATION_MODES)))?,
        ),
    };
    let previous = s.validation();
    if let Some(mode) = mode {
        s.set_validation(mode);
    }
    let (proved, crossings) = match p.get("prove") {
        None | Some(Value::Null | Value::Bool(false)) => (None, None),
        Some(Value::Bool(true)) => (Some(prove_bodies(s, cmd)?), Some(crossing_bodies(s, cmd)?)),
        Some(_) => return Err(bad(cmd, "`prove` must be true or false")),
    };
    let out = crate::schema::diagnostics::ValidationReply { mode: s.validation().into(), previous: previous.into(), proved, crossings };
    solidcraft_doc::json_layout::to_value(out).map_err(|e| EngineError::Other(format!("{cmd}: {e}")))
}

/// Proves the faces every body of the design was built with Certify Geometry off
/// ([`solidcraft_kernel::Body::prove`]), as a check of the bodies asks first.
fn prove_bodies(s: &Session, cmd: &str) -> Result<crate::schema::diagnostics::FacesProved> {
    use solidcraft_kernel::rigor::Certainty;
    let mut out = crate::schema::diagnostics::FacesProved::default();
    for b in &s.model.state().bodies {
        if b.body.unchecked_faces().is_empty() {
            continue;
        }
        let proof = b.body.prove(None).map_err(|e| bad(cmd, format!("{}: {e}", b.name)))?;
        out.bodies += 1;
        out.proved += proof.count(Certainty::Proved);
        out.checked += proof.count(Certainty::Checked);
        let unchecked = proof.count(Certainty::Unchecked);
        out.unchecked += unchecked;
        if unchecked > 0 {
            out.not_proved.push(b.name.clone());
        }
    }
    Ok(out)
}

/// Each body of the design two of whose faces cross ([`solidcraft_kernel::crossing`]: an edge
/// runs through the inside of a face), with the first such edge found. Asked for here, not after
/// every feature: it costs a solve for each edge lying against a face it does not bound.
fn crossing_bodies(s: &Session, cmd: &str) -> Result<Vec<crate::schema::diagnostics::BodyCrossing>> {
    let mut out = Vec::new();
    for b in &s.model.state().bodies {
        if let Some(c) = solidcraft_kernel::crossing(&b.body).map_err(|e| bad(cmd, format!("{}: {e}", b.name)))? {
            out.push(crate::schema::diagnostics::BodyCrossing { body: b.name.clone(), edge: c.edge, face: c.face, at: c.at });
        }
    }
    Ok(out)
}

/// Rows `diagnostics.profile` returns at most.
const MAX_PROFILE_ROWS: u64 = 10_000;

fn profile(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "diagnostics.profile";
    let flag = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    };
    let (enabled, reset) = (flag("enabled")?, flag("reset")?);
    let top = match p.get("top") {
        None | Some(Value::Null) => 20,
        Some(v) => v.as_u64().ok_or_else(|| bad(cmd, "`top` must be a whole number of rows (0: all)"))?.min(MAX_PROFILE_ROWS) as usize,
    };
    let trace = match p.get("trace") {
        None | Some(Value::Null) => None,
        Some(_) => Some(str_(p, "trace").filter(|t| !t.trim().is_empty() && t.len() < 4096).ok_or_else(|| bad(cmd, "`trace` must be a file path"))?),
    };
    let report = solidcraft_profile::report();
    let mut out = crate::schema::diagnostics::ProfileReport::new(&report, top);
    if let Some(path) = trace {
        let mut bytes = Vec::new();
        solidcraft_profile::write_chrome_trace(&mut bytes).map_err(|e| bad(cmd, format!("trace: {e}")))?;
        solidcraft_io::vfs::write(path, &bytes).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        out.trace = Some(path.to_string());
    }
    if reset == Some(true) {
        solidcraft_profile::reset();
    }
    if let Some(on) = enabled {
        solidcraft_profile::set_enabled(on);
        out.enabled = solidcraft_profile::enabled();
    }
    solidcraft_doc::json_layout::to_value(out).map_err(|e| EngineError::Other(format!("{cmd}: {e}")))
}

fn report_issue(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "diagnostics.report_issue";
    let title = str_(p, "title").map(str::trim).unwrap_or_default();
    if title.is_empty() {
        return Err(bad(cmd, "`title` is required: a short title for the problem"));
    }
    if title.chars().count() > 200 {
        return Err(bad(cmd, "`title` is at most 200 characters"));
    }
    if !crate::report_issue::host_attached() {
        return Err(bad(
            cmd,
            "not supported yet: reports are filed from the SolidCraft app; connect to it (solidcraft-cli mcp --connect) instead of a headless session",
        ));
    }
    let id = crate::report_issue::submit(s.uid, p.clone());
    reply(
        cmd,
        ReportIssueReply {
            report: id,
            status: "pending".into(),
            message: Some("SolidCraft is gathering the report; call diagnostics.report_issue_status for where it is.".into()),
            url: None,
            ticket: None,
            dropped: Vec::new(),
            param_warnings: Vec::new(),
        },
    )
}

fn report_issue_status(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "diagnostics.report_issue_status";
    let id = str_(p, "report").ok_or_else(|| bad(cmd, "`report` is required (as diagnostics.report_issue returned it)"))?;
    crate::report_issue::status(id).ok_or_else(|| bad(cmd, format!("no report `{id}` in this session")))
}
