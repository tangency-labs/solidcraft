//! Bringing saved references up to date when a change to how names are numbered makes the names
//! an older build saved mean other edges or face pieces (`format/pending/exact-piece-numbers.rs`,
//! `format/pending/pole-edge-numbers.rs`).
//!
//! A design does not always say which build numbered a reference: a design saved on solidcore and
//! saved again by a build on scx holds names of both. So a step gives every numbering the design
//! may hold ([`Numbering`]), and each reference is read by all of them, once, where it stands: on
//! its owner's body (every body when it names none), in the model just before its feature, or in
//! the finished model for a joint, a drawing dimension and the rest of the design. Then:
//! - A name that means one thing takes that thing's name today.
//! - One that could mean several, or a pole, is decided by the point saved with it, when exactly
//!   one of them is there. Otherwise it is marked [`Marked::Renumbered`]: it finds nothing, so it
//!   can never come to mean another edge later, and the design says as it opens that it must be
//!   picked again. It is never guessed.
//! - A name no numbering has is found by its faces and its point as a lookup finds it. Its number
//!   says there were several like it, so the only one left is the one meant only if the point is on
//!   it and, for an edge, a lookup of the saved name takes it there: a piece of an edge that is
//!   whole again is not widened to it. Without a point, or with one elsewhere, the name is marked the same.
//! - A round's or chamfer's edge that solidcore cut in pieces at a wall's seam, and scx has whole,
//!   is that whole edge ([`whole_now`]): the blend ran on along its tangent chain, over all of it.
//!   Only where the model the release saved with the design had that piece ([`crate::saved_pieces`]).
//!   One whose radius varies along the edge is so only where its picks are all of the edge's pieces
//!   ([`whole_law`]).
//! - When what a name is on cannot be read (a feature before it fails, its body is not there, a
//!   distance cannot be measured) and nothing else decides, it is marked [`Marked::Waiting`] with
//!   the numberings it may have: it finds nothing until then, and every time the design opens it
//!   is looked for again ([`look_again`]).
//! - A name that tells a face by its place alone (`F2:face:4`), in a design last saved on
//!   solidcore, is decided by the point saved with it ([`under_point`], decision 156): solidcore
//!   made some features' faces in another order, and a coil's walls in more pieces ([`Places`]).
//!   So is a numbered piece of a round that is whole here ([`piece_of_a_blend`]), where the feature
//!   only asks where the face lies ([`crate::FeatureKind::asks_where_a_face_lies`]).
//!
//! Only fields that hold references are read ([`visit`]), so a label spelled like a name stays. A
//! drawing's are rewritten where they stand ([`Drawing::each_reference_mut`]), so nothing a newer build
//! saved in it is lost.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Map, Value};
use solidcraft_geom::prelude::*;
use solidcraft_values::Vec3;

use crate::design_text::DesignText;
use crate::drawing::Drawing;
use crate::name_lookup::{LEGACY_MARK, Marked, legacy_name, pick_reach, shares_cap_name, split_top_level_bars};
use crate::naming::{Former, Numbering, edge_names, face_names, names_identity, strip_edge_piece, strip_piece};
use crate::persistent_name::{Base, EdgeName, FaceName, Qualifier, Role, Rounds, Suffix};
use crate::piece_names::strip_edge_number;
use crate::{Document, Model, ModelBody, ModelState};

/// What the format steps of one read of a design share beside its JSON.
#[derive(Default)]
struct Reading {
    /// The design's drawings, records of a family of their own.
    drawings: Vec<Drawing>,
    /// What to say of references that must be picked again.
    warnings: Vec<String>,
    /// [`Document::regions_to_check`] of the design.
    regions_to_check: crate::RegionsToCheck,
    /// A step has already brought every reference to today's numbers.
    followed: bool,
    /// The format number the design was saved with.
    version: u32,
    /// The changes of a format still pending that the design was saved with.
    applied: Option<Vec<String>>,
}

thread_local! {
    static READING: RefCell<Reading> = RefCell::default();
    /// Whether the references of what is being read stay as they are ([`keeping_references`]).
    static KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `upgrade` with `drawings` in reach of its steps, which rewrite the references they hold in
/// the same step as the design's own. Gives the drawings back, and what to say of references to
/// pick again.
pub(crate) fn with_drawings<T>(drawings: Vec<Drawing>, upgrade: impl FnOnce() -> crate::Result<T>) -> crate::Result<(T, Vec<Drawing>, ToSay)> {
    READING.with(|r| *r.borrow_mut() = Reading { drawings, ..Reading::default() });
    let done = upgrade();
    let reading = READING.with(RefCell::take);
    done.map(|done| (done, reading.drawings, ToSay { warnings: reading.warnings, regions_to_check: reading.regions_to_check }))
}

/// What the steps of an upgrade leave to say about the design.
#[derive(Default)]
pub(crate) struct ToSay {
    /// Of references that must be picked again.
    pub(crate) warnings: Vec<String>,
    /// See [`Document::regions_to_check`].
    pub(crate) regions_to_check: crate::RegionsToCheck,
}

impl ToSay {
    pub(crate) fn say(self, d: &mut Document) {
        d.load_warnings.extend(self.warnings);
        d.regions_to_check = self.regions_to_check;
    }
}

/// Notes that `feature` of the design being read picks the regions at the places `at` of `sketch`
/// for want of knowing better ([`Document::regions_to_check`]). Said again, it is the same note:
/// a step may follow the picks of one design twice ([`crate::format::typed_for_upgrade`]).
pub(crate) fn check_regions(feature: u64, sketch: u64, at: impl IntoIterator<Item = usize>) {
    READING.with(|r| r.borrow_mut().regions_to_check.entry(feature).or_default().regions.extend(at.into_iter().map(|place| (sketch, place))));
}

/// Notes that `feature` of the design being read makes its bodies in another order than when it was
/// saved ([`crate::Document::regions_to_check`]), and with `unsure` that which had which name is to
/// be checked.
pub(crate) fn check_bodies(feature: u64, unsure: bool) {
    READING.with(|r| {
        let mut r = r.borrow_mut();
        let check = r.regions_to_check.entry(feature).or_default();
        check.names = true;
        check.bodies |= unsure;
    });
}

/// Says that the design being read was saved with format number `version` and the pending changes `applied`.
pub(crate) fn saved_in(version: u32, applied: Option<&[String]>) {
    READING.with(|r| {
        let mut r = r.borrow_mut();
        r.version = version;
        r.applied = applied.map(<[String]>::to_vec);
    });
}

/// The last format whose designs may name pieces that solidcore itself made whole after (#1014, a
/// tapered side): main asks for their edges to be picked again.
const LAST_BEFORE_WHOLE_TAPERS: u32 = 19;

/// Whether the design of this text was last saved by a build on scx: its kernel stamp names scx.
pub(crate) fn saved_on_scx(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Says {
        #[serde(default)]
        kernel: Value,
    }
    let says = serde_json::from_str::<Says>(text).ok();
    says.as_ref().and_then(|s| s.kernel.get("route")).and_then(Value::as_object).is_some_and(|r| r.values().any(|k| k == "scx"))
}

/// Whether a step of this read has already brought the references to today's numbers.
pub(crate) fn followed() -> bool {
    READING.with(|r| r.borrow().followed)
}

/// The numberings a design may hold, by the step that brings it up to date. A saved name waiting
/// to be looked for again says which by its place here ([`Marked::Waiting`]): only add at the end.
const NUMBERINGS: [&[Numbering]; 3] =
    [&[Numbering::Sampled], &[Numbering::Sampled, Numbering::SampledWithPoles], &[Numbering::Today, Numbering::ExactWithPoles]];

/// Whether `name` holds a number: `~2` of an edge, `#2` of a face piece. No other name can have
/// been renumbered.
fn numbered(name: &str) -> bool {
    !name.starts_with(LEGACY_MARK) && name.as_bytes().windows(2).any(|w| matches!(w, [b'#' | b'~', d] if d.is_ascii_digit()))
}

/// The features whose faces `name` tells by their place among that feature's faces alone
/// (`F2:face:4`), also inside the name of an edge or of a face made on one.
fn placed_by(name: &str) -> BTreeSet<u64> {
    if name.starts_with(LEGACY_MARK) {
        return BTreeSet::new();
    }
    let maker = |(i, mark): (usize, &str)| {
        name.as_bytes().get(i + mark.len()).filter(|c| c.is_ascii_digit())?;
        let before = name.get(..i)?;
        let digits = before.trim_end_matches(|c: char| c.is_ascii_digit());
        digits.ends_with('F').then(|| before.get(digits.len()..)?.parse().ok())?
    };
    name.match_indices(":face:").filter_map(maker).collect()
}

/// Whether `name` is a face's, not an edge's.
fn told_face(name: &str) -> bool {
    EdgeName::parse(name).is_ok_and(|e| e.tie.is_none() && e.faces.len() == 1)
}

/// Whether `name` is a numbered piece of a round's or a chamfer's face. solidcore may have made one
/// face along an arc in two, both named after the first edge of the chain.
fn piece_of_a_blend(name: &str) -> bool {
    numbered(name) && FaceName::parse(name).is_ok_and(|f| matches!(f.base, Base::Blend { .. }))
}

/// Whether `name` is on a face of a converted mesh: told by its place in a conversion that a digest
/// of its mesh, its tolerance and the order of its faces tells from every other.
fn of_converted_mesh(name: &str) -> bool {
    !name.starts_with(LEGACY_MARK) && name.contains(":mesh:")
}

/// Whether the face `name` is told by a count of its feature's faces: `F2:face:4`, and also a frame
/// member's `F2:l2:face:7`, whichever piece of it.
fn counted(name: &str) -> bool {
    let count = strip_piece(name).rsplit_once(":face:").filter(|(of, _)| !of.contains('(') && !of.starts_with(LEGACY_MARK));
    count.is_some_and(|(_, count)| !count.is_empty() && count.bytes().all(|c| c.is_ascii_digit()))
}

/// Whether `name` tells a face by its place alone ([`placed_by`]).
fn by_place(name: &str) -> bool {
    !placed_by(name).is_empty()
}

/// What the places of a design's faces say, where it was saved on solidcore: by its features.
struct Places {
    /// The order of its features.
    order: HashMap<u64, usize>,
    /// Those whose faces solidcore is known to have placed otherwise than scx does: a coil, a
    /// thread, a wedge, a dome, the sides of a thickened sheet.
    otherwise: BTreeSet<u64>,
    /// The coils and threads among them, each of whose walls it had in pieces along the turns.
    turned: BTreeSet<u64>,
    /// Those with one face, whose place says all.
    single: BTreeSet<u64>,
    /// Those that make a face longer. solidcore made it anew and counted it as theirs; here it stays
    /// the face it was, with its name.
    longer: BTreeSet<u64>,
}

impl Places {
    fn of(doc: &Document) -> Places {
        use crate::FeatureKind as K;
        let ids = |of: fn(&K) -> bool| doc.features.iter().filter(|f| of(&f.kind)).map(|f| f.id).collect::<BTreeSet<_>>();
        Places {
            order: doc.features.iter().enumerate().map(|(i, f)| (f.id, i)).collect(),
            otherwise: ids(|k| matches!(k, K::Coil { .. } | K::Thread { .. } | K::Wedge { .. } | K::Dome { .. } | K::Thicken { .. })),
            turned: ids(|k| matches!(k, K::Coil { .. } | K::Thread { .. })),
            single: ids(|k| matches!(k, K::Patch { .. })),
            longer: ids(|k| matches!(k, K::SurfaceExtend { .. })),
        }
    }

    /// Whether the saved point, and not the place, says what `name` is. An imported part's faces
    /// have the file's order in both kernels, unless one of them had to mend it.
    fn unsure(&self, name: &str) -> bool {
        let makers = placed_by(name);
        let may = |f: &u64| self.order.contains_key(f) && !self.single.contains(f);
        !makers.is_disjoint(&self.otherwise) || (!numbered(name) && makers.iter().any(may))
    }
}

/// Which names one pass over a design brings up to date.
#[derive(Clone, Copy, PartialEq)]
enum Pass {
    /// Every numbered name, numbered as [`NUMBERINGS`] says at this place; at the first, which only
    /// a design last saved on solidcore is read by, every face told by its place alone too.
    All(usize),
    /// Those left waiting when the design opened before.
    Waiting,
    /// The faces told by their place that were marked to be picked again, and that a feature says
    /// are on another body than the one it changes ([`Saved::elsewhere`]): builds of 2026-12-25 to
    /// 2026-12-29 looked for a trim's tool face on the sheet trimmed.
    Lost,
}

impl Pass {
    /// The numberings `name` may have, and the name without its marks; `None` when this pass
    /// leaves it.
    fn takes(self, name: &str) -> Option<(usize, &str)> {
        match self {
            Pass::All(set) => (numbered(name) || (set == 0 && (by_place(name) || of_converted_mesh(name)))).then_some((set, name)),
            Pass::Waiting => match Marked::of(name)? {
                Marked::Waiting(set) if set < NUMBERINGS.len() => legacy_name(name).map(|bare| (set, bare)),
                _ => None,
            },
            Pass::Lost => match Marked::of(name)? {
                Marked::Renumbered => legacy_name(name).filter(|bare| by_place(bare) && told_face(bare)).map(|bare| (0, bare)),
                _ => None,
            },
        }
    }
}

/// Whether the text of a design may hold a name to look for again ([`look_again`]).
pub(crate) fn may_wait(text: &str) -> bool {
    text.contains("\"???") || may_be_lost(text)
}

/// Whether the text of a design may hold a face marked to be picked again that is told by its place.
fn may_be_lost(text: &str) -> bool {
    text.contains("\"??F") && by_place(text)
}

/// Whether a part of a design's text may hold a name `pass` takes: an escape may spell it another way.
fn may_hold(text: &str, pass: Pass) -> bool {
    text.contains("\\u")
        || match pass {
            Pass::All(set) => numbered(text) || (set == 0 && (by_place(text) || of_converted_mesh(text))),
            Pass::Waiting => text.contains("\"???"),
            Pass::Lost => may_be_lost(text),
        }
}

/// One saved reference: its name, the body it says it is on, and the point saved with it.
struct Saved<'a> {
    name: &'a mut String,
    body: Option<&'a str>,
    at: Option<Vec3>,
    /// The feature that made that body, for a reference that says.
    made_by: Option<u64>,
    /// What `at` and `body` are said in.
    frame: Frame,
    /// The occurrence whose component its geometry is of, for a reference that says.
    part: Option<u64>,
    /// Looked up by rules of its own (a corner, sheet metal's edges): not finding it on a body as
    /// an edge or a face says nothing.
    own_rules: bool,
    /// A pick of a round or chamfer that runs on along each edge's tangent chain.
    chained: bool,
    /// Of a face attachment, whose certificate says which face it is ([`crate::config::FaceCertificate`]):
    /// by its place in the imported file, say. One on a face that a count tells goes by the plane it
    /// was saved in ([`attach_in_saved_planes`]).
    certified: bool,
    /// On another body than the one its feature changes: a trim's tool face.
    elsewhere: bool,
}

