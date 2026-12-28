//! Intended contacts (`assembly.intended_contact.add`, `.remove` and `.list`, #32248): pairs of
//! parts that touch or overlap by design, such as a wire soldered to its pad or a plug seated in
//! its socket, saved in the design with the reason. `inspect.interference` gives such a pair the
//! intent `intended: declared (reason)`, and `inspect.clearance` lists it under `intended`
//! instead of `overlaps` or `near` ([`super::interference::Declared`]). A side is a body by its
//! world name or an occurrence by id; a side the design no longer has matches nothing, and the
//! list says so.

use serde_json::Value;
use solidcraft_doc::motion::{ContactSide, IntendedContact};

use super::CommandSpec;
use super::interference::side_of;
use crate::params::bad;
use crate::schema::intended_contacts::{
    ContactSideInfo, IntendedContactAddParams, IntendedContactInfo, IntendedContactListParams, IntendedContactRemoveParams, IntendedContactRemoved,
    IntendedContactSaved, IntendedContacts, MAX_REASON,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

/// Most pairs a design saves.
const MAX_CONTACTS: usize = 10_000;

const ADD_CONTRACT: TypedContract<IntendedContactAddParams> = TypedContract::new();
const REMOVE_CONTRACT: TypedContract<IntendedContactRemoveParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<IntendedContactListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("assembly.intended_contact.add", "Mark Contact Intended", crate::checked!("assembly.intended_contact.add", add))
        .icon("interference")
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<IntendedContactSaved>)
        .params(
            "a, b: a body's name, or an occurrence's id or name (every body under it); reason: why the two are meant to touch or overlap (not blank, at most 500 characters) \
             → contact {a, b: {body? | occurrence?, name, found}, reason}, replaced (the pair was saved already and took the new reason), count. \
             Saved in the design: inspect.interference then gives the pair the intent \"intended: declared (reason)\" and inspect.clearance lists it under `intended`, apart from the clashes to fix. One undo step",
        ),
    CommandSpec::new("assembly.intended_contact.remove", "Remove Intended Contact", crate::checked!("assembly.intended_contact.remove", remove))
        .icon("delete")
        .contract(&REMOVE_CONTRACT)
        .output(output_schema_for::<IntendedContactRemoved>)
        .params("a, b: the pair as saved, in either order: a body by the name saved, an occurrence by its id or its name (each side is read first as add reads it, a body's name before an occurrence's; a side the design no longer has is named by what was saved, so a broken contact can be removed) → removed {a, b, reason}, count. One undo step"),
    CommandSpec::new("assembly.intended_contact.list", "List Intended Contacts", crate::checked!("assembly.intended_contact.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<IntendedContacts>)
        .params("→ contacts: [{a, b: {body? | occurrence?, name, found}, reason}] in the order saved; a side whose body or occurrence the design no longer has is found: false and matches nothing"),
];

/// The two sides `a` and `b` of a call.
pub(super) fn sides(s: &Session, p: &Value, cmd: &str) -> Result<(ContactSide, ContactSide)> {
    let st = s.world_state()?;
    let side = |k: &str| -> Result<ContactSide> {
        let v =
            p.get(k).filter(|v| !v.is_null()).ok_or_else(|| bad(cmd, format!("`{k}` is required: a body's name, or an occurrence's id or name")))?;
        side_of(s, &st, v, k, cmd)
    };
    let (a, b) = (side("a")?, side("b")?);
    if a == b {
        return Err(bad(cmd, "`a` and `b` are the same part"));
    }
    Ok((a, b))
}

/// A side as the design shows it now.
pub(super) fn side_info(s: &Session, st: &solidcraft_doc::ModelState, side: &ContactSide) -> ContactSideInfo {
    match side {
        ContactSide::Body(name) => ContactSideInfo { body: Some(name.clone()), occurrence: None, name: name.clone(), found: st.body(name).is_some() },
        // Its body is gone, and the name now belongs to another body: matches nothing.
        ContactSide::GoneBody(name) => ContactSideInfo { body: Some(name.clone()), occurrence: None, name: name.clone(), found: false },
        ContactSide::Occurrence(id) => {
            let occurrence = s.doc.occurrences.iter().find(|o| o.id == *id);
            ContactSideInfo {
                body: None,
                occurrence: Some(*id),
                name: occurrence.map(|o| o.name.clone()).unwrap_or_default(),
                found: occurrence.is_some(),
            }
        }
    }
}

fn info(s: &Session, st: &solidcraft_doc::ModelState, c: &IntendedContact) -> IntendedContactInfo {
    IntendedContactInfo { a: side_info(s, st, &c.a), b: side_info(s, st, &c.b), reason: c.reason.clone() }
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    solidcraft_doc::json_layout::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.intended_contact.add";
    super::clash_review::follow_names(s)?;
    let (a, b) = sides(s, p, cmd)?;
    let reason = p
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .ok_or_else(|| bad(cmd, "`reason` is required: why the two are meant to meet"))?;
    if reason.chars().count() > MAX_REASON {
        return Err(bad(cmd, format!("`reason` is longer than {MAX_REASON} characters")));
    }
    let contact = IntendedContact { a, b, reason: reason.to_string() };
    let saved = &s.doc.assembly.intended_contacts;
    let at = saved.iter().position(|c| c.is_pair(&contact.a, &contact.b));
    if at.is_none() && saved.len() >= MAX_CONTACTS {
        return Err(bad(cmd, format!("a design saves at most {MAX_CONTACTS} intended contacts")));
    }
    let st = s.world_state()?;
    let shown = info(s, &st, &contact);
    // The pair is accepted, so it is no longer to be fixed or open (#39281).
    let review = &s.doc.assembly.clash_review;
    let (kept, undone) = (!review.is_empty(), review.decisions.iter().any(|d| d.is_pair(&contact.a, &contact.b)));
    let (a, b) = (contact.a.clone(), contact.b.clone());
    let assembly = &mut s.doc_mut().assembly;
    if undone {
        assembly.clash_review.decisions.retain(|d| !d.is_pair(&a, &b));
    }
    let list = &mut assembly.intended_contacts;
    match at.and_then(|i| list.get_mut(i)) {
        Some(old) => old.reason = contact.reason,
        None => list.push(contact),
    }
    let count = list.len();
    // A design that keeps its clash reviews notes how the pair clashed when it was accepted.
    if kept {
        super::clash_review::note_values(s, &a, &b, None, cmd)?;
    }
    reply(cmd, IntendedContactSaved { contact: shown, replaced: at.is_some(), count, param_warnings: Vec::new() })
}

/// Whether `v`, as `remove` is given a side, names the saved `side`: a body by the name saved, an
/// occurrence by the id saved or by anything that names it now, as `add` takes it. A side the design no
/// longer has is still named by what was saved, so a broken contact can be removed.
fn names_side(s: &Session, v: &Value, side: &ContactSide) -> bool {
    match side {
        ContactSide::Body(name) | ContactSide::GoneBody(name) => v.as_str() == Some(name.as_str()),
        // The id saved, or anything that names that occurrence now (as `add` takes it).
        ContactSide::Occurrence(id) => {
            v.as_u64() == Some(*id)
                || v.as_str().and_then(|text| text.parse::<u64>().ok()) == Some(*id)
                || super::joints::occurrence_id(s, Some(v), "assembly.intended_contact.remove").is_ok_and(|found| found == *id)
        }
    }
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.intended_contact.remove";
    let side = |k: &str| {
        p.get(k)
            .filter(|v| !v.is_null())
            .ok_or_else(|| bad(cmd, format!("`{k}` is required: a side as saved (a body's name, or an occurrence's id or name)")))
    };
    let (a, b) = (side("a")?, side("b")?);
    let st = s.world_state()?;
    let at = saved_pair(s, &st, [a, b], cmd, s.doc.assembly.intended_contacts.iter().map(|c| (&c.a, &c.b)))
        .ok_or_else(|| bad(cmd, "that pair is not saved as an intended contact (assembly.intended_contact.list lists them)"))?;
    let list = &mut s.doc_mut().assembly.intended_contacts;
    let removed = list.remove(at);
    let count = list.len();
    let removed = info(s, &st, &removed);
    reply(cmd, IntendedContactRemoved { removed, count, param_warnings: Vec::new() })
}

/// Where in `saved` the pair is that `a` and `b`, as `remove` is given them, name.
pub(super) fn saved_pair<'x>(
    s: &Session,
    st: &solidcraft_doc::ModelState,
    [a, b]: [&Value; 2],
    cmd: &str,
    saved: impl Iterator<Item = (&'x ContactSide, &'x ContactSide)> + Clone,
) -> Option<usize> {
    // First each side as `add` takes it (a live body's name before an occurrence's), so removing
    // what was added takes that contact and not another the same text could name; a side the
    // design no longer has is matched by what was saved. Then, if that finds nothing, every
    // side by what was saved.
    let (live_a, live_b) = (side_of(s, st, a, "a", cmd).ok(), side_of(s, st, b, "b", cmd).ok());
    let names = |v: &Value, live: &Option<ContactSide>, side: &ContactSide| match live {
        Some(x) => x == side,
        None => names_side(s, v, side),
    };
    saved
        .clone()
        .position(|(x, y)| (names(a, &live_a, x) && names(b, &live_b, y)) || (names(a, &live_a, y) && names(b, &live_b, x)))
        .or_else(|| saved.clone().position(|(x, y)| (names_side(s, a, x) && names_side(s, b, y)) || (names_side(s, a, y) && names_side(s, b, x))))
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let st = s.world_state()?;
    let contacts = s.doc.assembly.intended_contacts.iter().map(|c| info(s, &st, c)).collect();
    reply("assembly.intended_contact.list", IntendedContacts { contacts, param_warnings: Vec::new() })
}
