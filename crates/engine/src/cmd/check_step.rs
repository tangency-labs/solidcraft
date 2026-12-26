//! `file.check_step`: reads a STEP file again, on its own, and reports what in it can be checked
//! again. The design is neither read nor changed, and the file is never taken from an earlier
//! read.
//!
//! The rows are what can be said today: the file reads whole, its protocol and edition are known,
//! and the volume, area and centre of its parts match the values the file states for them
//! ([`solidcraft_kernel::StatedChecks`], as an import reports them). What is not checked in any
//! file yet has its row too, so that no result reads as more than was checked.

use serde_json::Value;
use solidcraft_io::IoError;
use solidcraft_kernel::api::record::step::protocol::{Protocol, declared};
use solidcraft_kernel::{ImportIssue, IssueKind, KernelError, StatedChecks, StatedQuantity, StatedReason, StatedScope, StatedStatus, StepImport};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::check_step::{
    CheckStepParams, StepCheckDeviation, StepCheckResult, StepCheckRow, StepCheckRowId, StepCheckStatus, StepCheckValues, StepFileCheck,
};
use crate::schema::insert_step::FileChecks;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CHECK: &str = "file.check_step";
const CONTRACT: TypedContract<CheckStepParams> = TypedContract::new();
/// The most characters of the file's own text a row repeats.
const MAX_SHOWN: usize = 300;
/// What each result says of the read itself.
const SECOND_PROGRAM: &str =
    "Only SolidCraft read the file: an error its reader shares with the program that wrote the file shows only in a second program.";

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CHECK, "Check STEP File", crate::checked!("file.check_step", check))
    .any_part()
    .icon("shield")
    .noundo()
    .doc_only()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<StepFileCheck>)
    .params("path: a .step or .stp file → {path, content_sha256, version, protocol?, edition?, result: can_be_checked_again | incomplete | no_check_values | failed, text, rows: [{id: readable | edition | volume | surface_area | centre | records | assemblies | tolerances | design, status: passed | failed | incomplete | no_check_values | not_checked | not_checked_yet, text, values?: {parts, parts_with_value, matches, differs, not_checked, limit_percent, largest_deviation?: {path?, percent?, deviation, limit}}}], checks?: every value the file states and what came of it, as file.insert_step replies it, warnings}. Reads the file again and changes nothing in the design: whether it reads whole, whether the edition it declares is known, and whether the volume, surface area and centre of each part match the values the file states for them. A file without such values is no_check_values, never a match. Records, assemblies, tolerances and a comparison with the open design are listed as not_checked_yet. A file that is damaged gets a report with result failed; a file that is no STEP file, or that can't be opened, is refused.")];