/// The coordinates a saved point is in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Frame {
    /// The body's own, as its feature's record or its definition has it.
    #[default]
    Body,
    /// Its component's.
    Component,
    /// The assembled design's, which also names the body by its placement ([`Document::placed_bodies`]).
    World,
}

/// What a reference takes from the records around it.
#[derive(Clone, Copy, Default)]
struct Around<'a> {
    near: Option<Vec3>,
    /// The body of a record whose list of edges says none itself.
    body: Option<&'a str>,
    frame: Frame,
    /// Under a reference through an occurrence, or a link read from another placement: its points
    /// are in a frame this pass does not work out, and only names are read.
    placed: bool,
    part: Option<u64>,
    certified: bool,
}

fn point(v: &Value) -> Option<Vec3> {
    match v {
        Value::Array(a) => match a.as_slice() {
            [x, y, z] => Some(Vec3::new(x.as_f64()?, y.as_f64()?, z.as_f64()?)),
            _ => None,
        },
        Value::Object(o) => o.get("point").or_else(|| o.get("edge")).filter(|v| v.is_array()).and_then(point),
        _ => None,
    }
}

/// Records other tools keep in a design, whatever they look like: never a reference of its own.
fn foreign(key: &str) -> bool {
    matches!(key, "metadata" | "inherited_metadata" | "importer" | "plugin_data" | "plugin_data_omissions" | "markup_images")
}

/// Visit every reference by name in `v`, by the fields that hold one.
fn visit(v: &mut Value, around: Around<'_>, f: &mut dyn FnMut(Saved<'_>)) {
    match v {
        Value::Object(o) => visit_object(o, "", around, false, f),
        Value::Array(a) => a.iter_mut().for_each(|v| visit(v, around, f)),
        _ => {}
    }
}

/// The occurrences a reference is placed through, from the top.
fn occurrences(path: Option<&Value>) -> Vec<u64> {
    path.and_then(Value::as_array).map(|p| p.iter().map_while(Value::as_u64).collect()).unwrap_or_default()
}

/// The walls of a between-faces origin `o`, in the order its frame is built from.
fn walls(o: &Map<String, Value>) -> Option<[crate::joints::FacePick; 2]> {
    let wall = |key: &str| serde_json::from_value::<crate::joints::FacePick>(o.get(key)?.clone()).ok();
    Some([wall("a")?, wall("b")?])
}

/// [`visit`] an object held under `key` of its parent, which gives it `around`, and is `feature`,
/// a record of the timeline, whose own `name` and `type` are not a reference's.
fn visit_object(o: &mut Map<String, Value>, key: &str, mut around: Around<'_>, feature: bool, f: &mut dyn FnMut(Saved<'_>)) {
    let body = o.get("body").or_else(|| o.get("source").and_then(|s| s.get("body"))).and_then(Value::as_str);
    let mut body = body.or(around.body).map(str::to_string);
    let made_by = o.get("made_by").and_then(Value::as_u64);
    if o.contains_key("occurrence") && o.contains_key("snap") {
        // A joint origin ([`crate::joints::JointOrigin::part`]): the snap is on that part, in its
        // coordinates, however many placements the part has.
        around.part = occurrences(o.get("inside")).last().copied().or_else(|| o.get("occurrence").and_then(Value::as_u64));
        around.frame = Frame::Component;
    }
    let path = if feature { Vec::new() } else { occurrences(o.get("path")) };
    around.placed |= !path.is_empty() || o.contains_key("placement");
    let mut at = (!around.placed)
        .then(|| {
            // Only a selection calls its pick `point`.
            let keys: &[&str] = if around.frame == Frame::World { &["point"] } else { &["at", "pick", "near"] };
            let own = keys.iter().find_map(|k| o.get(*k).and_then(point));
            own.or_else(|| o.get("source").and_then(|s| s.get("at")).and_then(point)).or(around.near)
        })
        .flatten();
    // A face attachment's target and a face's look say their body and a point in that body's own
    // coordinates, whatever placement they were made through; so does the pick of an attachment.
    let look = o.contains_key("look") && o.contains_key("point");
    let target =
        if look || o.contains_key("origin_feature") { Some(&*o) } else { o.get("anchor").and_then(|a| a.get("target")).and_then(Value::as_object) };
    let target = target.and_then(|t| Some((t.get("body")?.as_str()?.to_string(), point(t.get("point")?)?)));
    around.certified |= o.get("anchor").is_some_and(|a| a.pointer("/target/certificate").is_some());
    let mut frame = around.frame;
    if let Some((on, p)) = target {
        (body, at, frame) = (Some(on), Some(p), Frame::Body);
    }
    let kind = o.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    let circle = kind == "circle_center";
    let reference = !feature
        && (matches!(kind.as_str(), "face" | "edge" | "placed_edge")
            || (key == "reference" && (circle || kind == "cylinder"))
            || look
            || o.contains_key("origin_feature")
            || (kind.is_empty() && o.contains_key("pick")));
    let wire = o.get("kind").and_then(Value::as_str) == Some("wire");
    let ordered = (kind == "between_faces").then(|| walls(o)).flatten();
    // A cam's profile: its edges' names beside a pick on each, on one part.
    let part = o.get("occurrence").and_then(Value::as_u64);
    let picks: Option<Vec<Option<Vec3>>> =
        o.get("picks").filter(|_| kind == "edges").and_then(Value::as_array).map(|a| a.iter().map(point).collect());
    if let (Some(picks), Some(Value::Array(names))) = (picks, o.get_mut("names")) {
        let paired = picks.len() == names.len();
        for (i, name) in names.iter_mut().enumerate() {
            let Value::String(name) = name else { continue };
            let at = picks.get(i).copied().flatten().filter(|_| paired);
            f(Saved {
                name,
                body: None,
                at,
                made_by,
                frame: Frame::Component,
                part,
                own_rules: false,
                chained: false,
                certified: around.certified,
                elsewhere: false,
            });
        }
    }
    let of_edge = o.get("edge_name").and_then(Value::as_str).map(str::to_string);
    for (k, v) in o.iter_mut().filter(|(k, _)| !foreign(k)) {
        let one = match k.as_str() {
            "name" => reference,
            "edge" | "face" | "edge_name" | "face_name" | "vertex_name" | "corner" | "planar_face" => true,
            "end" => circle,
            _ => false,
        };
        let many = matches!(
            k.as_str(),
            "edges" | "edge_names" | "face_names" | "whole_faces" | "curve_edges" | "omit_edges" | "endpoint_vertices" | "start" | "end"
        );
        let part = around.part;
        match v {
            Value::String(name) if one => {
                // The point is on the edge or face picked, not on the edge a corner is shared with
                // or the face across a round face's end.
                let at = at.filter(|_| !matches!(k.as_str(), "corner" | "vertex_name" | "end"));
                f(Saved {
                    name,
                    body: body.as_deref(),
                    at,
                    made_by,
                    frame,
                    part,
                    own_rules: k == "vertex_name",
                    chained: false,
                    certified: around.certified,
                    elsewhere: false,
                });
            }
            Value::Array(names) => {
                let own_rules = !matches!(k.as_str(), "edges" | "face_names" | "curve_edges");
                let inner = Around { near: None, body: body.as_deref().filter(|_| wire && k == "edges"), ..around };
                for v in names {
                    match v {
                        Value::String(name) if many => {
                            f(Saved {
                                name,
                                body: body.as_deref(),
                                at: at.filter(|_| k == "edges"),
                                made_by,
                                frame,
                                part,
                                own_rules,
                                chained: false,
                                certified: around.certified,
                                elsewhere: false,
                            });
                        }
                        Value::Object(o) => visit_object(o, k, inner, false, f),
                        other => visit(other, inner, f),
                    }
                }
            }
            Value::Object(o) => {
                let near = at.filter(|_| matches!(k.as_str(), "edge" | "face"));
                visit_object(o, k, Around { near, body: None, ..around }, false, f);
            }
            _ => {}
        }
    }
    // The curve of a link to one edge names that edge too, without a point of its own.
    if let Some(was) = of_edge
        && let Some(now) = o.get("edge_name").and_then(Value::as_str).filter(|now| *now != was && legacy_name(now).is_none()).map(str::to_string)
        && let Some(Value::Array(curves)) = o.get_mut("curve_edges")
    {
        curves.iter_mut().filter(|name| name.as_str() == Some(was.as_str())).for_each(|name| *name = now.clone().into());
    }
    // The walls' names order them, and the second gives the frame's z: the same wall as before.
    let Some([a, b]) = ordered else { return };
    let Some([mut now_a, mut now_b]) = walls(o) else { return };
    if (&now_a.face, &now_b.face) == (&a.face, &b.face) {
        return;
    }
    let a_was_last = std::ptr::eq(crate::joints::walls_in_order(&a, &b).1, &raw const a);
    (now_a.last, now_b.last) = (false, false);
    let a_is_last = std::ptr::eq(crate::joints::walls_in_order(&now_a, &now_b).1, &raw const now_a);
    let turned = a_was_last != a_is_last;
    for (key, last) in [("a", a_was_last), ("b", !a_was_last)] {
        if let Some(wall) = o.get_mut(key).and_then(Value::as_object_mut) {
            wall.remove("last");
            if turned && last {
                wall.insert("last".into(), true.into());
            }
        }
    }
}

