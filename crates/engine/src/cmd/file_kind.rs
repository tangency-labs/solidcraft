//! File kinds (#22732): a design that is a part or an assembly holds only what its kind may hold
//! (`solidcraft_doc::file_kind`).
//!
//! Two checks keep it so:
//! - [`refusal`] greys out, with the reason as the tooltip, the commands whose job is to add what
//!   the kind may not hold (Insert Component in a part, Extrude in an assembly). It is a list,
//!   so the ribbon, menus and `find_commands` can say so before anything runs.
//! - [`refuse_breach`] runs after every undoable command and refuses one that left the design
//!   holding something new its kind may not, whatever the command was (a paste, a plugin, a
//!   script). The refused command leaves the design as it was.

use std::sync::RwLock;

use serde_json::Value;
use solidcraft_doc::Document;
use solidcraft_doc::file_kind::{FileKind, KindBreach, KindTags};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::file_kind::{DocumentKindParams, DocumentKindResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const KIND_CONTRACT: TypedContract<DocumentKindParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("document.kind", "Design Kind", crate::checked!("document.kind", document_kind))
    .icon("settings")
    .contract(&KIND_CONTRACT)
    .output(output_schema_for::<DocumentKindResult>)
    .params("kind: part|assembly|drawing|hybrid (a part holds no components; an assembly makes no bodies of its own; a drawing holds only linked designs (Insert Design), their placements and its drawings; a hybrid design holds anything) → kind, file_stem")];

/// The id of a design without a kind.
const HYBRID: &str = "hybrid";

/// Why a part refuses the commands that add components, placements or joints.
const PART_REFUSES: &str = "Parts can't hold components. Make an assembly for this.";
/// Why an assembly refuses the commands that make bodies.
const ASSEMBLY_REFUSES: &str = "Assemblies can't make bodies. Make a part and insert it.";
/// Why a drawing refuses the commands that add a model of its own.
const DRAWING_REFUSES: &str = "Drawings hold only linked parts. Insert a saved design instead.";

/// Commands that add a component that is not a linked design: greyed out in a drawing, which
/// holds linked designs only (Insert Design).
const ADD_OWN_COMPONENTS: &[&str] = &[
    "component.create",
    "component.extract",
    "component.from_bodies",
    "component.paste_new",
    "file.insert_gerber",
    "file.insert_mesh",
    "file.insert_step",
    "gear.insert",
    "parts.fastener",
    "parts.insert",
];

/// Commands whose job is to add a component, a placement or a joint: greyed out in a part.
const ADD_COMPONENTS: &[&str] = &[
    "assembly.constraint.create",
    "component.create",
    "component.extract",
    "component.from_bodies",
    "component.insert_design",
    "component.paste_from_design",
    "component.paste_new",
    "component.replace_with_link",
    "contact.create",
    "explode.create",
    "file.insert_gerber",
    "file.insert_mesh",
    "file.insert_step",
    "gear.insert",
    "joint.as_built",
    "joint.cam",
    "joint.create",
    "joint.gear",
    "joint.motion_link",
    "joint.rack_pinion",
    "joint.rigid_group",
    "joint.screw",
    "motion.study",
    "occurrence.copy",
    "parts.fastener",
    "parts.insert",
];

/// Commands whose job is to make or change a body: greyed out in an assembly, unless a part it
/// holds is the active component. A command id ending in `.` stands for every command it starts.
const MAKE_BODIES: &[&str] = &[
    "form.pipe",
    "form.prototype.create",
    "form.surface",
    "frame.cope",
    "frame.end_cap",
    "frame.end_plate",
    "frame.gusset",
    "frame.member",
    "frame.multi_trim",
    "frame.plate",
    "frame.trim",
    "mesh.convert",
    "mesh.reduce",
    "plastic.boss",
    "plastic.lip",
    "plastic.rest",
    "plastic.snap_fit",
    "sheet.bead",
    "sheet.convert",
    "sheet.corner_join",
    "sheet.flange",
    "sheet.fold",
    "sheet.hem",
    "sheet.jog",
    "sheet.path_flange",
    "sheet.perforate",
    "sheet.recognize",
    "sheet.refold",
    "sheet.tab",
    "sheet.unfold",
    "solid.",
    "surface.",
];

/// Commands of [`MAKE_BODIES`]' prefixes that only read: never greyed out.
const READ_ONLY: &[&str] = &["surface.midsurface_analyze"];

fn listed(list: &[&str], id: &str) -> bool {
    list.iter().any(|entry| if entry.ends_with('.') { id.starts_with(entry) } else { *entry == id })
}

/// Why this design's kind refuses `spec`, as the greyed-out command's tooltip says it: none for a
/// hybrid design, or for a command the kind allows.
pub(crate) fn refusal(s: &Session, spec: &CommandSpec) -> Option<&'static str> {
    match s.doc.kind? {
        FileKind::Part => listed(ADD_COMPONENTS, spec.id).then_some(PART_REFUSES),
        FileKind::Assembly => {
            let makes = listed(MAKE_BODIES, spec.id) && !READ_ONLY.contains(&spec.id);
            (makes && !s.doc.is_part_component(s.active_component)).then_some(ASSEMBLY_REFUSES)
        }
        FileKind::Drawing => {
            let models = listed(ADD_OWN_COMPONENTS, spec.id) || (listed(MAKE_BODIES, spec.id) && !READ_ONLY.contains(&spec.id));
            models.then_some(DRAWING_REFUSES)
        }
    }
}