/// `file.check_step`.
fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CheckStepParams = crate::schema::read(CHECK, p)?;
    let path = request.path.trim().to_owned();
    if path.is_empty() {
        return Err(bad(CHECK, "`path` names the STEP file"));
    }
    let memory = super::file::memory_warning(&path);
    let failed = |e: &dyn std::fmt::Display| EngineError::Other(format!("{path}: {e}"));
    let bytes = solidcraft_io::limits::read(&path, solidcraft_io::limits::Kind::Step).map_err(|e| failed(&e))?;
    if !solidcraft_io::is_step(&bytes) {
        return Err(bad(CHECK, format!("{path}: not a STEP file")));
    }
    let read = match solidcraft_io::read_step_to_check(&bytes) {
        Ok(import) => Ok(import),
        Err(_) if s.stop_token().is_stopped() || solidcraft_doc::progress::cancelled() => return Err(EngineError::Cancelled(CHECK.into())),
        // Not the file's fault: the read stopped, the kernel failed, or this build has none.
        Err(IoError::Kernel(e @ (KernelError::Internal(_) | KernelError::Stopped(_)))) => return Err(e.into()),
        Err(IoError::Kernel(e)) if cfg!(feature = "solidcore") => Err(match e {
            KernelError::Invalid(why) | KernelError::Failed(why) => why.trim_start_matches("STEP import: ").to_owned(),
            e => e.to_string(),
        }),
        Err(e) => return Err(failed(&e)),
    };
    let mut reply = report(read.as_ref().map_err(String::as_str));
    reply.path = path;
    reply.content_sha256 = solidcraft_doc::DesignLink::file_digest(&bytes);
    reply.warnings.splice(0..0, memory);
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The report on what the file read as, or on why it did not.
fn report(read: std::result::Result<&StepImport, &str>) -> StepFileCheck {
    let import = read.ok();
    let declares = import.map(|i| declared(&i.schema.split(", ").map(str::to_owned).collect::<Vec<_>>()));
    let protocol = declares.as_ref().map(|d| d.protocol);
    let stated = import.map(|i| i.report.stated.clone().unwrap_or_default());
    let mut rows = vec![
        match read {
            Ok(import) => readable(import, declares.as_ref().and_then(|d| d.warning.as_deref())),
            Err(why) => row(StepCheckRowId::Readable, StepCheckStatus::Failed, format!("The file could not be read: {}.", shown(why))),
        },
        match &declares {
            Some(d) => edition(d.protocol, d.warning.as_deref()),
            None => row(StepCheckRowId::Edition, StepCheckStatus::NotChecked, "The file could not be read.".into()),
        },
    ];
    rows.extend(MEASURES.iter().map(|m| match &stated {
        Some(stated) => m.row(stated),
        None => row(m.id, StepCheckStatus::NotChecked, "The file could not be read.".into()),
    }));
    rows.extend(not_yet(stated.as_ref()));
    let (result, text) = verdict(&rows);
    StepFileCheck {
        path: String::new(),
        content_sha256: String::new(),
        version: env!("CARGO_PKG_VERSION").into(),
        protocol: protocol.and_then(|p| match p {
            Protocol::Ap203 => Some("AP203".into()),
            Protocol::Ap214 => Some("AP214".into()),
            Protocol::Ap242(_) => Some("AP242".into()),
            Protocol::Unknown => None,
        }),
        edition: protocol.and_then(|p| if let Protocol::Ap242(edition) = p { edition.map(|e| e.number()) } else { None }),
        result,
        text,
        rows,
        checks: stated.as_ref().map(FileChecks::new),
        warnings: import.map(|i| i.warnings.clone()).unwrap_or_default(),
        param_warnings: Vec::new(),
    }
}

fn row(id: StepCheckRowId, status: StepCheckStatus, text: String) -> StepCheckRow {
    StepCheckRow { id, status, text, values: None }
}

/// `text` of the file or the reader, cut to [`MAX_SHOWN`] characters and without the full stop that
/// ends the row's own sentence.
fn shown(text: &str) -> String {
    let text = text.trim().trim_end_matches('.');
    let mut cut: String = text.chars().take(MAX_SHOWN).collect();
    if cut.len() < text.len() {
        cut.push('…');
    }
    cut
}

/// Whether everything the file holds came in. `edition` is the reader's warning about the edition,
/// which has a row of its own.
fn readable(import: &StepImport, edition: Option<&str>) -> StepCheckRow {
    let of = |wanted: fn(&ImportIssue) -> bool| -> Vec<&str> {
        import.report.issues.iter().filter(|i| wanted(i) && edition != Some(i.detail.as_str())).map(|i| i.detail.as_str()).collect()
    };
    let unread = of(|i| matches!(i.kind, IssueKind::NotImported | IssueKind::Refused));
    let mut missing = of(|i| matches!(i.kind, IssueKind::ImportedAsSurfaces | IssueKind::FaceLeftOut | IssueKind::OpenBody));
    let mut doubtful = of(|i| matches!(i.kind, IssueKind::File | IssueKind::UnitAssumed | IssueKind::PositionUnitAssumed));
    // What was not read may be no body: an annotation, say, which the reader does not take.
    let lost = import.report.stated.as_ref().is_some_and(|s| s.parts.missing_bodies > 0);
    if lost { &mut missing } else { &mut doubtful }.splice(0..0, unread);
    let list = |issues: &[&str]| {
        let more = issues.len().saturating_sub(1);
        let first = issues.first().map(|i| shown(i)).unwrap_or_default();
        if more == 0 { format!("{first}.") } else { format!("{first}; and {more} more in `warnings`.") }
    };
    let (status, text) = if !missing.is_empty() {
        (StepCheckStatus::Failed, format!("The file was read, but not everything in it came in whole: {}", list(&missing)))
    } else if !doubtful.is_empty() {
        (StepCheckStatus::Incomplete, format!("The file was read, but not all of it: {}", list(&doubtful)))
    } else {
        (StepCheckStatus::Passed, format!("The file was read again, and {} came in whole.", counted(import.bodies.len(), "body", "bodies")))
    };
    row(StepCheckRowId::Readable, status, text)
}