/// Whether the picks of the round or chamfer `o` run on along their edges' tangent chains (`None`:
/// it is no round or chamfer). Where the radius varies along the edge, one pick alone does not tell:
/// see [`whole_law`].
fn runs_on(o: &Map<String, Value>) -> Option<bool> {
    let blend = o.get("type").and_then(Value::as_str).is_some_and(|t| matches!(t, "fillet" | "chamfer"));
    let varies = o.get("style").and_then(|s| s.get("type")).and_then(Value::as_str).is_some_and(|t| matches!(t, "variable" | "spline"));
    blend.then(|| !varies && o.get("tangent_chain").and_then(Value::as_bool) != Some(false))
}

/// Where a feature's face name says its face is: the point picked, and the body the face is on
/// where the feature says so for that pick. A trim's tool face is on the tool's body, not on the
/// body trimmed.
struct FaceAt {
    at: Vec3,
    body: Option<String>,
}

/// The face picks of `kind`, in the order of its face names, each on the body a rebuild looks for it on.
fn faces_at(kind: &crate::FeatureKind) -> Vec<FaceAt> {
    let on = |slot: usize| kind.face_slot_body(slot).or_else(|| kind.face_body()).map(str::to_owned);
    kind.face_points().into_iter().enumerate().map(|(slot, at)| FaceAt { at, body: on(slot) }).collect()
}

