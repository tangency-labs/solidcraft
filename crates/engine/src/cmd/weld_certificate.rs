//! `weld.library.certificate.*` (#24180 W72): welder certificates in the user's own weld library
//! ([`super::weld_library`]), and the welds compared with them. They are data about people: they never
//! go into a design, and into a shared file only when asked for. Whose they are is told to the app's own
//! Assistant alone, never to an outside program. No refusal repeats what was given
//! ([`crate::private_data`]). An expired certificate is told and blocks nothing.
use super::CommandSpec;
use super::weld_cover::{Known, in_design_unit, known};
use super::weld_library::{Library, change, opened, put};
use super::weld_procedure::{record, reply};
use crate::params::bad;
use crate::private_data;
use crate::schema::weld_certificate::{
    WeldAgainstCertificates, WelderCertificateCheckParams, WelderCertificateChecked, WelderCertificateDeleteParams, WelderCertificateFit,
    WelderCertificateListParams, WelderCertificateRow, WelderCertificateSetParams, WelderCertificates, WelderCertificatesHeld,
};
use crate::schema::{TypedContract, output_schema_for, read};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::weld::WeldSettings;
use solidcraft_doc::weld_certificate::{WelderCertificate, day_valid};
use solidcraft_doc::weld_cover::{Fit, Part, Point, worst};

const SET: TypedContract<WelderCertificateSetParams> = TypedContract::new();
const DELETE: TypedContract<WelderCertificateDeleteParams> = TypedContract::new();
const LIST: TypedContract<WelderCertificateListParams> = TypedContract::new();
const CHECK: TypedContract<WelderCertificateCheckParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.library.certificate.set", "Enter Welder Certificate", crate::checked!("weld.library.certificate.set", set))
        .icon("weld")
        .noundo()
        .doc_only()
        .contract(&SET)
        .output(output_schema_for::<WelderCertificatesHeld>)
        .params(concat!(
            "certificate: {welder_id, certificate_no, name?, standard?, code?, cover?: as weld.procedure.set's, progression?, backing?, ",
            "filler_group?, multiple_electrodes?: bool, valid_until?: YYYY-MM-DD, note?} → certificates: how many your library holds. In ",
            "place of the one of its welder and number; kept in your profile, never in a design"
        )),
    CommandSpec::new("weld.library.certificate.delete", "Delete Welder Certificate", crate::checked!("weld.library.certificate.delete", delete))
        .icon("delete")
        .noundo()
        .doc_only()
        .contract(&DELETE)
        .output(output_schema_for::<WelderCertificatesHeld>)
        .params("welder_id, certificate_no → certificates: how many are left"),
    CommandSpec::new("weld.library.certificate.list", "List Welder Certificates", crate::checked!("weld.library.certificate.list", list))
        .icon("weld")
        .noundo()
        .doc_only()
        .read_only()
        .contract(&LIST)
        .output(output_schema_for::<WelderCertificates>)
        .params(concat!(
            "names?: true gives the app's own Assistant the welders' names and the notes too, which are data about people → ",
            "certificates: [{row, cover, valid_until?, certificate?}]: your own, kept in your profile, none until you enter one; ",
            "certificate, all it says, for the Assistant alone; names_left_out?: how many have a name or a note that is not given ",
            "here; personal_details_left_out?: true for an outside program, which is never told whose they are"
        )),
    CommandSpec::new("weld.library.certificate.check", "Check Against Welder Certificates", crate::checked!("weld.library.certificate.check", check))
        .icon("weld")
        .noundo()
        .read_only()
        .contract(&CHECK)
        .output(output_schema_for::<WelderCertificateChecked>)
        .params(concat!(
            "ids?: welds (left out: all); on?: YYYY-MM-DD (default: today, UTC) → on, welds: [{id, name, certificates: [{row, ",
            "welder_id?, certificate_no?, valid_until?, expired, fit: fits|not_checked|outside, points: [{on, fit, found}]}]}], the valid ",
            "ones that fit first; row: as weld.library.certificate.list has it; whose they are for the app's own Assistant alone, else ",
            "personal_details_left_out: true. Against the ranges as they were typed; nothing is changed and nothing is blocked"
        )),
];

/// Whether both are the certificate of one welder and number.
pub(super) fn same_certificate(a: &WelderCertificate, b: &WelderCertificate) -> bool {
    a.welder_id == b.welder_id && a.certificate_no == b.certificate_no
}