fn edition(protocol: Protocol, warning: Option<&str>) -> StepCheckRow {
    let (status, text) = match (protocol, warning) {
        (_, Some(warning)) => (StepCheckStatus::Incomplete, format!("Not known: {}.", shown(warning))),
        (Protocol::Ap242(Some(_)), None) => (StepCheckStatus::Passed, format!("The file declares {protocol}.")),
        (Protocol::Ap203 | Protocol::Ap214, None) => {
            (StepCheckStatus::Passed, format!("The file declares {protocol}. SolidCraft does not tell its editions apart."))
        }
        (Protocol::Ap242(None) | Protocol::Unknown, None) => (StepCheckStatus::Incomplete, "The file declares no edition that is known.".into()),
    };
    row(StepCheckRowId::Edition, status, text)
}

/// A figure that is checked for each part.
struct Measure {
    id: StepCheckRowId,
    name: &'static str,
    /// The file's values that count for it.
    quantities: &'static [StatedQuantity],
}

const MEASURES: [Measure; 3] = [
    Measure { id: StepCheckRowId::Volume, name: "volume", quantities: &[StatedQuantity::Volume] },
    Measure {
        id: StepCheckRowId::SurfaceArea,
        name: "surface area",
        quantities: &[StatedQuantity::SurfaceArea, StatedQuantity::OuterSurfaceArea, StatedQuantity::SheetArea],
    },
    Measure { id: StepCheckRowId::Centre, name: "centre", quantities: &[StatedQuantity::Centre, StatedQuantity::SheetCentre] },
];

impl Measure {
    /// The file's parts that can have such a value, and how many of them have one.
    fn parts(&self, stated: &StatedChecks) -> (usize, usize) {
        let parts = stated.parts;
        match self.id {
            StepCheckRowId::Volume => (parts.with_solids, parts.volume),
            StepCheckRowId::SurfaceArea => (parts.all, parts.area),
            _ => (parts.all, parts.centre),
        }
    }