/// Visit the references of `slot`, a feature's record: the picks of its lists are those of `kind`.
fn visit_feature(slot: &mut Value, face_picks: &[FaceAt], f: &mut dyn FnMut(Saved<'_>)) {
    let Value::Object(o) = slot else { return };
    // Other features' edge names are sheet metal's own.
    let (blend, chained) = (runs_on(o).is_some(), runs_on(o) == Some(true));
    let body = o.get("body").and_then(Value::as_str).map(str::to_string);
    let picks: Vec<Option<Vec3>> = o.get("edges").and_then(Value::as_array).map(|a| a.iter().map(point).collect()).unwrap_or_default();
    let mut lists: Vec<(&str, Value)> = Vec::new();
    for key in ["edge_names", "face_names", "whole_faces"] {
        if let Some(v) = o.remove(key) {
            lists.push((key, v));
        }
    }
    let mut faces: BTreeMap<String, String> = BTreeMap::new();
    for (key, list) in &mut lists {
        let Value::Array(names) = list else { continue };
        let paired = names.len();
        for (i, name) in names.iter_mut().enumerate() {
            let Value::String(name) = name else { continue };
            let pick = face_picks.get(i).filter(|_| *key == "face_names" && face_picks.len() == paired);
            let at = match *key {
                "edge_names" => picks.get(i).copied().flatten().filter(|_| picks.len() == paired),
                "face_names" => pick.map(|pick| pick.at),
                // One of the faces above, whose name it keeps.
                _ => match faces.get(name.as_str()) {
                    Some(now) => {
                        *name = now.clone();
                        continue;
                    }
                    None => None,
                },
            };
            let was = name.clone();
            f(Saved {
                name,
                body: pick.and_then(|pick| pick.body.as_deref()).or(body.as_deref()),
                at,
                made_by: None,
                frame: Frame::Body,
                part: None,
                own_rules: *key == "whole_faces" || (*key == "edge_names" && !blend),
                chained: *key == "edge_names" && chained,
                certified: false,
                elsewhere: pick.is_some_and(|pick| pick.body.is_some() && pick.body != body),
            });
            if *key == "face_names" {
                faces.insert(was, name.clone());
            }
        }
    }
    visit_object(o, "", Around::default(), true, f);
    for (key, list) in lists {
        o.insert(key.into(), list);
    }
}

/// Whether what `walk` visits in `v` holds a name `pass` takes: the same walk that rewrites it, so
/// what is found is what is brought up to date.
fn holds(v: &Value, pass: Pass, walk: impl FnOnce(&mut Value, &mut dyn FnMut(Saved<'_>))) -> bool {
    // Most of a design holds no such name at all, which its text says without a copy to visit.
    fn any(v: &Value, pass: Pass) -> bool {
        match v {
            Value::String(s) => pass.takes(s).is_some(),
            Value::Array(a) => a.iter().any(|v| any(v, pass)),
            Value::Object(o) => o.values().any(|v| any(v, pass)),
            _ => false,
        }
    }
    if !any(v, pass) {
        return false;
    }
    let mut found = false;
    walk(&mut v.clone(), &mut |s| found |= pass.takes(s.name).is_some());
    found
}

/// [`visit`] a drawing's references, where they stand.
fn visit_drawing(d: &mut Drawing, f: &mut dyn FnMut(Saved<'_>)) {
    d.each_reference_mut(&mut |r| {
        let at = r.near.filter(|_| r.path.is_none_or(|path| path.is_empty()));
        for name in r.names {
            f(Saved {
                name,
                body: Some(r.body.as_str()),
                at,
                made_by: None,
                frame: Frame::Component,
                part: None,
                own_rules: false,
                chained: false,
                certified: false,
                elsewhere: false,
            });
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Entity {
    Edge(usize),
    Face(usize),
}

/// What a body's names were under one numbering: each numbered name, with what had it and that
/// thing's name today, and the names its poles had.
#[derive(Default)]
struct Index {
    named: HashMap<String, Vec<(Entity, String)>>,
    /// The names its poles had as edges, and where they are.
    poles: HashMap<String, Vec<Vec3>>,
}

/// A numbering a design may hold, with what is worked out of it.
struct Numbers {
    former: Former,
    indexes: RefCell<HashMap<usize, Arc<Index>>>,
}

impl Numbers {
    fn index(&self, b: &ModelBody) -> Arc<Index> {
        let key = names_identity(b);
        if let Some(known) = self.indexes.borrow().get(&key) {
            return known.clone();
        }
        let mut index = Index::default();
        let mut add = |then: &[String], now: &[String], of: fn(usize) -> Entity| {
            for (i, (then, now)) in then.iter().zip(now).enumerate().filter(|(_, (then, _))| numbered(then)) {
                index.named.entry(then.clone()).or_default().push((of(i), now.clone()));
            }
        };
        if !b.body.is_mesh() {
            add(&self.former.faces(b).faces, &crate::naming::names(b).faces, Entity::Face);
        }
        add(&self.former.edges(b), &edge_names(b), Entity::Edge);
        for (name, at) in self.former.pole_names(b) {
            index.poles.entry(name).or_default().push(at);
        }
        let index = Arc::new(index);
        self.indexes.borrow_mut().insert(key, index.clone());
        index
    }
}

/// What a saved name comes to.
#[derive(Clone, Debug, PartialEq)]
enum Now {
    /// It still means the same, or is a name this pass says nothing of.
    Kept,
    Named(String),
    /// It may mean several things, a pole one of them, or nothing answers to it.
    PickAgain,
    /// What it is on could not be read.
    Wait,
}

/// The models a reference may have been saved in: the one it is read in as the design stands,
/// and the others the design has been in since (a feature suppressed after, the history rolled
/// back before), worked out only for a name the first does not have.
struct States<'a> {
    own: &'a ModelState,
    others: &'a dyn Fn() -> Vec<Arc<ModelState>>,
    before: &'a dyn Fn(u64) -> Option<Arc<ModelState>>,
    /// Whether a feature before the reference (or before the feature given) fails that this body
    /// may have been changed by, so that its numbers may not be those of the body it was saved on.
    failing: &'a dyn Fn(Option<u64>, &ModelBody) -> bool,
}

impl States<'_> {
    /// Whether what the reference `r` is on may lack what a failing feature does: one of its
    /// owners that has a face of a feature its name says, or any of them when none has.
    fn spoilt(&self, r: &Follow<'_>) -> bool {
        let owners = || self.own.bodies.iter().filter(|b| (r.owner)(b));
        if !owners().any(|b| (self.failing)(None, b)) {
            return false;
        }
        let made = |name: &str| EdgeName::parse(name).map(|e| e.faces.iter().flat_map(FaceName::features).map(|f| f.0).collect::<Vec<_>>());
        let Ok(wanted) = made(r.name) else { return true };
        let holds = |b: &ModelBody| crate::naming::names(b).faces.iter().any(|f| made(f).map_or(true, |of| of.iter().any(|f| wanted.contains(f))));
        let holding: Vec<&ModelBody> = owners().filter(|b| holds(b)).collect();
        holding.is_empty() || holding.iter().any(|b| (self.failing)(None, b))
    }
}

/// Whether a saved point lies on what a name may mean.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Witness {
    On,
    Off,
    /// The point is there but it could not be measured.
    Unknown,
}

/// Whether `p` lies on `e`, which a former numbering gave the name to.
fn witness(b: &ModelBody, e: Entity, p: Vec3) -> Witness {
    let on = match e {
        Entity::Edge(i) => match solidcraft_kernel::edge_closest_point(&b.body, i, p) {
            Ok(Some(q)) => q.dist(p) <= pick_reach(b),
            _ => return Witness::Unknown,
        },
        Entity::Face(i) => match b.body.point_lies_on_face(i, p, (b.body.size() * 1e-3).max(1e-3)) {
            Ok(lies) => lies.is_some(),
            Err(_) => return Witness::Unknown,
        },
    };
    if on { Witness::On } else { Witness::Off }
}

/// Whether `p` lies on `e`, which only answers to a name whose number is lost: an edge, just where
/// a lookup of that name takes the point to be on it. Any wider, and the name given to it here
/// would find it from a point that the lookup of the saved one refuses.
fn lost_witness(b: &ModelBody, e: Entity, p: Vec3) -> Witness {
    match e {
        Entity::Edge(i) => match crate::name_lookup::pick_on_edge(b, i, p) {
            Some(true) => Witness::On,
            Some(false) => Witness::Off,
            None => Witness::Unknown,
        },
        Entity::Face(_) => witness(b, e, p),
    }
}

/// What `name` comes to when it may mean each of `candidates`, by its name today and where the
/// saved point is to it (`None`: no point was saved), and a pole of the point's distance rule at
/// `poles`; `failing` as [`States::spoilt`].
fn choose(name: &str, candidates: &[(String, Option<Witness>)], poles: &[Option<Witness>], failing: bool) -> Now {
    let named = |now: &str| if now == name { Now::Kept } else { Now::Named(now.to_string()) };
    let is = |w: Witness| candidates.iter().filter(move |(_, at)| *at == Some(w)).map(|(n, _)| n.as_str()).collect::<BTreeSet<_>>();
    let (all, on) = (candidates.iter().map(|(n, _)| n.as_str()).collect::<BTreeSet<_>>(), is(Witness::On));
    if let (1, Some(only), true) = (all.len(), all.first(), poles.is_empty()) {
        // One meaning needs no point, but one read off a body a failing feature may have left
        // otherwise does, also when it is spelled the same: that number may be another piece's.
        return if failing && on.is_empty() { Now::Wait } else { named(only) };
    }
    // A candidate that could not be measured may be the one the point is on.
    let unread = is(Witness::Unknown).difference(&on).next().is_some() || poles.contains(&Some(Witness::Unknown));
    match (on.len(), on.first()) {
        (0 | 1, _) if unread => Now::Wait,
        // A point at a pole is on the edge that ends there too, and tells neither.
        (1, Some(only)) if !poles.contains(&Some(Witness::On)) => named(only),
        (0, _) if failing => Now::Wait,
        _ => Now::PickAgain,
    }
}

/// One reference to follow: its `name`, saved with point `at` on a body that is its `owner`.
/// `frame` takes the point into a body's own coordinates.
struct Follow<'a> {
    owner: &'a dyn Fn(&ModelBody) -> bool,
    name: &'a str,
    at: Option<Vec3>,
    frame: &'a dyn Fn(&ModelBody, Vec3) -> Option<Vec3>,
    own_rules: bool,
    /// What says that a piece of an edge that is whole now is the whole edge ([`whole_now`]).
    seams: Option<&'a Seams<'a>>,
    /// Whether a feature made after the one given, and before this reference, was deleted since.
    gone_since: &'a dyn Fn(u64) -> bool,
}

/// What tells the pieces that solidcore cut at a seam among the picks of one round or chamfer.
struct Seams<'a> {
    /// What the release's own model of the design had.
    saved: &'a crate::saved_pieces::SavedPieces,
    /// The round or chamfer, and the feature before it.
    blend: u64,
    before: u64,
    /// The edges, without their pieces, that a pick was found to be a seam's piece of.
    found: RefCell<BTreeSet<String>>,
}

/// What the name of `r` is today.
fn follow_name(numbers: &[&Numbers], states: &States<'_>, r: &Follow<'_>, depth: usize) -> Now {
    if !numbered(r.name) || depth > 32 {
        return Now::Kept;
    }
    let at = |b: &ModelBody| r.at.map(|p| (r.frame)(b, p));
    let mut found: Vec<(String, Option<Witness>)> = Vec::new();
    let mut poles: Vec<Option<Witness>> = Vec::new();
    for numbers in numbers {
        let mut read = |st: &ModelState| {
            let before = found.len();
            for b in st.bodies.iter().filter(|b| (r.owner)(b)) {
                let index = numbers.index(b);
                let at = at(b);
                poles.extend(
                    index
                        .poles
                        .get(r.name)
                        .into_iter()
                        .flatten()
                        .map(|q| at.map(|p| p.map_or(Witness::Unknown, |p| if q.dist(p) <= pick_reach(b) { Witness::On } else { Witness::Off }))),
                );
                found.extend(
                    index
                        .named
                        .get(r.name)
                        .into_iter()
                        .flatten()
                        .map(|(e, now)| (now.clone(), at.map(|p| p.map_or(Witness::Unknown, |p| witness(b, *e, p))))),
                );
            }
            found.len() > before
        };
        // A build that had this name in the design as it stands meant it so.
        if !read(states.own) {
            for st in (states.others)() {
                read(&st);
            }
        }
    }
    if !found.is_empty() || !poles.is_empty() {
        return choose(r.name, &found, &poles, states.spoilt(r));
    }
    match follow_parts(numbers, states, r.name, depth) {
        Now::Kept if depth == 0 && !r.own_rules => find_again(states, r),
        // Read by its own rules, off a body they may not hold for.
        Now::Kept if depth == 0 && states.spoilt(r) && crate::sheet::split_sheet_face_name(r.name).is_none() => Now::Wait,
        now => now,
    }
}

/// What the name of `r`, which tells a face by its place alone, comes to in a design saved on
/// solidcore (decision 156): the one face, or edge, of its owner that the saved point is on, if the
/// feature the name tells of made it ([`made_there`]). A place says nothing here: it may be another
/// face's. So a point on none, or on several, asks for the pick again. A name without a point keeps
/// its place, unless a feature it is on is known to be placed otherwise.
///
/// `along_piece`: the pick is of a round or chamfer that stays on the piece picked, so an edge of a
/// coil's wall, which is whole here, is another shape.
fn under_point(states: &States<'_>, r: &Follow<'_>, places: &Places, along_piece: bool) -> Now {
    let makers = placed_by(r.name);
    let Some(wanted) = makers_of(r.name) else { return Now::Kept };
    let edge = !told_face(r.name);
    let Some(at) = r.at else { return if makers.is_disjoint(&places.otherwise) { Now::Kept } else { Now::PickAgain } };
    let owners: Vec<&ModelBody> = states.own.bodies.iter().filter(|b| (r.owner)(b)).collect();
    if owners.is_empty() {
        return Now::Wait;
    }
    if owners.iter().any(|b| b.body.is_mesh()) {
        return Now::Kept;
    }
    let Some(mut on) = names_at(&owners, r, at, edge, piece_of_a_blend(r.name)).filter(|_| !states.spoilt(r)) else { return Now::Wait };
    if edge && on.len() > 1 {
        without_seams(&mut on, r.name);
    }
    let mut on = on.into_iter();
    let (Some(now), None) = (on.next(), on.next()) else { return Now::PickAgain };
    // An end of a coil is one face in both kernels, so its edges are whole in both.
    let end = |f: &FaceName| matches!(f.base, Base::Made { role: Role::Start | Role::End, .. });
    let whole = || EdgeName::parse(&now).is_ok_and(|e| e.faces.iter().any(end));
    if (edge && along_piece && !makers.is_disjoint(&places.turned) && !whole()) || !made_there(states, r, places, (&now, at, edge), &wanted) {
        return Now::PickAgain;
    }
    if now == r.name { Now::Kept } else { Now::Named(now) }
}

/// Today's name of the face `r`, which a build marked to be picked again after looking for it on
/// another body: the one face of its own body that the saved point is a point of, if the feature its
/// name tells of made it. `None` in any other case: it stays marked, and nothing is guessed.
fn found_elsewhere(states: &States<'_>, r: &Follow<'_>, places: &Places) -> Option<String> {
    let (at, wanted) = (r.at?, makers_of(r.name)?);
    let mut owners = states.own.bodies.iter().filter(|b| (r.owner)(b));
    let (owner, None) = (owners.next()?, owners.next()) else { return None };
    if owner.body.is_mesh() || states.spoilt(r) {
        return None;
    }
    let mut on = names_at(&[owner], r, at, false, true)?.into_iter();
    let (now, None) = (on.next()?, on.next()) else { return None };
    made_there(states, r, places, (&now, at, false), &wanted).then_some(now)
}

/// The names of the edges, or the faces, of `bodies` that the point `at` of `r` is on; `None` where
/// that could not be measured. `exactly`: only a face the point is on as a point the face had, within
/// the saved point's rounding.
fn names_at(bodies: &[&ModelBody], r: &Follow<'_>, at: Vec3, edge: bool, exactly: bool) -> Option<BTreeSet<String>> {
    let mut on = BTreeSet::new();
    for b in bodies {
        let p = (r.frame)(b, at)?;
        if edge {
            for (i, now) in edge_names(b).iter().enumerate() {
                match lost_witness(b, Entity::Edge(i), p) {
                    Witness::On => {
                        on.insert(now.clone());
                    }
                    Witness::Off => {}
                    Witness::Unknown => return None,
                }
            }
            continue;
        }
        // A pick is a point the face had. Only one taken off a drawn face is further from it.
        let exact = crate::name_lookup::faces_at_saved_point(b, p);
        let near = || (0..b.body.face_count()).filter_map(|f| crate::name_lookup::on_face(b, f, p)).collect::<Vec<_>>();
        let found = if exact.is_empty() && !exactly { near() } else { exact };
        let names = face_names(b);
        on.extend(found.into_iter().filter_map(|(f, _)| names.get(f).cloned()));
    }
    Some(on)
}

/// The names of the edges of `bodies` that the point `at` of `r` lies on within a saved point's
/// rounding; `None` where that could not be measured.
fn edges_exactly_at(bodies: &[&ModelBody], r: &Follow<'_>, at: Vec3) -> Option<BTreeSet<String>> {
    let mut on = BTreeSet::new();
    for b in bodies {
        let (p, reach) = ((r.frame)(b, at)?, crate::name_lookup::saved_point_tolerance(b));
        for (i, name) in edge_names(b).iter().enumerate() {
            if solidcraft_kernel::edge_closest_point(&b.body, i, p).ok()??.dist(p) <= reach {
                on.insert(name.clone());
            }
        }
    }
    Some(on)
}

/// The piece of an edge that the pick `r`, saved on solidcore, is of, where its number gives another
/// one (`now`) that its point is not on (decision 192): the one edge the point is on, if that is a
/// piece of the same edge, or an edge named the same but for the numbers in its faces' names (the
/// walls of a thickened sheet are named after the sheet's numbered edges). `None` where the point
/// agrees with the number, or tells nothing.
fn sibling_at_point(states: &States<'_>, r: &Follow<'_>, now: &Now) -> Option<String> {
    let given = match now {
        Now::Kept => r.name,
        Now::Named(given) => given,
        Now::PickAgain | Now::Wait => return None,
    };
    let owners: Vec<&ModelBody> = states.own.bodies.iter().filter(|b| (r.owner)(b)).collect();
    if owners.is_empty() || owners.iter().any(|b| b.body.is_mesh()) || states.spoilt(r) {
        return None;
    }
    let mut on = names_at(&owners, r, r.at?, true, false)?.into_iter();
    let (at_point, None) = (on.next()?, on.next()) else { return None };
    let same = || strip_edge_piece(&at_point) == strip_edge_piece(given) || crate::name_lookup::same_but_for_numbers(&at_point, given);
    (at_point != given && same()).then_some(at_point)
}

/// Leaves the edges `on` a point without the seams among them, where the edge `name` tells of lies
/// between two faces: a closed edge's saved point is its start, and the seams of the round faces it
/// lies between can end there (two crossing tori). A seam has one face on both its sides, so it is not
/// that edge. Only where what is left is one edge between faces that the same features made;
/// otherwise all stay, and the point tells nothing.
fn without_seams(on: &mut BTreeSet<String>, name: &str) {
    let makers = |name: &str| {
        let mut makers: Vec<BTreeSet<u64>> = EdgeName::parse(name).ok()?.faces.iter().map(own_makers).collect();
        makers.sort();
        Some(makers)
    };
    let Some(wanted) = makers(name).filter(|faces| faces.len() == 2) else { return };
    let mut between = on.iter().filter(|now| makers(now).is_none_or(|faces| faces.len() != 1));
    if let (Some(only), None) = (between.next().cloned(), between.next())
        && makers(&only).as_ref() == Some(&wanted)
    {
        *on = BTreeSet::from([only]);
    }
}

/// Whether the edge or face called `now`, that the point of `r` is on, may be what the last of the
/// features `wanted` made: no later one made it, and that one did, or it was not there before (a
/// dome's faces are pieces of the wall it stands on here, and its own on solidcore). Or that one made
/// it longer, and the point was on it before.
fn made_there(states: &States<'_>, r: &Follow<'_>, places: &Places, (now, at, edge): (&str, Vec3, bool), wanted: &BTreeSet<u64>) -> bool {
    let Some(of) = makers_of(now) else { return false };
    let place = |f: &u64| places.order.get(f).copied();
    let Some(last) = wanted.iter().max_by_key(|f| place(f)) else { return of.is_empty() };
    if of == *wanted {
        return true;
    }
    if of.iter().any(|f| place(f) > place(last)) {
        return false;
    }
    let before = || {
        let st = (states.before)(*last)?;
        let bodies: Vec<&ModelBody> = st.bodies.iter().filter(|b| (r.owner)(b) && !b.body.is_mesh()).collect();
        // A point just on the edge now, within a saved point's rounding, was on no edge that only
        // came within a pick's reach of it: a sheet unfolded lies beside where it is folded.
        let own: Vec<&ModelBody> = states.own.bodies.iter().filter(|b| (r.owner)(b) && !b.body.is_mesh()).collect();
        if edge && edges_exactly_at(&own, r, at)?.contains(now) {
            return edges_exactly_at(&bodies, r, at);
        }
        names_at(&bodies, r, at, edge, false)
    };
    of.contains(last) || before().is_some_and(|on| on.is_empty() || (!edge && places.longer.contains(last) && on.len() == 1 && on.contains(now)))
}

/// What `name`, which no numbering has, comes to, when each of `like` answers to it: its name today
/// and where the saved point is to it (`None`: no point was saved); `failing` as
/// [`States::spoilt`]. The name had a number, so there were several like it once: one that answers
/// to it, though the only one left, is the one meant only if the point is on it. Whatever is not
/// decided here is marked: left as it is, a later edit could give its number to another edge.
fn recover(name: &str, like: &[(String, Option<Witness>)], failing: bool) -> Now {
    let is = |w: Witness| like.iter().filter(move |(_, at)| *at == Some(w)).map(|(now, _)| now.as_str()).collect::<BTreeSet<_>>();
    let on = is(Witness::On);
    match (on.len(), on.first()) {
        // One that could not be measured may be the one the point is on.
        (0 | 1, _) if is(Witness::Unknown).difference(&on).next().is_some() => Now::Wait,
        (1, Some(now)) if *now == name => Now::Kept,
        (1, Some(now)) => Now::Named((*now).to_string()),
        (0, _) if failing => Now::Wait,
        _ => Now::PickAgain,
    }
}

/// The features the edge or face name `name` tells of (`None`: it does not read).
fn told_of(name: &str) -> Option<BTreeSet<u64>> {
    let read = EdgeName::parse(name).ok()?;
    Some(read.faces.iter().flat_map(FaceName::features).map(|f| f.0).collect())
}

/// The features that made what `name` names: [`told_of`] without the faces around a piece, which only
/// say which piece it is, as made by any feature since.
fn makers_of(name: &str) -> Option<BTreeSet<u64>> {
    Some(EdgeName::parse(name).ok()?.faces.iter().flat_map(own_makers).collect())
}

/// The features that made the face `f`, without those of the faces around it that say which piece it is.
fn own_makers(f: &FaceName) -> BTreeSet<u64> {
    let copies = f.suffixes.iter().filter(|s| matches!(s, Suffix::Copy { .. })).cloned().collect();
    FaceName { base: f.base.clone(), suffixes: copies }.features().into_iter().map(|f| f.0).collect()
}

/// A name no numbering has, looked for by its faces and its point, as a lookup finds a name whose
/// number is gone ([`crate::name_lookup::locate_edge`]).
fn find_again(states: &States<'_>, r: &Follow<'_>) -> Now {
    use crate::history_names::matches_read;
    use crate::name_lookup::{BodyEdges, EdgeMatch, locate_edge};
    // Text of no known form names nothing this pass knows.
    let Ok(read) = EdgeName::parse(r.name) else { return Now::Kept };
    if read.faces.iter().any(|f| matches!(f.base, Base::Other(_))) || crate::sheet::split_sheet_face_name(r.name).is_some() {
        return Now::Kept;
    }
    let edge = read.tie.is_some() || read.faces.len() > 1;
    let face = FaceName::parse(r.name).ok();
    let mut like: Vec<(String, Option<Witness>)> = Vec::new();
    let mut unread = false;
    // Only on its owner: another part's body answering to the name says nothing of this one.
    let owners: Vec<&ModelBody> = states.own.bodies.iter().filter(|b| (r.owner)(b)).collect();
    if owners.is_empty() {
        return Now::Wait;
    }
    for b in owners {
        if b.body.is_mesh() {
            // The names of a mesh body did not change.
            return Now::Kept;
        }
        let p = r.at.map(|p| (r.frame)(b, p));
        let at = |e: Entity| p.map(|p| p.map_or(Witness::Unknown, |p| lost_witness(b, e, p)));
        let faces = crate::naming::names(b);
        if edge {
            let edges = BodyEdges::new(b);
            let found = match edges.matching(r.name) {
                Some(EdgeMatch::Edge(i)) => vec![i],
                Some(EdgeMatch::Pieces(several)) => several,
                None => {
                    // A lookup knows more ways to a name, each by the point and a face the name's
                    // features made: it says nothing of an edge there that was not measured.
                    let wanted = told_of(r.name).unwrap_or_default();
                    let told = |f: usize| {
                        let others = faces.info.get(f).into_iter().flat_map(|i| i.synonyms.iter().chain(&i.aliases));
                        faces.faces.get(f).into_iter().chain(others).any(|n| told_of(n).is_none_or(|of| !of.is_disjoint(&wanted)))
                    };
                    let told: Vec<bool> = (0..faces.faces.len()).map(told).collect();
                    let may_be = |fs: &[u32]| fs.iter().any(|f| told.get(*f as usize) == Some(&true));
                    unread |= edges
                        .view
                        .edge_faces
                        .iter()
                        .enumerate()
                        .any(|(i, fs)| p.is_some() && may_be(fs) && at(Entity::Edge(i)) == Some(Witness::Unknown));
                    p.flatten().and_then(|p| locate_edge(b, r.name, p).ok()).map(|hit| hit.edge).into_iter().collect()
                }
            };
            // An edge that answers to the name less closely than a lookup takes (the whole edge of a
            // face the name has a piece of) is not the one picked, though the point is on it: the
            // name given to it here would find what the lookup of the saved one refuses.
            let taken = std::cell::LazyCell::new(|| locate_edge(b, r.name, p.flatten()?).ok().map(|hit| hit.edge));
            let on = |i: usize| match at(Entity::Edge(i)) {
                Some(Witness::On) if *taken != Some(i) => Some(Witness::Off),
                at => at,
            };
            like.extend(found.into_iter().filter_map(|i| Some((edges.name(i)?.to_string(), on(i)))));
        } else {
            let found = (0..faces.faces.len()).filter(|f| matches_read(&faces, *f, r.name, face.as_ref()).is_some());
            like.extend(found.filter_map(|f| Some((faces.faces.get(f)?.clone(), at(Entity::Face(f))))));
        }
    }
    if unread {
        return Now::Wait;
    }
    match recover(r.name, &like, states.spoilt(r)) {
        Now::PickAgain => whole_now(states, r).map_or(Now::PickAgain, Now::Named),
        now => now,
    }
}

/// The name today of the edge that the pick `r` of a round or chamfer is on, where solidcore had
/// it cut at a wall's seam and scx has it whole (decision 151). solidcore closes a round wall at a
/// seam and may leave its faces, and the edges across the seam, in pieces: `F2:side#1`, and
/// `F2:side` for another piece. In scx's body each face the name has a piece of is one face, so
/// the edge between the two that the point lies on holds the piece picked. With its tangent chain
/// on, the blend ran on through the seam there too, so the whole edge gives the part as saved.
///
/// `None` unless the release's own model of this design had that piece there ([`Seams`]), where a
/// feature that fails may have left the body otherwise, where a face is still in pieces, where the
/// point is on no such edge or on two, and where the name may be of a piece that a feature cut
/// ([`cut_by_a_feature`]).
fn whole_now(states: &States<'_>, r: &Follow<'_>) -> Option<String> {
    use crate::name_lookup::{faces_with_stem, pick_on_edge};
    let read = EdgeName::parse(r.name).ok()?;
    let [first, second] = read.faces.as_slice() else { return None };
    let seams = r.seams?;
    if states.spoilt(r) || cut_by_a_feature(states, r, &read) {
        return None;
    }
    let (x, y) = (first.to_string(), second.to_string());
    let mut on: Vec<String> = Vec::new();
    for b in states.own.bodies.iter().filter(|b| (r.owner)(b) && !b.body.is_mesh()) {
        let (&[f], &[g]) = (faces_with_stem(b, &x).as_slice(), faces_with_stem(b, &y).as_slice()) else { continue };
        // Only a round wall has a seam: a flat face in pieces was cut.
        let flat = |f: usize| matches!(solidcraft_kernel::face_surface(&b.body, f), Some(solidcraft_kernel::FaceSurface::Plane { .. }));
        let cut_flat = |f: usize, name: &FaceName| flat(f) && name.suffixes.iter().any(|s| !matches!(s, Suffix::Copy { .. }));
        if f == g || cut_flat(f, first) || cut_flat(g, second) {
            continue;
        }
        let Some(p) = r.at.and_then(|p| (r.frame)(b, p)) else { continue };
        let names = edge_names(b);
        for (i, faces) in b.edge_view().edge_faces.iter().enumerate() {
            let between = matches!(faces.as_slice(), &[a, c] if (a as usize, c as usize) == (f.min(g), f.max(g)));
            if between && pick_on_edge(b, i, p)? {
                if !seams.saved.has_piece(seams.blend, seams.before, &b.name, &read.faces) {
                    return None;
                }
                on.push(names.get(i)?.clone());
            }
        }
    }
    <[String; 1]>::try_from(on).ok().map(|[name]| name)
}

/// The one edge, by its name today, that the picks of the fillet `slot` are together, where its
/// radius varies along it and solidcore had it in pieces at a wall's seam (the exception of decision
/// 151). The release laid the law once along the pieces, joined as one tangent chain, from the end
/// nearest its start. Along the whole edge it is laid the same where:
/// - the chain switch is on (off, the release laid the law along each piece by itself);
/// - each pick is a seam's piece of the same edge ([`whole_now`]), and they are every piece the
///   release had of it, only one of its two walls being in pieces;
/// - that edge has two ends, the law's start is at one of them, and no other edge continues it, so
///   the run is that edge and its direction is told.
///
/// `None` for everything else, which asks for its edges again: a piece missing, a start between the
/// ends, a closed rim, several edges under one law.
fn whole_law(slot: &Value, states: &States<'_>, seams: &Seams<'_>, gone_since: &dyn Fn(u64) -> bool) -> Option<String> {
    let text = |key: &str| slot.pointer(key).and_then(Value::as_str);
    let list = |key: &str| slot.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let law = text("/type") == Some("fillet") && matches!(text("/style/type"), Some("variable" | "spline"));
    if !law || slot.get("tangent_chain").and_then(Value::as_bool) == Some(false) || !list("faces").is_empty() {
        return None;
    }
    let start = slot.pointer("/style/start").and_then(point)?;
    let names = list("edge_names").iter().map(Value::as_str).collect::<Option<Vec<_>>>()?;
    let picks = list("edges").iter().map(point).collect::<Option<Vec<_>>>()?;
    if names.len() != picks.len() {
        return None;
    }
    let owner = |b: &ModelBody| text("/body").is_none_or(|o| b.name == o);
    let mut whole: BTreeSet<String> = BTreeSet::new();
    let (mut pieces, mut faces) = (BTreeSet::new(), BTreeSet::new());
    for (&name, &at) in names.iter().zip(&picks) {
        let r = Follow { owner: &owner, name, at: Some(at), frame: &|_, p| Some(p), own_rules: false, seams: Some(seams), gone_since };
        whole.insert(whole_now(states, &r)?);
        let read = EdgeName::parse(name).ok().filter(|read| read.tie.is_none())?;
        faces.extend(read.faces.iter().map(ToString::to_string));
        pieces.insert(name);
    }
    let [whole] = <[String; 1]>::try_from(whole.into_iter().collect::<Vec<_>>()).ok()?;
    let mut edges = states.own.bodies.iter().filter(|b| owner(b) && !b.body.is_mesh()).flat_map(|b| {
        let named = edge_names(b);
        (0..named.len()).filter(|i| named.get(*i) == Some(&whole)).map(|i| (b, i)).collect::<Vec<_>>()
    });
    let (Some((b, edge)), None) = (edges.next(), edges.next()) else { return None };
    // One wall whole and the other in as many pieces as were picked: the pieces are the whole edge.
    let read = EdgeName::parse(names.first()?).ok()?;
    let had = seams.saved.pieces_of(seams.blend, seams.before, &b.name, &read.faces);
    let one_wall = read.faces.iter().any(|f| had.iter().filter(|h| strip_piece(h) == strip_piece(&f.to_string())).count() == 1);
    if !one_wall || had.len() != pieces.len() + 1 || had.iter().map(ToString::to_string).collect::<BTreeSet<_>>() != faces {
        return None;
    }
    let at_start = |v: u32| b.body.vertex_point(v as usize).map(|p| p.dist(start) <= pick_reach(b));
    let [v, w] = b.body.topology().edge_vertices(edge)?;
    let one_end = v != w && at_start(v)? != at_start(w)?;
    let alone = solidcraft_kernel::tangent_chain_edges(&b.body, picks.get(..1)?).ok()? == [edge];
    (one_end && alone).then_some(whole)
}

/// Whether a face of the pick `r`, whose name reads as `read`, may be a piece that a feature cut
/// and that is whole only because the feature no longer does: a piece told by a face that another
/// feature made; one in pieces in another state of the design (a feature suppressed since, the
/// history rolled back); and one told by a number alone where a feature between the one that made
/// the face and the pick is gone from the design.
fn cut_by_a_feature(states: &States<'_>, r: &Follow<'_>, read: &EdgeName) -> bool {
    let others = (states.others)();
    read.faces.iter().any(|face| {
        let text = face.to_string();
        let named = |st: &ModelState| {
            let owners = st.bodies.iter().filter(|b| (r.owner)(b) && !b.body.is_mesh());
            let faces = |b: &ModelBody| {
                let names = face_names(b);
                crate::name_lookup::faces_with_stem(b, &text).into_iter().filter_map(|f| names.get(f).cloned()).collect::<Vec<_>>()
            };
            owners.flat_map(faces).collect::<BTreeSet<_>>()
        };
        // A cut that parts the body leaves one piece on each: the name tells it is one.
        let today = named(states.own);
        let elsewhere = |st: &Arc<ModelState>| named(st).difference(&today).any(|n| strip_piece(n) != *n);
        let maker = face.made_by();
        let told = face.suffixes.iter().any(|s| match s {
            Suffix::Copy { .. } => false,
            Suffix::Piece(q) if !q.around().is_empty() => q.around().iter().any(|f| f.made_by() != maker),
            Suffix::Piece(_) | Suffix::Numbered(_) => maker.is_none_or(|f| (r.gone_since)(f.0)),
        });
        told || others.iter().any(elsewhere)
    })
}

/// The name today of a pick whose name has no number, on a body where a lookup does not find it:
/// the piece solidcore gave the wall's own name to ([`whole_now`]), picked beside another piece of
/// the same edge that was found to be a seam's.
fn unnumbered_now(states: &States<'_>, r: &Follow<'_>) -> Option<String> {
    let found = |b: &ModelBody| r.at.and_then(|p| (r.frame)(b, p)).is_some_and(|p| crate::name_lookup::locate_edge(b, r.name, p).is_ok());
    let looked_up = states.own.bodies.iter().filter(|b| (r.owner)(b)).any(found);
    let beside = r.seams.is_some_and(|s| s.found.borrow().contains(r.name));
    (beside && !looked_up).then(|| whole_now(states, r)).flatten()
}

/// A name no body has whole (a face split since, say): each edge a face in it was made on is
/// brought up to date in the model that face's feature was given.
fn follow_parts(numbers: &[&Numbers], states: &States<'_>, name: &str, depth: usize) -> Now {
    struct Parts<'a> {
        numbers: &'a [&'a Numbers],
        states: &'a States<'a>,
        depth: usize,
        changed: bool,
        lost: Option<Now>,
    }
    impl Parts<'_> {
        fn face(&mut self, face: &mut FaceName, level: usize) {
            if level > 32 {
                return;
            }
            match &mut face.base {
                Base::Blend { feature, rounds: Rounds::Edge(edge) } => {
                    let text = edge.to_string();
                    let Some(before) = (self.states.before)(feature.0).filter(|_| numbered(&text)) else { return };
                    let failing = |of: Option<u64>, b: &ModelBody| (self.states.failing)(of.or(Some(feature.0)), b);
                    let states = States { own: &before, others: &Vec::new, before: self.states.before, failing: &failing };
                    let r =
                        Follow { owner: &|_| true, name: &text, at: None, frame: &|_, _| None, own_rules: true, seams: None, gone_since: &|_| true };
                    match follow_name(self.numbers, &states, &r, self.depth + 1) {
                        Now::Kept => {}
                        Now::Named(now) => match EdgeName::parse(&now) {
                            Ok(now) => {
                                **edge = now;
                                self.changed = true;
                            }
                            Err(_) => self.lost = Some(Now::PickAgain),
                        },
                        lost => self.lost = Some(lost),
                    }
                }
                Base::Inner { offsets, .. } => self.face(offsets, level + 1),
                _ => {}
            }
            for suffix in &mut face.suffixes {
                let Suffix::Piece(q) = suffix else { continue };
                let mut around = q.around().to_vec();
                around.iter_mut().for_each(|f| self.face(f, level + 1));
                around.sort_by_cached_key(ToString::to_string);
                if let Some(now) = Qualifier::new(around, q.tie) {
                    *q = now;
                }
            }
        }
    }
    let Ok(mut edge) = EdgeName::parse(name) else { return Now::Kept };
    let mut parts = Parts { numbers, states, depth, changed: false, lost: None };
    edge.faces.iter_mut().for_each(|f| parts.face(f, 0));
    if let Some(lost) = parts.lost {
        return lost;
    }
    if !parts.changed {
        return Now::Kept;
    }
    edge.faces.sort_by_cached_key(ToString::to_string);
    Now::Named(edge.to_string())
}