fn held(certificates: usize) -> WelderCertificatesHeld {
    WelderCertificatesHeld { certificates, param_warnings: Vec::new() }
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.certificate.set";
    let params: WelderCertificateSetParams = read(CMD, p)?;
    let certificate: WelderCertificate = record(CMD, &params.certificate)?;
    certificate.validate().map_err(|why| bad(CMD, why))?;
    let count = change(s, |library| {
        put(&mut library.certificates, certificate, same_certificate);
        Ok(library.certificates.len())
    })?;
    reply(CMD, &held(count))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.certificate.delete";
    let WelderCertificateDeleteParams { welder_id, certificate_no } = read(CMD, p)?;
    let remove = |library: &mut Library| -> Result<usize> {
        let at = library.certificates.iter().position(|own| own.welder_id == welder_id && own.certificate_no == certificate_no);
        let none = || bad(CMD, "your weld library has no certificate of that number for that welder");
        library.certificates.remove(at.ok_or_else(none)?);
        Ok(library.certificates.len())
    };
    // looked for first: a refusal leaves no folder and no lock file behind
    remove(&mut opened(s)?)?;
    let count = change(s, remove)?;
    reply(CMD, &held(count))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.certificate.list";
    let WelderCertificateListParams { names } = read(CMD, p)?;
    let told = private_data::told();
    let mut left_out = 0;
    let row = |(at, mut own): (usize, WelderCertificate)| {
        if !names {
            let (name, note) = (own.name.take(), own.note.take());
            left_out += usize::from(name.is_some() || note.is_some());
        }
        WelderCertificateRow { row: at + 1, cover: own.cover.clone(), valid_until: own.valid_until.clone(), certificate: told.then_some(own) }
    };
    let certificates: Vec<_> = opened(s)?.certificates.into_iter().enumerate().map(row).collect();
    let names_left_out = Some(left_out).filter(|count| told && *count > 0);
    let personal_details_left_out = untold(&certificates);
    reply(CMD, &WelderCertificates { certificates, personal_details_left_out, names_left_out, param_warnings: Vec::new() })
}

/// What an answer about `certificates` says to one who is not told whose they are.
fn untold<T>(certificates: &[T]) -> Option<bool> {
    (!private_data::told() && !certificates.is_empty()).then_some(true)
}

/// Today in UTC, as [`day_valid`] reads a day.
pub(super) fn today() -> String {
    let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |since| since.as_secs());
    let (year, month, day, ..) = solidcraft_io::civil(secs);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `certificates` against `weld`, which joins `parts`, on the day `on`: whether each has expired, how the
/// weld stands to it and at which points, the valid ones that fit first.
pub(super) fn compared(
    certificates: &[WelderCertificate],
    weld: &WeldSettings,
    parts: &[Part],
    on: &str,
) -> Vec<(bool, Fit, WelderCertificate, Vec<Point>)> {
    let compare = |own: &WelderCertificate| {
        let points = own.compare(weld, parts);
        (own.expired(on), worst(&points), own.clone(), points)
    };
    let mut compared: Vec<_> = certificates.iter().map(compare).collect();
    compared.sort_by_key(|(expired, fit, ..)| (*expired, *fit));
    compared
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.certificate.check";
    let params: WelderCertificateCheckParams = read(CMD, p)?;
    let on = params.on.unwrap_or_else(today);
    if !day_valid(&on) {
        return Err(bad(CMD, "`on` must be a day as YYYY-MM-DD"));
    }
    let certificates = opened(s)?.certificates;
    let (told, personal_details_left_out) = (private_data::told(), untold(&certificates));
    let against = |weld: Known| {
        let entries = compared(&certificates, &weld.settings, &weld.parts, &on).into_iter().map(|(expired, fit, own, points)| WelderCertificateFit {
            row: 1 + certificates.iter().position(|one| same_certificate(one, &own)).unwrap_or_default(),
            welder_id: told.then_some(own.welder_id),
            certificate_no: told.then_some(own.certificate_no),
            valid_until: own.valid_until,
            expired,
            fit: fit.into(),
            points: in_design_unit(&s.doc, points).into_iter().map(Into::into).collect(),
        });
        WeldAgainstCertificates { id: weld.id, name: weld.name, certificates: entries.collect() }
    };
    let welds = known(s, CMD, params.ids, certificates.len())?.into_iter().map(against).collect();
    reply(CMD, &WelderCertificateChecked { on, welds, personal_details_left_out, param_warnings: Vec::new() })
}