    fn row(&self, stated: &StatedChecks) -> StepCheckRow {
        // An assembly's values are its row's: they are totals over the parts it places.
        let of_parts = |r: &&solidcraft_kernel::StatedCheck| {
            self.quantities.contains(&r.quantity) && !matches!(r.scope, StatedScope::Assembly | StatedScope::Placement)
        };
        let rows: Vec<_> = stated.rows.iter().filter(of_parts).collect();
        let count = |status| rows.iter().filter(|r| r.status == status).fold(0usize, |n, r| n.saturating_add(r.count));
        let (matches, differs, not_checked) = (count(StatedStatus::Matches), count(StatedStatus::Differs), count(StatedStatus::NotChecked));
        let (parts, parts_with_value) = self.parts(stated);
        let limit_percent = 100.0 * stated.limit;
        // The furthest off for its own limit: 0 is no limit to be a fraction of.
        let off = |r: &solidcraft_kernel::StatedCheck| {
            let (deviation, limit) = (r.deviation?, r.limit?);
            let fraction = if deviation == 0.0 { 0.0 } else { deviation / limit };
            Some((fraction, deviation, limit))
        };
        let largest = rows.iter().filter_map(|r| Some((off(r)?, *r))).max_by(|((a, ..), _), ((b, ..), _)| a.total_cmp(b));
        let largest_deviation = largest.map(|((fraction, deviation, limit), r)| StepCheckDeviation {
            path: r.path.clone(),
            percent: Some(fraction * limit_percent).filter(|p| p.is_finite()),
            deviation,
            limit,
        });
        // A part the reader stopped before is no fault of the file.
        let missing = stated.parts.missing_bodies > 0;
        let not_whole = rows.iter().any(|r| match r.reason {
            Some(StatedReason::BodyOpen) => true,
            Some(StatedReason::PartNotImported) => missing,
            _ => false,
        });
        let unknown = stated.rows.iter().any(of_unknown_kind);
        let status = if rows.is_empty() && parts == 0 && stated.parts.all > 0 && stated.parts.loose_bodies == 0 {
            StepCheckStatus::NotChecked
        } else if rows.is_empty() && !unknown {
            StepCheckStatus::NoCheckValues
        } else if differs > 0 || not_whole {
            StepCheckStatus::Failed
        } else if not_checked > 0 || parts_with_value < parts || stated.parts.loose_bodies > 0 || unknown {
            StepCheckStatus::Incomplete
        } else {
            StepCheckStatus::Passed
        };
        let name = self.name;
        let mut text = match status {
            StepCheckStatus::NotChecked => format!("No part of the file is a solid, so there is no {name} to check."),
            StepCheckStatus::NoCheckValues => format!("No check values: the file states no {name} for its parts."),
            _ if rows.is_empty() => format!("No {name} was read for any part."),
            _ => {
                let limit = percent(limit_percent);
                let said = [
                    (matches > 0).then(|| format!("{} within {limit}", counted(matches, "value matches", "values match"))),
                    (differs > 0).then(|| format!("{} by more than {limit}", counted(differs, "value differs", "values differ"))),
                    (not_checked > 0).then(|| format!("{} not checked", counted(not_checked, "value was", "values were"))),
                ];
                let said = said.into_iter().flatten().collect::<Vec<_>>().join(", ");
                format!("The file states the {name} of {parts_with_value} of {}: {said}.", counted(parts, "part", "parts"))
            }
        };
        if let Some(largest) = &largest_deviation {
            let by = largest.percent.map_or_else(|| "from a stated 0".to_owned(), percent);
            let part =
                if largest.path.is_empty() || largest.deviation == 0.0 { String::new() } else { format!(" ({})", shown(&largest.path.join(" / "))) };
            text.push_str(&format!(" The largest deviation is {by}{part}."));
        }
        if not_whole {
            text.push_str(" A part did not come in whole, so its value has nothing to match.");
        }
        if unknown && status != StepCheckStatus::NotChecked {
            text.push_str(&format!(" The file has check values that were not read, and a {name} may be one of them."));
        }
        if stated.parts.loose_bodies > 0 && !rows.is_empty() {
            let loose = counted(stated.parts.loose_bodies, "body is in no part and has", "bodies are in no part and have");
            text.push_str(&format!(" {loose} no value."));
        }
        let values = StepCheckValues { parts, parts_with_value, matches, differs, not_checked, limit_percent, largest_deviation };
        StepCheckRow { id: self.id, status, text, values: Some(values) }
    }
}

/// Whether `r` stands for values of a part that may be of any kind: the reader had no room for them,
/// or found nothing that says what they are.
fn of_unknown_kind(r: &solidcraft_kernel::StatedCheck) -> bool {
    match r.reason {
        Some(StatedReason::TooMany) => true,
        // An entry that leads to no value has no name, and a property without any value its own.
        Some(StatedReason::ValueNotRead) => {
            r.quantity == StatedQuantity::Other
                && !matches!(r.scope, StatedScope::Assembly | StatedScope::Placement)
                && (r.name.is_empty() || r.name.eq_ignore_ascii_case("geometric validation property"))
        }
        _ => false,
    }
}