/// A design's timeline, evaluated as far as it is asked for, whatever its history marker: a
/// reference after the marker was saved in the model just before its own feature all the same.
struct Timeline {
    doc: Document,
    model: Model,
    reached: Option<usize>,
}

impl Timeline {
    fn new(doc: Document) -> Timeline {
        Timeline { doc, model: Model::new(), reached: None }
    }

    /// The model just before feature `index` (at the end past the last).
    fn before(&mut self, index: usize) -> Arc<ModelState> {
        if self.reached != Some(index) {
            self.doc.marker = (index < self.doc.features.len()).then_some(index);
            self.model.evaluate(&self.doc);
            self.reached = Some(index);
        }
        match self.doc.features.get(index) {
            Some(f) => self.model.state_before(f.id),
            None => self.model.state(),
        }
    }

    /// The bodies of the model before `index`, by name, that a failing feature may have left other
    /// than they were: those it would have changed, and those later features made of them.
    fn spoilt(&self, index: usize) -> BTreeSet<String> {
        let mut spoilt = BTreeSet::new();
        for (r, feature) in self.model.results.iter().zip(&self.doc.features).take(index) {
            if r.error.is_none() && spoilt.is_empty() {
                continue;
            }
            let reached = self.reach(feature, &r.state);
            if r.error.is_some() || reached.iter().any(|name| spoilt.contains(name)) {
                spoilt.extend(reached);
                spoilt.extend(r.state.bodies.iter().filter(|b| b.feature == feature.id).map(|b| b.name.clone()));
            }
        }
        spoilt
    }