/// Refuse a change that leaves the design holding something new its kind may not, naming it. What
/// the design held before (a damaged file, or one a newer SolidCraft wrote) is left as it is, so
/// such a design can still be edited and cleaned up.
pub(crate) fn refuse_breach(before: &Document, after: &Document) -> Result<()> {
    if after.kind.is_none() {
        return Ok(());
    }
    let held = after.kind_breaches();
    let was = if before.kind == after.kind { before.kind_breaches() } else { Vec::new() };
    match held.iter().find(|breach| !was.contains(breach)) {
        Some(breach) => Err(EngineError::Other(breach_message(after, breach))),
        None => Ok(()),
    }
}

fn breach_message(doc: &Document, breach: &KindBreach) -> String {
    let name = doc.kind_breach_name(breach);
    if doc.kind == Some(FileKind::Drawing) {
        return match breach {
            KindBreach::Component(_) => format!("{DRAWING_REFUSES} (`{name}` is not linked)"),
            KindBreach::Feature(_) => format!("{DRAWING_REFUSES} (`{name}` makes a body)"),
        };
    }
    match breach {
        KindBreach::Component(_) => format!("{PART_REFUSES} (`{name}` is a component)"),
        KindBreach::Feature(_) => format!("{ASSEMBLY_REFUSES} (`{name}` makes a body)"),
    }
}

/// The kind's id, `hybrid` for none.
fn kind_id(kind: Option<FileKind>) -> &'static str {
    kind.map_or(HYBRID, FileKind::id)
}

/// The kind an id names, `hybrid` naming none; the message a bad id is refused with.
pub(crate) fn parse_kind(cmd: &str, id: &str) -> Result<Option<FileKind>> {
    if id.trim().eq_ignore_ascii_case(HYBRID) {
        return Ok(None);
    }
    FileKind::parse(id).map(Some).ok_or_else(|| bad(cmd, format!("kind must be part, assembly, drawing or hybrid, not `{id}`")))
}

fn document_kind(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "document.kind";
    let id = p.get("kind").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`kind` must be part, assembly, drawing or hybrid"))?;
    let kind = parse_kind(cmd, id)?;
    if s.doc.kind != kind {
        let mut probe = (*s.doc).clone();
        probe.kind = kind;
        if let Some(breach) = probe.kind_breaches().first() {
            let name = probe.kind_breach_name(breach);
            let what = match breach {
                KindBreach::Component(_) if kind == Some(FileKind::Drawing) => format!("`{name}` is not a linked design"),
                KindBreach::Component(_) => format!("it holds the component `{name}`"),
                KindBreach::Feature(_) => format!("`{name}` makes a body"),
            };
            // The call is right; the design is what can't be that kind: said plainly, not as a
            // parameter mistake.
            return Err(EngineError::Other(format!("This design can't be {}: {what}.", article(kind))));
        }
        s.doc_mut().kind = kind;
    }
    let reply = DocumentKindResult { kind: kind_id(kind).to_string(), file_stem: file_stem(&s.doc), param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn article(kind: Option<FileKind>) -> &'static str {
    match kind {
        Some(FileKind::Part) => "a part",
        Some(FileKind::Assembly) => "an assembly",
        Some(FileKind::Drawing) => "a drawing",
        None => "a hybrid design",
    }
}

/// The tags file names get: the defaults until the host sets its own ([`set_kind_tags`]).
static KIND_TAGS: RwLock<Option<KindTags>> = RwLock::new(None);

/// The tag each kind's file names get.
pub fn kind_tags() -> KindTags {
    KIND_TAGS.read().ok().and_then(|tags| tags.clone()).unwrap_or_default()
}

/// Set the tag each kind's file names get (the app's settings). Refused, naming the problem, when
/// a tag can't be in a file name or two kinds have the same tag in the same place.
pub fn set_kind_tags(tags: KindTags) -> std::result::Result<(), String> {
    if let Some(problem) = kind_tags_problem(&tags) {
        return Err(problem);
    }
    let mut kept = KIND_TAGS.write().map_err(|_| "the tags could not be set".to_string())?;
    *kept = Some(tags);
    Ok(())
}

/// Why [`set_kind_tags`] would refuse these tags, naming the kind: a tag that can't be in a file
/// name, or the same tag in the same place for two kinds. None when they can be used.
pub fn kind_tags_problem(tags: &KindTags) -> Option<String> {
    for kind in FileKind::ALL {
        if let Some(problem) = tags.get(kind).problem() {
            return Some(format!("{}: {problem}", kind.id()));
        }
    }
    // Two kinds with one tag in one place would make one file name read as either kind.
    let all = FileKind::ALL;
    all.iter().enumerate().flat_map(|(i, a)| all.iter().skip(i + 1).map(move |b| (*a, *b))).find_map(|(a, b)| {
        let (x, y) = (tags.get(a), tags.get(b));
        (x.position == y.position && x.text.eq_ignore_ascii_case(&y.text)).then(|| format!("{} and {} can't have the same tag", a.id(), b.id()))
    })
}

/// The file name, without folder or extension, the design's kind gives it.
pub(crate) fn file_stem(doc: &Document) -> String {
    kind_tags().file_stem(doc.kind, &doc.name)
}

/// The design's name in a file stem it is saved as: the stem without its kind's tag.
pub(crate) fn name_in_stem(kind: Option<FileKind>, stem: &str) -> String {
    kind_tags().name_in(kind, stem).to_string()
}

#[cfg(test)]
#[path = "file_kind_tests.rs"]
mod tests;