/// The rows for what SolidCraft does not check in any file yet.
fn not_yet(stated: Option<&StatedChecks>) -> [StepCheckRow; 4] {
    let row = |id, what: &str| row(id, StepCheckStatus::NotCheckedYet, format!("Not checked yet: {what}."));
    let of_assemblies = |r: &&solidcraft_kernel::StatedCheck| {
        matches!(r.scope, StatedScope::Assembly | StatedScope::Placement)
            || matches!(r.quantity, StatedQuantity::ChildCount | StatedQuantity::NotionalCentre)
    };
    let values = stated.map_or(0, |s| s.rows.iter().filter(of_assemblies).fold(0usize, |n, r| n.saturating_add(r.count)));
    let mut assemblies = row(StepCheckRowId::Assemblies, "which parts the file's assemblies place, and where");
    if values > 0 {
        assemblies.text.push_str(&format!(" The file states {} for them.", counted(values, "value", "values")));
    }
    [
        row(StepCheckRowId::Records, "whether every record is valid for the edition"),
        assemblies,
        row(StepCheckRowId::Tolerances, "the file's dimensions and tolerances"),
        row(StepCheckRowId::Design, "how the file compares with the open design"),
    ]
}

/// What the rows add up to. Nothing found wrong is not enough: every row that is checked today has
/// to have passed.
fn verdict(rows: &[StepCheckRow]) -> (StepCheckResult, String) {
    let with = |status: StepCheckStatus| rows.iter().filter(move |r| r.status == status);
    let names = |status| with(status).map(|r| name(r.id)).collect::<Vec<_>>().join(", ");
    let measures = || rows.iter().filter(|r| r.values.is_some());
    let none = measures().any(|r| r.status == StepCheckStatus::NoCheckValues)
        && measures().all(|r| matches!(r.status, StepCheckStatus::NoCheckValues | StepCheckStatus::NotChecked));
    let (result, text) = if with(StepCheckStatus::Failed).next().is_some() {
        (StepCheckResult::Failed, format!("The check failed: {}.", names(StepCheckStatus::Failed)))
    } else if none {
        let text = "No check values: the file states no volume, surface area or centre for its parts, so their shape can't be checked again.";
        (StepCheckResult::NoCheckValues, text.into())
    } else {
        let open = [StepCheckStatus::Incomplete, StepCheckStatus::NoCheckValues, StepCheckStatus::NotChecked];
        let open: Vec<String> = open.map(names).into_iter().filter(|n| !n.is_empty()).collect();
        if open.is_empty() {
            let text =
                "The volume, surface area and centre of every part can be checked again, and match. Different shapes can have the same values.";
            (StepCheckResult::CanBeCheckedAgain, text.into())
        } else {
            (
                StepCheckResult::Incomplete,
                format!("Only some of the file can be checked again. Not checked, or not for every part: {}.", open.join(", ")),
            )
        }
    };
    (result, format!("{text} Not checked yet: {}. {SECOND_PROGRAM}", names(StepCheckStatus::NotCheckedYet)))
}

/// How a sentence names a row.
fn name(id: StepCheckRowId) -> &'static str {
    match id {
        StepCheckRowId::Readable => "reading the file",
        StepCheckRowId::Edition => "edition",
        StepCheckRowId::Volume => "volume",
        StepCheckRowId::SurfaceArea => "surface area",
        StepCheckRowId::Centre => "centre",
        StepCheckRowId::Records => "records",
        StepCheckRowId::Assemblies => "assemblies",
        StepCheckRowId::Tolerances => "tolerances",
        StepCheckRowId::Design => "comparison with the open design",
    }
}

fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A percentage with four decimals at most, and never a deviation as 0 % that is not 0.
fn percent(p: f64) -> String {
    if p > 0.0 && p < 1e-4 {
        return "less than 0.0001 %".into();
    }
    let digits = format!("{p:.4}");
    format!("{} %", digits.trim_end_matches('0').trim_end_matches('.'))
}