    /// The bodies of `state` that `feature` may read or change: those its record names, and,
    /// unless it says which body it is on, all in its component.
    fn reach(&self, feature: &crate::Feature, state: &ModelState) -> Vec<String> {
        fn names<'v>(v: &'v Value, out: &mut BTreeSet<&'v str>) {
            match v {
                Value::String(s) => {
                    out.insert(s);
                }
                Value::Array(a) => a.iter().for_each(|v| names(v, out)),
                Value::Object(o) => o.values().for_each(|v| names(v, out)),
                _ => {}
            }
        }
        let record = serde_json::to_value(feature).unwrap_or_default();
        let mut named = BTreeSet::new();
        names(&record, &mut named);
        let (everything, one) = (named.contains("*"), record.get("body").is_some_and(Value::is_string));
        let reached =
            |b: &&ModelBody| everything || named.contains(b.name.as_str()) || (!one && self.doc.model_body_component(b) == feature.component);
        state.bodies.iter().filter(reached).map(|b| b.name.clone()).collect()
    }

    fn known(&self, id: u64) -> Option<Arc<ModelState>> {
        self.model.result(id).map(|_| self.model.state_before(id))
    }
}

/// Bring every numbered reference in the design of this text, and in its drawings, to today's
/// names, the design having been saved by a build that numbered as one of `numberings` says (one of
/// [`NUMBERINGS`]). Gives the text rewritten, or `None` where nothing in it changes.
pub(crate) fn follow(text: &str, numberings: &[Numbering]) -> crate::Result<Option<String>> {
    let set = NUMBERINGS.iter().position(|set| *set == numberings);
    let set = set.ok_or_else(|| crate::DocError::Invalid("a format step gives numberings that are not listed".into()))?;
    READING.with(|r| r.borrow_mut().followed = true);
    bring_up_to_date(text, Pass::All(set))
}

/// Look again for the names in the design of this text, and in its drawings, that were left waiting
/// when it opened before ([`Marked::Waiting`]). Gives the text as [`follow`] does.
///
/// Also for the faces a build marked to be picked again after looking for them on the wrong body
/// ([`Pass::Lost`]).
pub(crate) fn look_again(text: &str) -> crate::Result<Option<String>> {
    if followed() {
        return Ok(None);
    }
    let found = bring_up_to_date(text, Pass::Lost)?;
    let looked = bring_up_to_date(found.as_deref().unwrap_or(text), Pass::Waiting)?;
    Ok(looked.or(found))
}

/// `read`, which reads a design holding one feature alone (a script step's), with the feature's
/// references left as they are: no feature they are on is in that design, so nothing there says what
/// they are today, and nothing looks again in the design the step goes into.
pub fn keeping_references<T>(read: impl FnOnce() -> T) -> T {
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            KEPT.with(|kept| kept.set(self.0));
        }
    }
    let _before = Before(KEPT.with(|kept| kept.replace(true)));
    read()
}

fn bring_up_to_date(text: &str, pass: Pass) -> crate::Result<Option<String>> {
    if KEPT.with(std::cell::Cell::get) {
        return Ok(None);
    }
    let Some(mut design) = DesignText::read(text) else { return Ok(None) };
    let mut drawings = READING.with(|r| std::mem::take(&mut r.borrow_mut().drawings));
    let mut warnings = Vec::new();
    let evaluated = rewrite(text, &mut design, &mut drawings, pass, &mut warnings);
    READING.with(|r| {
        let mut r = r.borrow_mut();
        r.drawings = drawings;
        r.warnings.append(&mut warnings);
    });
    if let Some(model) = evaluated? {
        crate::UpgradeEvaluation::hand_on(model);
    }
    if design.changed { design.text("").map(Some) } else { Ok(None) }
}

/// The names of `design`, the parts of `text`, and of `drawings` that `pass` takes, brought to
/// today's. Gives the evaluation it made, if any.
fn rewrite(
    text: &str,
    design: &mut DesignText<'_>,
    drawings: &mut [Drawing],
    pass: Pass,
    warnings: &mut Vec<String>,
) -> crate::Result<Option<Model>> {
    let mut holding: Vec<usize> = Vec::new();
    for (i, part) in design.features.iter().enumerate() {
        let attached = pass == Pass::All(0) && part.contains("\"anchor\"") && part.contains(":face:");
        if attached || (may_hold(part, pass) && holds(&DesignText::value(part)?, pass, |v, f| visit_feature(v, &[], f))) {
            holding.push(i);
        }
    }
    // A solidcore of today's names, whose walls may have been in pieces that scx has whole. Never
    // when a name that waited is looked for again: the model that tells is gone with the first save.
    let told = pass == Pass::All(0) && READING.with(|r| r.borrow().version) > LAST_BEFORE_WHOLE_TAPERS;
    let saved = told.then(crate::render_resources::container_pieces).flatten();
    // Everything beside the timeline is on the finished model.
    let mut sections: Vec<String> = Vec::new();
    for (k, part) in &design.fields {
        if !(pass != Pass::Lost && beside_timeline(k) && may_hold(part, pass)) {
            continue;
        }
        // A field too large to look through is none a design has (`format::feature_budget`): it
        // stays as it was saved, and the design opens.
        let Ok(v) = DesignText::value(part) else { continue };
        if holds(&v, pass, |v, f| visit_section(v, k, &mut |_, s| f(s))) {
            sections.push(k.clone());
        }
    }
    // The drawings that hold such a name, by their place among the design's.
    let mut drawn: Vec<usize> = Vec::new();
    for (i, d) in drawings.iter_mut().enumerate() {
        let mut found = false;
        visit_drawing(d, &mut |s| found |= pass.takes(s.name).is_some());
        if found && pass != Pass::Lost {
            drawn.push(i);
        }
        if let (Pass::All(_), Some(newer)) = (pass, &d.newer_file)
            && newer.unread_holds(numbered)
        {
            warnings.push(format!(
                "{}: what a newer SolidCraft saved in it may name edges or faces by the numbers another build gave them, and is kept as it was",
                d.name
            ));
        }
    }
    if matches!(pass, Pass::All(_)) {
        // The numbers the linked design gave its faces: this design cannot say what they are today.
        for part in design.features.iter().filter(|part| part.contains("link_faces") && may_hold(part, pass)) {
            let f = DesignText::value(part)?;
            let mut names = f.get("link_faces").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_array).flatten();
            if names.any(|n| n.as_str().is_some_and(numbered)) {
                warnings.push(format!(
                    "{}: some faces of this linked design are told apart by numbers another build gave them. Updating the link can move what refers \
                     to those faces to another piece: check it after an update",
                    f.get("name").and_then(Value::as_str).unwrap_or("linked design")
                ));
            }
        }
    }
    if holding.is_empty() && sections.is_empty() && drawn.is_empty() {
        return Ok(None);
    }
    // Deserialize directly: calling the public reader here would reenter upgrades. What reading marks
    // once the steps are done (the old names of caps, a mesh's parts kept apart) is marked here too:
    // the names are looked for on the bodies the design will have.
    let (version, applied) = READING.with(|r| {
        let r = r.borrow();
        (r.version, r.applied.clone())
    });
    let Ok(mut doc) = crate::format::typed_for_upgrade(text, version, applied.as_deref()) else {
        // A face marked to be picked again stays so.
        if pass != Pass::Lost {
            wait_all(design, drawings, pass, warnings)?;
        }
        return Ok(None);
    };
    // A container keeps its imports' files beside the design: without them no import builds here,
    // and every name on one would wait for ever.
    crate::render_resources::give_imports(&mut doc);
    let first_suppressed = doc.features.iter().position(|f| f.suppressed);
    let rolled_back = doc.marker;
    let end = doc.features.len();
    let numbers: HashMap<Numbering, Numbers> = NUMBERINGS
        .iter()
        .enumerate()
        .filter(|(set, _)| !matches!(pass, Pass::All(only) if only != *set))
        .flat_map(|(_, set)| set.iter())
        .map(|&n| (n, Numbers { former: Former::of(n), indexes: RefCell::default() }))
        .collect();
    let lifted: RefCell<Option<Timeline>> = RefCell::default();
    let mut own = Timeline::new(doc);
    let conversions = Conversions::default();
    let mut learnt = 0;
    let mut stops = holding;
    if !sections.is_empty() || !drawn.is_empty() {
        stops.push(end);
    }
    for index in stops {
        let state = own.before(index);
        // Named in history order, so a body's operands are named before it, never deep in a
        // recursion back through the history.
        for r in own.model.results.iter().take(index).skip(learnt) {
            for b in &r.state.bodies {
                numbers.values().for_each(|n| n.former.learn(b));
            }
        }
        learnt = index;
        let others = || {
            let mut out = Vec::new();
            if first_suppressed.is_some_and(|i| i < index) {
                let mut lifted = lifted.borrow_mut();
                let all = lifted.get_or_insert_with(|| {
                    let mut doc = own.doc.clone();
                    doc.features.iter_mut().for_each(|f| f.suppressed = false);
                    Timeline::new(doc)
                });
                out.push(all.before(index));
                all.model.results.iter().flat_map(|r| &r.state.bodies).for_each(|b| numbers.values().for_each(|n| n.former.learn(b)));
            }
            if index == end
                && let Some(last) = rolled_back.and_then(|m| m.checked_sub(1)).and_then(|m| own.model.results.get(m))
            {
                out.push(last.state.clone());
            }
            out
        };
        let known = |id: u64| own.known(id);
        let spoilt: RefCell<HashMap<usize, BTreeSet<String>>> = RefCell::default();
        let failing = |of: Option<u64>, b: &ModelBody| {
            let to = of.and_then(|id| own.doc.features.iter().position(|f| f.id == id)).unwrap_or(index);
            spoilt.borrow_mut().entry(to).or_insert_with(|| own.spoilt(to)).contains(&b.name)
        };
        let states = States { own: &state, others: &others, before: &known, failing: &failing };
        // Each body as the assembled design names it: its own name, and its frame there.
        let placed_in = |st: &ModelState| {
            let all = own.doc.placed_bodies(st).into_iter();
            all.filter_map(|(name, i, _, _, m)| Some((name, (st.bodies.get(i)?.name.clone(), m)))).collect::<HashMap<_, _>>()
        };
        let (now, then) = (std::cell::OnceCell::new(), std::cell::OnceCell::new());
        let placed = |name: &str| -> Option<&(String, crate::Mat)> {
            let then = || then.get_or_init(|| others().iter().flat_map(|st| placed_in(st)).collect::<HashMap<_, _>>());
            now.get_or_init(|| placed_in(&state)).get(name).or_else(|| then().get(name))
        };
        let mut changed = false;
        let doc = &own.doc;
        let ids = (doc.features.get(index), index.checked_sub(1).and_then(|i| doc.features.get(i)));
        let seams = match (saved.as_deref(), ids) {
            (Some(saved), (Some(blend), Some(before))) => Some(Seams { saved, blend: blend.id, before: before.id, found: RefCell::default() }),
            _ => None,
        };
        // What a design holds is numbered in the order it is made, and a number is not used again.
        let gone_since = |maker: u64| {
            let last = doc.features.get(index).map_or(doc.next_id, |f| f.id);
            let held: BTreeSet<u64> = doc.item_ids().filter(|id| *id > maker && *id < last).collect();
            last.saturating_sub(maker) > 1 + held.len() as u64
        };
        let places = Places::of(doc);
        // Whether the feature is a round or chamfer that does not run on past the piece picked.
        let along_piece = std::cell::Cell::new(false);
        let asks_where = doc.features.get(index).is_some_and(|f| f.kind.asks_where_a_face_lies());
        // The names the feature has from before format 52 of the caps of two-sided extrudes: the
        // number of one says which cap it is, the lower first ([`crate::old_cap_names`]).
        let old_caps: Vec<String> = doc.features.get(index).map(|f| f.old_cap_names.clone()).unwrap_or_default();
        // An extrude that is suppressed has its caps with everything switched on.
        let two_caps = |part: &str| {
            let in_state = |st: &ModelState| st.bodies.iter().any(|b| shares_cap_name(b, part));
            in_state(&state) || others().iter().any(|st| in_state(st))
        };
        let names_old_cap = |name: &str| {
            !old_caps.is_empty()
                && split_top_level_bars(strip_edge_number(name)).into_iter().any(|part| old_caps.iter().any(|old| old == part) && two_caps(part))
        };
        // The names with a number first: a pick of the wall's own name is a seam's piece beside one.
        let beside = std::cell::Cell::new(false);
        let mut one = |what: &str, s: Saved<'_>| {
            let seams = seams.as_ref().filter(|_| s.chained);
            let certified = s.certified;
            let unsure = |set: usize, bare: &str| set == 0 && !certified && (places.unsure(bare) || conversions.same(&states, doc, bare));
            let taken = if beside.get() { None } else { pass.takes(s.name).filter(|(set, bare)| numbered(bare) || unsure(*set, bare)) };
            if taken.is_none() && !(beside.get() && seams.is_some()) {
                return;
            }
            if pass == Pass::Lost && !s.elsewhere {
                return;
            }
            let numbered = taken.is_some();
            let (set, bare) = taken.unwrap_or((0, s.name.as_str()));
            let bare = bare.to_string();
            // No numbering of pieces: it is given its name of today once the design is evaluated.
            if names_old_cap(&bare) {
                return;
            }
            // The component its part is of; a part that is gone owns no body.
            let component = s.part.map(|part| if part == 0 { Some(0) } else { doc.occurrences.iter().find(|o| o.id == part).map(|o| o.component) });
            let world = s.body.filter(|_| s.frame == Frame::World).map(&placed);
            let body = match world {
                Some(placed) => Some(placed.map_or("", |(name, _)| name.as_str())),
                None => s.body,
            };
            let owner = |b: &ModelBody| {
                body.is_none_or(|o| b.name == o)
                    && s.made_by.is_none_or(|f| b.feature == f)
                    && component.is_none_or(|c| c == Some(doc.model_body_component(b)))
            };
            let frame = |b: &ModelBody, p: Vec3| {
                let to = match s.frame {
                    // A trim's tool in a part that was moved is cut with where it is shown.
                    Frame::Body if s.elsewhere => {
                        let f = doc.features.get(index)?;
                        crate::eval::slot_body_frame(doc, &state, &f.kind, f.component, b).ok()?
                    }
                    Frame::Body => None,
                    Frame::Component => doc.model_body_offset(b).copied(),
                    Frame::World => Some(world??.1),
                };
                match to {
                    Some(m) => crate::mat_inverse(&m).map(|m| crate::apply_point(&m, p)),
                    None => Some(p),
                }
            };
            let pick = Follow { owner: &owner, name: &bare, at: s.at, frame: &frame, own_rules: s.own_rules, seams, gone_since: &gone_since };
            if !numbered {
                if let Some(now) = unnumbered_now(&states, &pick) {
                    (*s.name, changed) = (now, true);
                }
                return;
            }
            if pass == Pass::Lost {
                if let Some(now) = found_elsewhere(&states, &pick, &places) {
                    let to = match s.body {
                        Some(body) => format!(" on {body}"),
                        None => String::new(),
                    };
                    warnings.push(format!("{what}: the face it had lost, `{bare}`, was found again{to} by the point saved with it"));
                    (*s.name, changed) = (now, true);
                }
                return;
            }
            let held: Vec<&Numbers> = NUMBERINGS.get(set).into_iter().flat_map(|set| set.iter()).filter_map(|n| numbers.get(n)).collect();
            let now =
                if unsure(set, &bare) { under_point(&states, &pick, &places, along_piece.get()) } else { follow_name(&held, &states, &pick, 0) };
            // Also where a lookup knew the way from the piece's name to the whole edge.
            if let (Some(seams), Now::Named(name)) = (seams, &now)
                && whole_now(&states, &pick).as_ref() == Some(name)
            {
                seams.found.borrow_mut().insert(strip_edge_piece(&bare));
            }
            // The kernels number the pieces of an edge differently: the point says which was picked.
            let sibling = || pick.at.filter(|_| set == 0 && !certified && !told_face(&bare)).and_then(|_| sibling_at_point(&states, &pick, &now));
            let now = sibling().map_or_else(|| now.clone(), Now::Named);
            // A face whose number says nothing is still the one its point is on.
            let place = set == 0 && !certified && told_face(&bare) && (by_place(&bare) || (asks_where && piece_of_a_blend(&bare)));
            let now = if now == Now::PickAgain && place { under_point(&states, &pick, &places, false) } else { now };
            let now = match now {
                Now::Kept => bare,
                Now::Named(now) => now,
                Now::PickAgain => {
                    warnings.push(format!(
                        "{what}: the saved name `{bare}` no longer says which edge or face it is, as builds numbered them differently: pick it again"
                    ));
                    Marked::Renumbered.mark(&bare)
                }
                Now::Wait => {
                    warnings.push(format!(
                        "{what}: the saved name `{bare}` was numbered by another build, and the part of the design it is on could not be read: \
                         it finds nothing now, and is looked for again when the saved design next opens. Repair what fails before it, or pick it again"
                    ));
                    Marked::Waiting(set).mark(&bare)
                }
            };
            changed |= *s.name != now;
            *s.name = now;
        };
        if index < end {
            let (what, picks) = own.doc.features.get(index).map(|f| (f.name.clone(), faces_at(&f.kind))).unwrap_or_default();
            let (mut turned, mut whole, mut attached) = (false, None, false);
            let in_plane = |plane: &crate::PlaneRef| {
                let crate::PlaneRef::Face { plane, at, anchor: Some(anchor), .. } = plane else { return None };
                let name = &anchor.target.name;
                if of_converted_mesh(name) && !conversions.same(&states, doc, name) {
                    return None;
                }
                let body = state.body(&anchor.target.body).filter(|b| !failing(None, b))?;
                doc.counted_face_in_plane(anchor, doc.features.get(index)?.component, &state, body, (plane, *at))
            };
            design.edit(index, |slot| {
                let held = kept_walls(slot);
                attached = pass == Pass::All(0) && attach_in_saved_planes(slot, &in_plane);
                along_piece.set(slot.as_object().and_then(runs_on) == Some(false));
                // One law along all the pieces of an edge is that edge's, picked once.
                whole = seams.as_ref().and_then(|s| whole_law(slot, &states, s, &gone_since));
                if let (Some(_), Value::Object(o)) = (&whole, &mut *slot) {
                    o.remove("edge_names");
                    for key in ["edges", "edge_refs"] {
                        if let Some(Value::Array(picks)) = o.get_mut(key) {
                            picks.truncate(1);
                        }
                    }
                }
                visit_feature(slot, &picks, &mut |s| one(&what, s));
                if seams.as_ref().is_some_and(|s| !s.found.borrow().is_empty()) {
                    beside.set(true);
                    visit_feature(slot, &picks, &mut |s| one(&what, s));
                }
                if let (Some(whole), Value::Object(o)) = (&whole, &mut *slot) {
                    o.insert("edge_names".into(), vec![whole.clone()].into());
                }
                turned = kept_walls(slot) > held;
            })?;
            if turned {
                warnings.push(older_reader(&what));
            }
            changed |= whole.is_some() || attached;
            if changed && let Some(Ok(mut feature)) = design.features.get(index).map(|part| crate::format::typed_feature(part)) {
                // Marked on the document alone, as reading marks it.
                if let Some(marked) = own.doc.features.get(index) {
                    feature.old_cap_names.clone_from(&marked.old_cap_names);
                    feature.pattern_names_in_order = marked.pattern_names_in_order;
                    keep_marks(&marked.kind, &mut feature.kind);
                }
                if let Some(place) = lifted.borrow_mut().as_mut().and_then(|l| l.doc.features.get_mut(index)) {
                    *place = crate::Feature { suppressed: false, ..feature.clone() };
                }
                if let Some(place) = own.doc.features.get_mut(index) {
                    *place = feature;
                }
            }
            continue;
        }
        let mut turned = false;
        for key in &sections {
            design.edit_fields(|k, _| k == key, &mut |_, section| {
                let held = kept_walls(section);
                visit_section(section, key, &mut one);
                turned |= kept_walls(section) > held;
            })?;
        }
        for (i, d) in drawings.iter_mut().enumerate() {
            if drawn.contains(&i) {
                let what = d.name.clone();
                visit_drawing(d, &mut |s| one(&what, s));
            }
        }
        if turned {
            warnings.push(older_reader("joints"));
        }
    }
    Ok(Some(own.model))
}

/// Names anew each face attachment in `v` whose face a count tells ([`counted`]), where `face` gives
/// the face it is on ([`Document::counted_face_in_plane`]). Gives whether it named any.
fn attach_in_saved_planes(v: &mut Value, face: &dyn Fn(&crate::PlaneRef) -> Option<(String, String)>) -> bool {
    match v {
        Value::Array(a) => a.iter_mut().fold(false, |any, v| attach_in_saved_planes(v, face) || any),
        Value::Object(o) => {
            let told = o.get("anchor").and_then(|a| a.pointer("/target/name")).and_then(Value::as_str);
            if told.is_some_and(counted)
                && let Ok(plane) = serde_json::from_value::<crate::PlaneRef>(Value::Object(o.clone()))
                && let Some((name, target)) = face(&plane)
            {
                if let Some(held) = o.get_mut("name") {
                    *held = name.into();
                }
                if let Some(held) = o.get_mut("anchor").and_then(|a| a.pointer_mut("/target/name")) {
                    *held = target.into();
                }
                return true;
            }
            o.values_mut().fold(false, |any, v| attach_in_saved_planes(v, face) || any)
        }
        _ => false,
    }
}

/// The digests solidcore gave the Convert Mesh features of a design ([`crate::lineage::digests_on_solidcore`]),
/// each worked out once.
#[derive(Default)]
struct Conversions(RefCell<HashMap<u64, Option<[String; 2]>>>);

impl Conversions {
    /// Whether `name` is on faces of converted meshes, each saved on solidcore from the mesh and the
    /// tolerance that its feature has here. An edit of either since makes other faces, and a name
    /// that says what a reduced or repaired mesh was made from goes by that
    /// ([`crate::name_lookup::reconverted_face_on`]).
    fn same(&self, states: &States<'_>, doc: &Document, name: &str) -> bool {
        if !of_converted_mesh(name) {
            return false;
        }
        let Ok(read) = EdgeName::parse(name) else { return false };
        let mut found = false;
        for face in &read.faces {
            let Some((digest, inputs)) = crate::name_lookup::conversion_of(face) else { continue };
            let Some(feature) = face.made_by().filter(|_| inputs.is_none()).map(|f| f.0) else { return false };
            let mut known = self.0.borrow_mut();
            let digests = known.entry(feature).or_insert_with(|| Self::digests(states, doc, feature));
            if !digests.as_ref().is_some_and(|digests| digests.iter().any(|d| d == digest)) {
                return false;
            }
            found = true;
        }
        found
    }

    fn digests(states: &States<'_>, doc: &Document, feature: u64) -> Option<[String; 2]> {
        let crate::FeatureKind::MeshConvert { body, tolerance, method: crate::MeshConvertMethod::Standard, repair: false, .. } =
            &doc.feature(feature)?.kind
        else {
            return None;
        };
        let before = (states.before)(feature)?;
        let (positions, triangles) = before.bodies.iter().find(|b| &b.name == body)?.body.triangle_mesh()?;
        let tolerance = crate::eval::val(&doc.param_values().0, tolerance, crate::expr::Kind::Length).ok()?;
        Some(crate::lineage::digests_on_solidcore(positions, triangles, tolerance))
    }
}

/// The marks reading gives a feature's kind and no step does, of `marked` on `kind`, the same
/// feature read again from its text.
fn keep_marks(marked: &crate::FeatureKind, kind: &mut crate::FeatureKind) {
    use crate::FeatureKind::MeshConvert;
    if let (MeshConvert { parts_apart: true, .. }, MeshConvert { parts_apart, .. }) = (marked, kind) {
        *parts_apart = true;
    }
}

/// How many between-faces origins in `v` say themselves which wall gives their z.
fn kept_walls(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.iter().map(kept_walls).sum(),
        Value::Object(o) => {
            usize::from(o.contains_key("face") && o.get("last").and_then(Value::as_bool) == Some(true)) + o.values().map(kept_walls).sum::<usize>()
        }
        _ => 0,
    }
}

/// What an origin that says so ([`crate::joints::FacePick::last`]) means for a build without it.
fn older_reader(what: &str) -> String {
    format!(
        "{what}: a joint origin between two faces now saves which face its direction comes from. A SolidCraft older than this one \
         turns that joint around, and loses the mark if it saves the design: do not save this design there"
    )
}

/// Whether the part of a design under `key` is on the finished model and may hold references. Its
/// drawings are read on their own, and what an earlier step tells of the design is no part of it.
fn beside_timeline(key: &str) -> bool {
    !matches!(key, "features" | "params" | "drawings" | "faces_renumbered" | "patch_edges_kept") && !foreign(key)
}

/// Visit the references of a part of the design beside its timeline, held under `key`, each once,
/// with what to call the record that holds it: a joint, a named origin or a saved selection by
/// its name.
fn visit_section(section: &mut Value, key: &str, f: &mut dyn FnMut(&str, Saved<'_>)) {
    let around = Around { frame: Frame::Component, ..Around::default() };
    let label = |record: &Value, kind: &str| match record.get("name").and_then(Value::as_str) {
        Some(name) if kind.is_empty() => name.to_string(),
        Some(name) => format!("{kind} `{name}`"),
        None => key.to_string(),
    };
    match (key, section) {
        ("assembly", Value::Object(o)) => {
            for part in o.values_mut() {
                let records = match part {
                    Value::Array(records) => records.as_mut_slice(),
                    other => std::slice::from_mut(other),
                };
                for record in records {
                    let what = label(record, "");
                    visit(record, around, &mut |s| f(&what, s));
                }
            }
        }
        ("named_selections", Value::Array(records)) => {
            for record in records {
                let what = label(record, "the named selection");
                let items = record.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut);
                // An item marked `gone` is another body's name by now, and stays gone.
                for item in items.filter(|o| o.get("gone").and_then(Value::as_bool) != Some(true)) {
                    visit_object(item, "", Around { frame: Frame::World, ..Around::default() }, false, &mut |s| f(&what, s));
                }
            }
        }
        ("welds", Value::Array(records)) => {
            for record in records {
                let what = format!("weld {}", record.get("number").and_then(Value::as_u64).unwrap_or_default());
                let picks = record.get_mut("settings").and_then(|s| s.get_mut("picks")).and_then(Value::as_object_mut);
                let picks = picks.into_iter().flat_map(|p| p.values_mut()).filter_map(Value::as_array_mut).flatten().filter_map(Value::as_object_mut);
                picks.for_each(|pick| visit_weld_pick(pick, &mut |s| f(&what, s)));
            }
        }
        // `at` is where the note's label stands, not a point of its bend.
        ("bend_notes", Value::Array(notes)) => {
            for face in notes.iter_mut().filter_map(|n| n.get_mut("face")) {
                visit(face, around, &mut |s| f(key, s));
            }
        }
        (_, Value::Array(records)) => {
            for record in records {
                let what = label(record, "");
                visit(record, around, &mut |s| f(&what, s));
            }
        }
        (_, other) => visit(other, around, &mut |s| f(key, s)),
    }
}

/// Visit the names of a weld's pick: of its face or edge, with the point of it saved beside, and
/// of the two edges of that face a place is kept by, which no point is on.
fn visit_weld_pick(pick: &mut Map<String, Value>, f: &mut dyn FnMut(Saved<'_>)) {
    let body = pick.get("body").and_then(Value::as_str).map(str::to_string);
    let at = pick.get("edge").or_else(|| pick.get("face")).and_then(point);
    let mut one = |name: &mut Value, at: Option<Vec3>| {
        if let Value::String(name) = name {
            f(Saved {
                name,
                body: body.as_deref(),
                at,
                made_by: None,
                frame: Frame::World,
                part: None,
                own_rules: false,
                chained: false,
                certified: false,
                elsewhere: false,
            });
        }
    };
    if let Some(name) = pick.get_mut("name") {
        one(name, at);
    }
    let edges = pick.get_mut("from_edges").and_then(|e| e.get_mut("edges")).and_then(Value::as_array_mut);
    edges.into_iter().flatten().for_each(|name| one(name, None));
}

/// The names `pass` takes, left waiting: the design's record does not read as it stands, so
/// nothing says what they are on, and unread numbers must not be taken for today's.
fn wait_all(design: &mut DesignText<'_>, drawings: &mut [Drawing], pass: Pass, warnings: &mut Vec<String>) -> crate::Result<()> {
    let mut waiting = 0;
    let mut one = |s: Saved<'_>| {
        if let Some((set, bare)) = pass.takes(s.name) {
            *s.name = Marked::Waiting(set).mark(bare);
            waiting += 1;
        }
    };
    for index in 0..design.features.len() {
        if design.features.get(index).is_some_and(|part| may_hold(part, pass)) {
            design.edit(index, |f| visit_feature(f, &[], &mut one))?;
        }
    }
    design.edit_fields(|key, part| beside_timeline(key) && may_hold(part, pass) && DesignText::value(part).is_ok(), &mut |key, section| {
        visit_section(section, key, &mut |_, s| one(s))
    })?;
    drawings.iter_mut().for_each(|d| visit_drawing(d, &mut one));
    if waiting > 0 {
        warnings.push(format!(
            "{waiting} saved edge or face names were numbered by another build, and the design could not be read to look them up: \
             they find nothing now, and are looked for again when the saved design next opens"
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "former_names_tests.rs"]
mod tests;
