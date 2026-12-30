//! The content of a hole callout (W29a, #7605): count, diameter or thread, depth or through,
//! counterbore and countersink, worked out from the model's Hole feature, and its text.
//!
//! - A callout names one hole by persistent ids only ([`HoleRef`]): the Hole feature's id and,
//!   for a hole drilled at sketch points, the point's id. Never a face index or a nearest point.
//! - It resolves to one of four outcomes ([`Resolution`]): resolved, suppressed (the feature is
//!   suppressed), failed (the feature did not evaluate, or a later feature removed its hole) or
//!   lost (the feature or the point is gone). A lost callout keeps its ids and is never moved to
//!   another hole. An id below the design's id counter that names no feature and nothing else
//!   reads as lost; an id the design never gave, or one of a component, folder, canvas or other
//!   item that is not a feature, is an error. A point the feature doesn't drill is lost, since a
//!   callout can't tell a deleted point from one that was never there.
//! - The numbers (diameter, depth, thread, form) come from the feature record, evaluated with
//!   the design's parameters as the model evaluates it, so the callout follows edits. A print
//!   allowance (#36051) is in the diameters, as the hole is drilled and its bore checked; a thread
//!   is named by its designation all the same. Only
//!   through or blind is read from the model as it is now, from the hole's own named faces
//!   (`F<id>:bore:…`, or `F<id>:point:<point>:bore:…` at a sketch point): a hole with a depth
//!   is blind while its bore keeps a floor on its axis, and through when the depth reaches past
//!   the material. A hole whose bore is in the model the
//!   feature made but not in the model as it is now was removed by a later feature, and reads as
//!   failed with that reason. A bore whose wall is no longer of the feature's diameter, or whose
//!   flat floor is no longer at its depth, was changed by a later feature that kept its faces'
//!   names (an offset face, a scale), and reads as failed too; a modelled tapped hole's wall may
//!   be at its thread's own size instead, which the thread sets it to before cutting its groove
//!   (`eval_thread.rs`); a drill point's cone and the counterbore or countersink are not checked.
//!   The depth is the feature's, measured from the face the hole starts on, which must still
//!   start it just outside its widest rim: a hole whose start face a later cut, press-pull or
//!   boss moved or covered reads as failed. So does a
//!   through hole with anything of its body on its axis as far as it drills (a later join that
//!   closed it, or a plug across its mouth, which closes its start); a hole a later feature put
//!   material in off its axis, which says where from exact levels along the hole (its start,
//!   inside it, its exit, or its line past the exit); and a hole whose body a later pattern or
//!   mirror copies (not supported yet). Only a later feature that may add material is
//!   looked for in the hole's space: one that only cuts or intersects, a sketch or construction
//!   geometry, cannot. A later `solid.move` of the hole's body is followed, so the hole is
//!   looked for where the move put it, and `start` and `direction` are in the frame of the model
//!   as it is now (of the hole's own component, the same for every placement of it). A body
//!   moved any other way reads as failed.
//! - A tapped hole takes any thread the Hole feature takes (a thread of any series with an
//!   internal side, read by the kernel's thread service: [`crate::tapped_thread`]), by the
//!   service's designation of its size however it was typed (`m8X1` is `M8x1`, the coarse
//!   `M8x1.25` is `M8`), with the tolerance class and hand the feature keeps (`M22x1-6H-LH`,
//!   `1/4-20 UNC-2B-LH`), left where the designation ends in `LH` (`M8x1-LH`), as the feature
//!   cuts it. With its own thread depth, the drill gets a line of its own and the
//!   thread line that depth, both from the face the hole starts on: the feature counts its thread
//!   from below any counterbore or countersink, so the callout adds that recess. A thread that
//!   reaches the floor of a blind hole is one line.
//! - A hole in sheet metal reads as failed, not supported yet: the sheet is rebuilt from its own
//!   record with the hole in it, so no face is named after the hole.
//! - `count` is the feature's holes that cut material (a sketch point off the part, or over a
//!   hole already there, is no hole), and with them the copies that later Patterns and Mirrors of
//!   the feature made and that read as this hole does: each copy is read from the faces of its own
//!   bore (named after the feature, with the copy's mark), once where copies land on one hole,
//!   not at all where a copy found no material. A copy of another diameter, or through where this
//!   is blind, or blind to another depth (below its own start face), or whose depth can't be read
//!   (a rim on two faces), or that only cuts the part's edge or another bore (a wall, a
//!   counterbore's too, that is not a whole cylinder), is not counted: `unlike` says how many. Bores
//!   (a counterbore's too) that run into each other (centres closer than their radii together,
//!   tangent ones included) are one cut, so the callout reads as failed. Two blind holes on one
//!   axis, or on parallel axes, are two where they share no stretch of it (drilled from opposite
//!   faces). A blind copy's depth is read from its own faces and the faces beside them (a torus
//!   too, where the axis meets its tube), so the work grows with the copies, not their square. The
//!   extent is this hole's. One feature can drill through on one hole and blind on another (a
//!   stepped part), so `6×` does not say the feature's own six share it.
//! - The text: lengths through the shared length formatter ([`crate::display_units`]) and the
//!   diameter sign dimensions use, as a dimension's are; a length that would round to 0 takes the
//!   decimals that show its first significant digit. An angle in degrees with decimals of its own.
//!   The words in the drawing's content language. Nothing is read from a view, and nothing is
//!   saved.
//!
//! Holes made by other features, and the copies a pattern or a mirror makes of a hole's body, are
//! not supported yet: a hole whose body is copied, or one a later Pattern of picked faces copies
//! (its copies' faces aren't named after the hole), reads as failed, not supported yet.

use cad_geom::det::DetMath;
use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_feature_holes::ops::bore_copies;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::PointClass;
use solidcraft_kernel::affine;

use crate::display_units::{DecimalMarker, NumberFormat};
use crate::expr::{Kind, Value};
use crate::thread_forms::ThreadHand;
use crate::tolerance::{DIAMETER_SIGN, DimensionStyle, DimensionValue, Repeat, Role, Tolerance, TolerancePresentation, format_dimension};
use crate::{DocError, Document, Feature, FeatureKind, HoleKind, Mat, Model, ModelState, Operation, Result, display_units};

/// The decimals a callout's numbers get unless asked for others: the one default dimensions take
/// too, so a callout and a dimension on one sheet read alike.
pub use super::dimension::DEFAULT_DECIMALS;
/// The most decimals a callout's numbers take: as many as a dimension's.
pub use super::dimension::MAX_DECIMALS;

/// The most bytes of a sketch point id a callout takes.
pub const MAX_POINT_BYTES: usize = 256;
/// The longest word a through hole's line may end with, in bytes.
pub const MAX_WORD_BYTES: usize = 64;
/// The most holes one Hole feature drills (as the feature itself takes).
const MAX_HOLES: usize = 10_000;
/// The largest length or diameter a callout shows, in millimetres.
const MAX_LENGTH_MM: f64 = 1e9;

/// One hole, by persistent ids.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoleRef {
    /// The Hole feature's id.
    pub feature: u64,
    /// Its sketch point id, for a hole drilled at sketch points; `None` for a hole placed by position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<String>,
}

/// What a callout's reference comes to.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Resolution {
    Resolved {
        callout: HoleCallout,
    },
    /// The feature is suppressed.
    Suppressed,
    /// The feature did not evaluate.
    Failed {
        reason: String,
    },
    /// The feature or the point is gone.
    Lost {
        reason: String,
    },
}

/// A resolved hole callout: what the feature drills there, in millimetres and radians.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HoleCallout {
    /// How many holes the callout counts: the feature's own that cut material, and the copies later Patterns and
    /// Mirrors of the feature make that read as this one does (same diameter, through or blind
    /// to the same depth). A copy that lands on a counted hole, or on no material, is no hole.
    pub count: usize,
    /// How many copies of the hole later Patterns and Mirrors made that read otherwise (another
    /// diameter, through where this is blind, blind to another depth): they are not in `count`.
    #[serde(skip_serializing_if = "is_zero")]
    pub unlike: usize,
    /// The drilled diameter (for a tapped hole, the tap drill).
    pub diameter: f64,
    /// The thread of a tapped hole by its standard designation (`M8`, `M8x1`, `1/4-20 UNC`,
    /// `G 1/4`), shown in place of the diameter with its class and hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// The tapped thread's tolerance class as the feature keeps it (`6H`, `2B`), when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_class: Option<String>,
    /// The tapped thread's hand, right or left, as the feature cuts it (left where its designation
    /// ends in `LH`): present with `thread`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hand: Option<ThreadHand>,
    /// The thread's depth when the feature gives it one, from the face the hole starts on as the
    /// drill depth is: the feature's own thread depth (from where the thread starts) plus any
    /// counterbore depth or countersink depth above it. Without one, the thread runs the hole's
    /// length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_depth: Option<f64>,
    pub extent: Extent,
    pub form: Form,
    /// Where the hole starts: on the face it is drilled into, in the frame of the model as it is
    /// now (after a later `solid.move` of its body) and of the hole's own component.
    pub start: [f64; 3],
    /// The name of that face, in the model before the hole (empty when it has none).
    pub start_face: String,
    /// The drilling direction, into the material, in the frame of `start`.
    pub direction: [f64; 3],
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// How far a hole goes.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Extent {
    /// Through the material.
    Through,
    /// To this depth below its start face (to the shoulder of a drill point).
    Blind { depth: f64 },
}

/// The hole's form at its top.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Form {
    Simple,
    /// A drill point at the bottom of a blind hole.
    Drilled {
        tip_angle: f64,
    },
    Counterbore {
        diameter: f64,
        depth: f64,
    },
    Countersink {
        diameter: f64,
        angle: f64,
    },
}

/// How a callout's text is written: the drawing's length unit and content language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextStyle {
    /// A length unit of the expression unit table (`mm`, `in`, `yd`, …), as a drawing fixes it.
    pub units: String,
    pub decimals: u8,
    /// The drawing's content language, a BCP 47 tag.
    pub language: String,
    /// Where the count of holes alike goes.
    pub count: CountPlace,
    /// The decimal mark its numbers print with: the drawing's, as its dimensions' (#22084).
    pub marker: DecimalMarker,
    /// The word a through hole's line ends with, in the content language (`THRU`, `DURCH`): the
    /// drawing message the engine reads in `language`, as a drawing's other printed words.
    pub through: String,
}

/// One length in a callout (#43555). Deviations are in millimetres, as on a dimension. Only the
/// feature supplies the nominal. Without a decimals setting the callout's own precision applies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeasurementStyle {
    pub decimals: Option<u8>,
    pub tolerance: Option<super::dimension::DimensionTolerance>,
}

/// Styles follow named measurements, even when a thread adds a line or a recess changes shape.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measurements {
    pub pilot_diameter: Option<MeasurementStyle>,
    pub counterbore_diameter: Option<MeasurementStyle>,
    pub counterbore_depth: Option<MeasurementStyle>,
}

impl Measurements {
    /// Check even a setting for a measurement absent from the current hole.
    pub fn validate(&self) -> Result<()> {
        for (name, setting) in self.settings() {
            let Some(setting) = setting else { continue };
            if setting.decimals.is_some_and(|n| n > MAX_DECIMALS) {
                return Err(DocError::Invalid(format!("{name} decimals are 0 to {MAX_DECIMALS}")));
            }
            if let Some(tolerance) = &setting.tolerance {
                tolerance.validate(false).map_err(|why| DocError::Invalid(format!("{name}: {why}")))?;
                if matches!(tolerance, super::dimension::DimensionTolerance::Limits { .. }) {
                    return Err(DocError::Invalid(format!("{name} needs deviations from the hole's nominal, not fixed limits")));
                }
            }
        }
        Ok(())
    }

    fn settings(&self) -> [(&'static str, Option<&MeasurementStyle>); 3] {
        [
            ("pilot_diameter", self.pilot_diameter.as_ref()),
            ("counterbore_diameter", self.counterbore_diameter.as_ref()),
            ("counterbore_depth", self.counterbore_depth.as_ref()),
        ]
    }

    /// What is left after the lengths the callout actually shows have taken their settings.
    pub fn unused_warnings(&self) -> Vec<String> {
        self.settings()
            .into_iter()
            .filter(|(_, setting)| setting.is_some_and(|s| s.decimals.is_some() || s.tolerance.is_some()))
            .map(|(name, _)| format!("{name} is absent from the callout. Its settings were not applied."))
            .collect()
    }
}

/// Where a callout writes how many holes it describes, when more than one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CountPlace {
    /// Before the first line, `2× ⌀6 THRU` (ISO 129-1).
    #[default]
    Before,
    /// After the first line, `⌀6 THRU (x2)`.
    After,
}

impl CountPlace {
    /// Whether it is the default, before.
    pub fn is_before(&self) -> bool {
        *self == CountPlace::Before
    }
}

impl TextStyle {
    /// Refuses an unknown unit, too many decimals or a malformed language tag.
    pub fn validate(&self) -> Result<()> {
        if !super::is_length_unit(&self.units) {
            let unit: String = self.units.chars().take(32).collect();
            return Err(DocError::Invalid(format!("unknown length unit `{}` (such as mm or in)", unit.escape_debug())));
        }
        if self.decimals > MAX_DECIMALS {
            return Err(DocError::Invalid(format!("decimals are 0 to {MAX_DECIMALS}")));
        }
        if !super::is_language_tag(&self.language) {
            return Err(DocError::Invalid("the language is not a BCP 47 tag (such as `en` or `de-DE`)".into()));
        }
        if self.through.trim().is_empty() || self.through.len() > MAX_WORD_BYTES || self.through.chars().any(char::is_control) {
            return Err(DocError::Invalid(format!("a through hole's word is 1 to {MAX_WORD_BYTES} bytes, without control characters")));
        }
        Ok(())
    }
}

impl HoleRef {
    /// Refuses a point id that is empty, too long or holds control characters.
    pub fn validate(&self) -> Result<()> {
        if let Some(p) = &self.point
            && (p.is_empty() || p.len() > MAX_POINT_BYTES || p.chars().any(char::is_control))
        {
            return Err(DocError::Invalid(format!("a sketch point id is 1 to {MAX_POINT_BYTES} bytes, without control characters")));
        }
        Ok(())
    }
}

/// The callout of the hole `hole` names, in the design `doc` evaluated as `model`.
pub fn resolve(doc: &Document, model: &Model, hole: &HoleRef) -> Result<Resolution> {
    hole.validate()?;
    let Some(f) = doc.feature(hole.feature) else {
        if let Some(kind) = other_item(doc, hole.feature) {
            return Err(DocError::Invalid(format!("{} is {kind}, not a Hole feature", hole.feature)));
        }
        // An id the design gave once belonged to something that has since been removed.
        if hole.feature >= 1 && hole.feature < doc.next_id {
            return Ok(Resolution::Lost { reason: format!("feature {} is gone", hole.feature) });
        }
        return Err(DocError::Unknown(format!("feature {}", hole.feature)));
    };
    let FeatureKind::Hole { points, .. } = &f.kind else {
        return Err(DocError::Invalid(format!("not supported yet: hole callouts of {} features (only Hole features have them)", f.kind.base_name())));
    };
    // Which hole of the feature: its point's place among the feature's points.
    let index = match (points, &hole.point) {
        (Some(sp), _) if sp.ids.len() > MAX_HOLES => return Err(DocError::Invalid(format!("a hole needs 1…{MAX_HOLES} points"))),
        (Some(sp), None) if !sp.single => {
            return Err(DocError::Invalid(format!("feature {} drills at {} sketch points: name one with `point`", f.id, sp.ids.len())));
        }
        (Some(sp), point) => {
            let id = match point {
                Some(p) => p,
                None => sp.ids.first().ok_or_else(|| DocError::Invalid("a Single hole needs its sketch point".into()))?,
            };
            let Some(i) = sp.ids.iter().position(|x| x == id) else {
                return Ok(Resolution::Lost { reason: format!("feature {} drills no hole at point `{}`", f.id, id.escape_debug()) });
            };
            let at = |id: &str| point_at(doc, sp.sketch.0, id);
            let Some(target) = at(id.as_str()) else {
                return Ok(Resolution::Lost { reason: format!("point `{}` is gone from sketch {}", id.escape_debug(), sp.sketch.0) });
            };
            // A Single hole drills at its first point only.
            if sp.single && i != 0 {
                let first = sp.ids.first().map(|p| p.escape_debug().to_string()).unwrap_or_default();
                return Ok(Resolution::Lost { reason: format!("feature {} drills only at point `{first}`", f.id) });
            }
            // The feature drills only the points still in its sketch (#8087), each once under its first
            // id (#24862), so its hole is this point's place among those.
            let first = sp.ids.iter().position(|x| at(x.as_str()) == Some(target)).unwrap_or(i);
            let mut drilled = BTreeSet::new();
            sp.ids[..first].iter().filter_map(|x| at(x.as_str())).filter(|p| drilled.insert(*p)).count()
        }
        (None, Some(_)) => return Err(DocError::Invalid(format!("feature {} is placed by position: it takes no `point`", f.id))),
        (None, None) => 0,
    };
    if f.suppressed {
        return Ok(Resolution::Suppressed);
    }
    let own = match model.result(f.id) {
        None => return Ok(Resolution::Failed { reason: "not evaluated".into() }),
        Some(r) if r.skipped => return Ok(Resolution::Failed { reason: "not evaluated: it is after the end of the timeline".into() }),
        Some(r) if r.error.is_some() => return Ok(Resolution::Failed { reason: r.error.clone().unwrap_or_default() }),
        Some(r) => r.state.clone(),
    };
    let (vals, _) = crate::eval::evaluation_values(doc);
    let before = model.state_before(f.id);
    let motion = |body: &str| later_motion(doc, model, &vals, f.id, body);
    let copied = |body: &str| later_body_copy(doc, model, f.id, body);
    let copying = later_feature_copy(doc, model, f.id);
    let face_copied = later_face_copy(doc, model, f.id);
    let may_add = later_may_add(doc, model, f.id, &|_, _| true);
    let lumps = if may_add { join_lumps(doc, model, f.id, &own) } else { Vec::new() };
    // Only a later feature that can have put material within `reach` of the hole's line (through
    // `start` along `direction`, in the model as it is now) can have put any in its space.
    let adds_near = |start: Vec3, direction: Vec3, reach: f64| {
        may_add
            && later_may_add(doc, model, f.id, &|now, was| {
                now.added_since(was).is_none_or(|boxes| boxes.iter().any(|b| line_meets_box(start, direction, reach, b)))
            })
    };
    measure(doc, &vals, &before, &own, &model.state(), f, index, &motion, &copied, &adds_near, copying, face_copied, &lumps)
}

/// Whether the line through `at` along `dir` passes within `reach` of the box `b`: through the
/// box grown by `reach` each way, which holds every point that near it. Anything it cannot
/// decide (a value out of range) passes.
fn line_meets_box(at: Vec3, dir: Vec3, reach: f64, b: &solidcraft_geom::Aabb3) -> bool {
    let (p, d) = ([at.x, at.y, at.z], [dir.x, dir.y, dir.z]);
    let (lo, hi) = ([b.min.x - reach, b.min.y - reach, b.min.z - reach], [b.max.x + reach, b.max.y + reach, b.max.z + reach]);
    if !p.iter().chain(&d).chain(&lo).chain(&hi).all(|v| v.is_finite()) {
        return true;
    }
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for (((p, d), lo), hi) in p.into_iter().zip(d).zip(lo).zip(hi) {
        if d == 0.0 {
            if p < lo || p > hi {
                return false;
            }
            continue;
        }
        let (a, c) = ((lo - p) / d, (hi - p) / d);
        t0 = t0.max(a.min(c));
        t1 = t1.min(a.max(c));
        if t0 > t1 {
            return false;
        }
    }
    true
}

/// The Patterns and Mirrors after feature `id`, as their `features` and `bodies`.
fn later_copiers<'a>(doc: &'a Document, model: &'a Model, id: u64) -> impl Iterator<Item = (&'a [crate::FeatureId], &'a [crate::BodyName])> {
    let from = model.results.iter().position(|r| r.id == id).map_or(model.results.len(), |i| i + 1);
    model.results.iter().skip(from).filter(|r| !r.skipped && r.error.is_none()).filter_map(|r| {
        let g = doc.feature(r.id).filter(|g| !g.suppressed)?;
        match &g.kind {
            FeatureKind::Pattern { features, bodies, .. } | FeatureKind::Mirror { features, bodies, .. } => {
                Some((features.as_slice(), bodies.as_slice()))
            }
            _ => None,
        }
    })
}

/// Whether a feature after feature `id` may have put material where it had none: any but a
/// sketch or construction feature, and one that only cuts or intersects (its tools take
/// material away and add none), evaluated or suppressed. A feature that failed counts as one
/// that may have. Of the others, only those `near` the place in question count: it is given the
/// model just after the feature and just before it.
fn later_may_add(doc: &Document, model: &Model, id: u64, near: &dyn Fn(&ModelState, &ModelState) -> bool) -> bool {
    let Some(i) = model.results.iter().position(|r| r.id == id) else { return true };
    model.results.iter().skip(i + 1).filter(|r| !r.skipped).any(|r| {
        let Some(g) = doc.feature(r.id) else { return true };
        if g.suppressed {
            return false;
        }
        if r.error.is_some() {
            return true;
        }
        let removes = match &g.kind {
            // Copies of features that only remove material remove material.
            FeatureKind::Pattern { features, bodies, components, .. } if bodies.is_empty() && components.is_empty() => {
                copies_only_remove(doc, features)
            }
            FeatureKind::Mirror { features, bodies, .. } if bodies.is_empty() => copies_only_remove(doc, features),
            _ => matches!(crate::eval::feature_op(g).0, Operation::Cut | Operation::Intersect),
        };
        let marks = matches!(g.kind, FeatureKind::Sketch { .. }) || g.kind.is_construction();
        !(removes || marks) && near(&r.state, &model.state_before(r.id))
    })
}

/// Whether every feature a Pattern or Mirror of `features` replays only cuts or intersects (a
/// hole's copies take material away and add none).
fn copies_only_remove(doc: &Document, features: &[crate::FeatureId]) -> bool {
    let sources: Vec<&Feature> = crate::eval::replayed_sources(doc, features)
        .into_iter()
        .filter(|g| !matches!(g.kind, FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. }))
        .collect();
    !sources.is_empty() && sources.iter().all(|g| matches!(crate::eval::feature_op(g).0, Operation::Cut | Operation::Intersect))
}

/// Whether a Pattern or Mirror after feature `id` copies the body `body` its holes are in.
fn later_body_copy(doc: &Document, model: &Model, id: u64, body: &str) -> bool {
    later_copiers(doc, model, id).any(|(_, bodies)| bodies.iter().any(|b| *b == body))
}

/// Whether a Pattern of picked faces after feature `id` copies a face of its holes. A pattern
/// whose picks can't be followed counts as one that does.
fn later_face_copy(doc: &Document, model: &Model, id: u64) -> bool {
    let from = model.results.iter().position(|r| r.id == id).map_or(model.results.len(), |i| i + 1);
    let prefix = format!("F{id}:");
    model.results.iter().skip(from).filter(|r| !r.skipped && r.error.is_none()).any(|r| {
        let Some(g) = doc.feature(r.id).filter(|g| !g.suppressed) else { return false };
        matches!(&g.kind, FeatureKind::Pattern { faces, .. } if !faces.is_empty())
            && crate::eval::takes_face_of(doc, &model.state_before(r.id), &r.state, g, &prefix).unwrap_or(true)
    })
}

/// Whether a Pattern or Mirror after feature `id` replays it (also through a pattern or mirror
/// it replays): its copies are holes of their own, named after the feature.
fn later_feature_copy(doc: &Document, model: &Model, id: u64) -> bool {
    later_copiers(doc, model, id).any(|(features, _)| crate::eval::replayed_sources(doc, features).iter().any(|s| s.id == id))
}

/// The rigid motion the Move features after feature `id` give the body `body`, in order: what
/// carries a place in the model just after `id` to the model as it is now. A Move that copies
/// the body leaves it where it is.
fn later_motion(doc: &Document, model: &Model, vals: &BTreeMap<String, Value>, id: u64, body: &str) -> Result<Mat> {
    let mut m = crate::IDENTITY;
    let Some(i) = model.results.iter().position(|r| r.id == id) else { return Ok(m) };
    for r in model.results.iter().skip(i + 1).filter(|r| !r.skipped && r.error.is_none()) {
        let Some(f) = doc.feature(r.id).filter(|f| !f.suppressed) else { continue };
        let FeatureKind::Move { bodies, copy, .. } = &f.kind else { continue };
        if *copy || !bodies.iter().any(|b| *b == body) {
            continue;
        }
        // Read against the model the Move was evaluated on, so a turn about a picked edge turns
        // where eval turned it. A lost edge was already reported on the Move itself.
        let (t, origin, axis, angle) = crate::eval::move_motion(doc, vals, &model.state_before(r.id), f, &mut None)?;
        m = crate::mat_mul(&crate::rigid(t, origin, axis, angle), &m);
    }
    Ok(m)
}

/// What the id `id`, which names no feature, names instead, if anything: a component or an
/// occurrence, or any item [`Document::next_item_id`] gives ids to.
fn other_item(doc: &Document, id: u64) -> Option<&'static str> {
    let a = &doc.assembly;
    // The kinds that hold an `ObjectId` are asked for the same number (#1017, stage 2).
    let object = crate::ids::ObjectId::numbered(id);
    [
        ("a component", doc.components.iter().any(|c| c.id == id)),
        ("an occurrence", doc.occurrences.iter().any(|o| o.id == id)),
        ("a browser folder", doc.browser_groups.iter().any(|g| g.id == object)),
        ("a timeline folder", doc.timeline_groups.iter().any(|g| g.id == object)),
        ("a canvas", doc.canvases.iter().any(|c| c.id == object)),
        ("a point cloud", doc.point_clouds.iter().any(|c| c.id == object)),
        ("a note", doc.notes.iter().any(|n| n.id == object)),
        ("a joint", a.joints.iter().any(|j| j.id == id)),
        ("a contact set", a.contact_sets.iter().any(|c| c.id == id)),
        ("a motion study", a.studies.iter().any(|s| s.id == id)),
        ("an exploded view", a.exploded.iter().any(|v| v.id == id)),
        ("a rigid group", a.rigid_groups.iter().any(|g| g.id == id)),
        ("a configuration row", doc.configs.rows.iter().any(|r| r.id == id)),
    ]
    .into_iter()
    .find_map(|(kind, is)| is.then_some(kind))
}

/// The index of the point `id` names in the sketch feature `sketch` now, as the Hole's evaluation
/// finds it (#24862); none when it is gone or `sketch` is no sketch.
fn point_at(doc: &Document, sketch: u64, id: &str) -> Option<usize> {
    match doc.feature(sketch).map(|f| &f.kind) {
        Some(FeatureKind::Sketch { sketch, .. }) => sketch.resolve_point(id),
        _ => None,
    }
}

/// Hole `index` of the Hole feature `f`, drilled into `before`, made in `own` (the model just
/// after the feature) and found in `after` (the model as it is now), where `motion` (of the body
/// it is in) carried it. Failed when `after` has no face of that hole there. `may_add`: whether
/// a later feature may have put material within a distance of the hole's line (its start and
/// direction now) ([`later_may_add`]); with none near its space, the space is not measured.
fn measure(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    before: &ModelState,
    own: &ModelState,
    after: &ModelState,
    f: &Feature,
    index: usize,
    motion: &dyn Fn(&str) -> Result<Mat>,
    copied: &dyn Fn(&str) -> bool,
    may_add: &dyn Fn(Vec3, Vec3, f64) -> bool,
    copying: bool,
    face_copied: bool,
    lumps: &[String],
) -> Result<Resolution> {
    let FeatureKind::Hole { diameter, depth, hole, thread, thread_depth, thread_class, hand, modeled, face_as_drawn, to, .. } = &f.kind else {
        return Err(DocError::Invalid("not a hole".into()));
    };
    // Measured as the evaluator drills it: a hole at sketch points in its sketch's frame, meeting
    // each body it cuts where that body is shown (#17623). `frames` holds each such body's frame
    // until the bore is found; the callout gives the hole in the frame of the body it is in.
    let frames = crate::eval::ToolFrames::install(doc, f, before);
    let (before, own) = (crate::eval::targets_as_shown(before, f, &[])?, crate::eval::targets_as_shown(own, f, &[])?);
    let before: &ModelState = &before;
    let (holes, dir, _) = crate::eval::hole_spots(doc, vals, before, f)?;
    if holes.is_empty() || holes.len() > MAX_HOLES {
        return Err(DocError::Invalid(format!("a hole needs 1…{MAX_HOLES} points")));
    }
    let spot = holes.get(index).ok_or_else(|| DocError::Invalid("the hole's point is not drilled".into()))?;
    let (at, bore) = (spot.at, bore_prefix(f.id, spot.point));
    let spots: Vec<Vec3> = holes.iter().map(|spot| spot.at).collect();
    if !(at.is_finite() && dir.is_finite()) {
        return Err(DocError::Invalid("the hole's place is out of range".into()));
    }
    let length = |e: &str, what: &str| -> Result<f64> {
        let v = crate::eval::val(vals, e, Kind::Length)?;
        if !(v.is_finite() && v > 0.0 && v < MAX_LENGTH_MM) {
            return Err(DocError::Invalid(format!("the hole's {what} is not a positive length")));
        }
        Ok(v)
    };
    let angle = |e: &str, what: &str| -> Result<f64> {
        let v = crate::eval::val(vals, e, Kind::Angle)?;
        if !(v.is_finite() && v > 0.0 && v < std::f64::consts::PI) {
            return Err(DocError::Invalid(format!("the hole's {what} is not an angle between 0 and 180°")));
        }
        Ok(v)
    };
    // The sizes it is drilled at, as the bore it is checked against (#36051): with a print
    // allowance, or a bolt given as a text parameter, they are not the saved ones.
    let diameter = length(&crate::eval::hole_diameter(doc, vals, f, diameter)?, "diameter")?;
    // A hole measured from its position (#21556) is called out from the face it enters.
    let shift = crate::eval::hole_measure_shifts(doc, vals, before, f, &holes, dir)?.get(index).copied().unwrap_or(0.0);
    let hole = &crate::eval::hole_kind_shifted(vals, &crate::eval::hole_recess(vals, f, hole)?, shift)?;
    let (form, head_clearance) = match hole {
        HoleKind::Simple => (Form::Simple, 0.0),
        HoleKind::Drilled { tip_angle } => (Form::Drilled { tip_angle: angle(tip_angle, "tip angle")? }, 0.0),
        HoleKind::Counterbore { cb_diameter, cb_depth, tip_angle: _, bridge: _ } => {
            (Form::Counterbore { diameter: length(cb_diameter, "counterbore diameter")?, depth: length(cb_depth, "counterbore depth")? }, 0.0)
        }
        HoleKind::Countersink { cs_diameter, cs_angle, tip_angle: _, head_clearance } => {
            let hc = match head_clearance {
                Some(e) => {
                    let v = crate::eval::val(vals, e, Kind::Length)?;
                    if !(v.is_finite() && (0.0..MAX_LENGTH_MM).contains(&v)) {
                        return Err(DocError::Invalid("the hole's countersink head clearance is not a non-negative length".into()));
                    }
                    v
                }
                None => 0.0,
            };
            (Form::Countersink { diameter: length(cs_diameter, "countersink diameter")?, angle: angle(cs_angle, "countersink angle")? }, hc)
        }
    };
    // Any thread the feature takes, by the thread service's designation of its size however it was
    // typed (ISO 965-1 and ISO 261: `M8x1`, a coarse thread without its pitch, `M8`), with the class
    // and hand the feature keeps. Eval refuses a class the thread doesn't take; a hand-edited file
    // is checked again here, and a hole's thread is never both hands.
    let tapped = thread
        .as_deref()
        .map(crate::tapped_thread)
        .transpose()
        .map_err(|why| DocError::Invalid(format!("the hole's thread is not one a tapped hole takes: {why}")))?;
    let thread_class = match (thread_class, &tapped) {
        (Some(class), Some(tapped)) => {
            tapped.check_tapped_class(class).map_err(DocError::Invalid)?;
            Some(class.clone())
        }
        _ => None,
    };
    // A modelled tapped hole's thread sets the wall to the thread's own size before it cuts the
    // groove (`eval_thread.rs`): to its minor diameter, the middle of the class's limits with a
    // class, else the basic one; the wall left between the turns of the groove is there. A taper
    // thread's hole keeps its drill, as does one of a design saved before then (`face_as_drawn`).
    let sized = match &tapped {
        Some(t) if *modeled && !*face_as_drawn && t.taper.is_none() => t.modelled_crest_diameter(true, thread_class.as_deref()).ok(),
        _ => None,
    }
    .map(|d| d / 2.0);
    // The hand the feature cuts its thread with (`eval_thread.rs`): the one it keeps, left where
    // the designation ends in `LH` (`M8x1-LH`). The designation shown names the size alone, and
    // the text writes the hand after it.
    let hand = match (&tapped, hand) {
        (Some(_), ThreadHand::Both) => return Ok(Resolution::Failed { reason: "a tapped hole's thread is right- or left-hand, never both".into() }),
        (Some(t), _) if t.left_hand => Some(ThreadHand::Left),
        (Some(_), h) => Some(*h),
        (None, _) => None,
    };
    let thread = tapped.map(|t| t.designation);
    let thread_depth = match thread_depth {
        Some(d) if thread.is_some() => Some(length(d, "thread depth")?),
        _ => None,
    };
    // The depth from the start face: as given, or to the To Object.
    let depth = match crate::eval::hole_depth_to(before, &at, dir, crate::eval::hole_to_at(doc, vals, before, f)?.as_ref(), depth)? {
        Some(d) if to.is_none() => Some(length(&crate::eval::hole_depth_shifted(vals, &d, shift, "depth")?, "depth")?),
        Some(d) => Some(length(&d, "depth")?),
        None => None,
    };
    let r = diameter / 2.0;
    // The thread's depth from the start face, as the drill's: the feature's runs from where the
    // thread starts, below any counterbore or countersink, so that recess is added.
    let recess = match form {
        Form::Counterbore { depth, .. } => depth,
        Form::Countersink { diameter: sink, angle } => head_clearance + ((sink - diameter) / 2.0).max(0.0) / (angle / 2.0).det_tan(),
        Form::Simple | Form::Drilled { .. } => 0.0,
    };
    let thread_depth = thread_depth.map(|t| t + recess).filter(|t| t.is_finite());
    // The face it starts on, named in the model before it (where the feature drilled it).
    let start_face = crate::naming::face_names_at(before, &[at]).into_iter().next().unwrap_or_default();
    let Some(made) = bore_floor(&own, &bore, at, dir, (r, sized), depth) else {
        // A sheet is rebuilt from its own record with the hole in it, so the hole's faces aren't
        // named after it.
        let reason = if in_sheet(before, at, dir, r) {
            "not supported yet: hole callouts in sheet metal (the sheet keeps no faces named after the hole)"
        } else {
            "the hole cuts no material"
        };
        return Ok(Resolution::Failed { reason: reason.into() });
    };
    // Where later moves of its body put it, and the feature's other holes with it.
    let frame = crate::eval::tool_frame(&made.body).unwrap_or(crate::IDENTITY);
    drop(frames);
    let m = crate::mat_mul(&motion(&made.body)?, &frame);
    let (start, direction) = (crate::apply_point(&m, at), crate::apply_vector(&m, dir));
    let Some(now) = bore_floor(after, &bore, start, direction, (r, sized), depth) else {
        let holes: Vec<Vec3> = spots.iter().map(|p| crate::apply_point(&m, *p)).collect();
        let reason = if stray_bore(after, f.id, &holes, direction, sized.map_or(r, |s| s.max(r))) {
            "a later feature removed or moved the hole (only a Move of its body is followed)"
        } else {
            "a later feature removed the hole"
        };
        return Ok(Resolution::Failed { reason: reason.into() });
    };
    if now.changed {
        return Ok(Resolution::Failed { reason: "a later feature changed the hole: its diameter or depth no longer is the feature's".into() });
    }
    if copied(&made.body) {
        return Ok(Resolution::Failed { reason: "not supported yet: the copies a pattern or mirror makes of a hole's body are not counted".into() });
    }
    if face_copied {
        return Ok(Resolution::Failed { reason: "not supported yet: the copies a pattern of picked faces makes of the hole are not counted".into() });
    }
    // A modelled thread's groove is cut into the wall, so the faces of a copy are not the bore's
    // alone, and the check below cannot tell the copy's start face: say so.
    if copying && *modeled {
        return Ok(Resolution::Failed {
            reason: "not supported yet: a hole with a modeled thread that a pattern or mirror copies (the thread's cut is not read)".into(),
        });
    }
    // The face the hole starts on still starts it, just outside its widest rim (the counterbore's
    // or countersink's): a later cut, press-pull or boss there keeps the hole's faces at the old
    // depth. A ray along the hole from above the rim, beside a point of the bore's wall or a quarter
    // turn on, meets the start face first among the bodies with the hole's faces (a split hole is in
    // two), as far down as it did just after the hole. It starts twice the rim's radius up, above a
    // start face curved round the hole (a hole in a cylinder). One such place is enough, since the
    // depth is from that face: a later hole or step may take it away on another side of the rim.
    // Where the kernel can't place a point in the wall, any direction across the hole does.
    let rim = match form {
        Form::Counterbore { diameter, .. } | Form::Countersink { diameter, .. } => diameter / 2.0,
        Form::Simple | Form::Drilled { .. } => 0.0,
    }
    .max(r);
    let rim = rim + 1e-3 * (1.0 + rim);
    let start_hit = |st: &ModelState, from: Vec3, along: Vec3| {
        first_face(st, &bore, &[], from, along).filter(|(_, name)| !start_face.is_empty() && *name == start_face).map(|(hit, _)| hit)
    };
    let mut beside = made
        .outward
        .or_else(|| Plane::from_normal(at, dir).map(|across| across.x))
        .into_iter()
        .filter_map(|u| affine::frame_axes(dir.into(), u.into()).ok())
        .flat_map(|[across, out]| [out, across].map(Vec3::from).into_iter().flat_map(|u| [u, -u]))
        .map(|out| at + out * rim - dir * (2.0 * rim))
        .filter_map(|from| start_hit(&own, from, dir).map(|hit| (from, hit)))
        .peekable();
    if beside.peek().is_none() {
        return Ok(Resolution::Failed { reason: "could not check the face the hole starts on: it is not just outside the hole's rim".into() });
    }
    let still = beside
        .any(|(from, hit)| start_hit(after, crate::apply_point(&m, from), direction).is_some_and(|now| (now - hit).abs() <= 1e-4 * (1.0 + hit)));
    if !still {
        return Ok(Resolution::Failed { reason: "a later feature moved or covered the face the hole starts on".into() });
    }
    // The copies later Patterns and Mirrors made of the feature's holes, each a hole where it
    // found material: counted when it reads as this one, apart when it does not. Read before the
    // checks of material in the hole's way below, which bores that run into each other leave
    // meaningless.
    let copies = if copying {
        match count_copies(after, f.id, start, direction, r) {
            Ok(copies) => copies,
            Err(why) => {
                return Ok(Resolution::Failed { reason: format!("the copies a pattern or mirror makes of the hole could not be read: {why}") });
            }
        }
    } else {
        Copies::default()
    };
    let extent = match depth {
        Some(depth) if now.floor => Extent::Blind { depth },
        _ => Extent::Through,
    };
    // A through hole has nothing of its body on its axis, as far as it drills (through all, or
    // its depth): a later feature closed it or put material in its way.
    let below = 1e-3 * (1.0 + r);
    // The ray starts just below the start, in the hole's mouth: material there (a plug across
    // the mouth) closes the hole at its start, and the ray, starting inside it, would read its
    // far face as the hole's depth.
    let mouth = start + direction * below;
    // The hole's space reaches `wide` from its line (the counterbore's or countersink's rim, a
    // slice across the mouth), less a hair: material farther off is none of it.
    let wide = match form {
        Form::Counterbore { diameter, .. } | Form::Countersink { diameter, .. } => diameter / 2.0,
        Form::Simple | Form::Drilled { .. } => 0.0,
    }
    .max(r);
    // The reach is the rim plus twice the hair the point tests use (`below`), so a box that
    // touches the space anywhere is always measured; a wider reach only measures more.
    let may_add = may_add(start, direction, wide + 2e-3 * (1.0 + wide));
    // The bore was empty just after the feature, so with no later feature adding material the
    // mouth is not in material and nothing is read (the exact point test is left out).
    if may_add
        && matches!(extent, Extent::Through)
        && bore_bodies_and(after, &bore, lumps)
            .iter()
            .any(|b| matches!(b.body.classify_point(mouth), Ok(PointClass::Inside | PointClass::OnBoundary)))
    {
        return Ok(Resolution::Failed { reason: Filled::Start.reason().into() });
    }
    if matches!(extent, Extent::Through)
        && let Some((hit, _)) = first_face(after, &bore, lumps, start + direction * below, direction)
        && depth.is_none_or(|depth| hit + below < depth)
    {
        let deep = hit + below;
        return Ok(Resolution::Failed {
            reason: format!("a later feature closed the hole or put material on its axis: it is now blind, {deep:.2} mm deep"),
        });
    }
    // Material a later feature put across the mouth, in the counterbore's space or in the bore, off
    // the axis the rays above run on, is a lip or a web the callout's depth does not describe. It
    // comes after the check above: a through hole closed at its exit by a join is the blind hole
    // that check names, and the join's material in the hole's way is that same closure.
    let through = matches!(extent, Extent::Through);
    if may_add && let Some(filled) = filled_since(&own, after, &bore, lumps, (at, dir), (start, direction), r, &form, depth, through) {
        return Ok(Resolution::Failed { reason: filled.reason().into() });
    }
    let callout = HoleCallout {
        count: cut_holes(&own, f.id, &holes) + copies.alike,
        unlike: copies.unlike,
        diameter,
        thread,
        thread_class,
        hand,
        thread_depth,
        extent,
        form,
        start: start.into(),
        start_face,
        direction: direction.into(),
    };
    Ok(Resolution::Resolved { callout })
}

/// How many of the feature's `holes` cut material in `own`, the model just after the feature: a
/// hole that cut none (off the part, or where the same hole already is) left no face of its bore,
/// counterbore or countersink.
fn cut_holes(own: &ModelState, id: u64, holes: &[crate::eval::HoleSpot]) -> usize {
    let start = format!("F{id}:");
    let mut faces = BTreeSet::new();
    for b in own.bodies.iter().filter(|b| !b.body.is_mesh()) {
        faces.extend(crate::naming::face_names(b).iter().filter(|n| n.starts_with(&start) && !n.contains('@')).cloned());
    }
    holes
        .iter()
        .filter(|spot| {
            let bore = bore_prefix(id, spot.point);
            let hole = bore.trim_end_matches("bore:");
            // Over a hole already drilled, only the recess is new.
            ["bore", "cbore", "csink"].iter().any(|part| {
                let start = format!("{hole}{part}:");
                faces.range(start.clone()..).next().is_some_and(|n| n.starts_with(&start))
            })
        })
        .count()
}

/// The bore of a hole as a model has it.
struct Bore {
    /// It keeps a floor (blind).
    floor: bool,
    /// The first body it is in.
    body: String,
    /// Its wall is not of the feature's diameter, or its flat floor not at the feature's depth: a
    /// later feature changed it and kept its faces' names (an offset face, a scale).
    changed: bool,
    /// The unit direction from the axis out to a point of its wall, across the axis.
    outward: Option<Vec3>,
}

/// Whether the hole drilled at `at` along `dir` (of radius `r`) starts in a sheet-metal body of
/// `st`.
fn in_sheet(st: &ModelState, at: Vec3, dir: Vec3, r: f64) -> bool {
    let inside = at + dir * (r.min(1.0) * 1e-3);
    st.surface_sheets
        .iter()
        .filter_map(|sh| st.body(&sh.body))
        .any(|b| !b.body.is_mesh() && matches!(b.body.classify_point(inside), Ok(PointClass::Inside)))
}

/// The start of the names of the faces of the bore of feature `id` drilled at `point` (none at a
/// position): `F<id>:bore:`, or `F<id>:<point role>:bore:` at a sketch point, where each point's hole
/// names its faces with its point's role (`F3:point:p2:bore:side:0`).
fn bore_prefix(id: u64, point: Option<&str>) -> String {
    match point {
        Some(p) => format!("F{id}:{}:bore:", crate::eval::hole_point_role(p)),
        None => format!("F{id}:bore:"),
    }
}

/// Whether a face name, after its feature's `F<id>:`, is a bore's: `bore:…`, alone or after a point's
/// role (`point:<id>:` or `point-digest:<hex>:`, which hold no `:` of their own).
pub(crate) fn is_bore_role(role: &str) -> bool {
    let role = match role.strip_prefix("point:").or_else(|| role.strip_prefix("point-digest:")) {
        Some(after) => after.split_once(':').map_or("", |(_, rest)| rest),
        None => role,
    };
    role.starts_with("bore:")
}

/// Whether a body of `st` has a face of a bore of feature `id` that lies on none of the axes of
/// its holes at `holes` (drilled along `dir`, of radius `r`): one of them is somewhere else now.
/// The feature's other holes, still in place, don't count.
fn stray_bore(st: &ModelState, id: u64, holes: &[Vec3], dir: Vec3, r: f64) -> bool {
    let feature = format!("F{id}:");
    let is_bore = |name: &str| name.strip_prefix(feature.as_str()).is_some_and(is_bore_role);
    let on_an_axis = |p: Vec3| {
        holes.iter().any(|at| {
            let along = affine::distance_along((*at).into(), dir.into(), p.into());
            (p - *at - dir * along).len() <= r * 1.001 + 1e-6
        })
    };
    st.bodies.iter().filter(|b| !b.body.is_mesh()).any(|b| {
        let names = crate::naming::face_names(b);
        if !names.iter().any(|n| is_bore(n)) {
            return false;
        }
        let spots = crate::naming::face_spots(b);
        names.iter().zip(spots.iter()).any(|(name, spot)| is_bore(name) && spot.is_some_and(|s| !on_an_axis(s.point)))
    })
}

/// Where material a later feature put in a hole's space sits, along the hole from its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filled {
    /// Across its mouth: it reaches the face the hole starts on.
    Start,
    /// In the hole, clear of its start and of a through hole's exit.
    Inside,
    /// Across part of a through hole's exit: it reaches the exit's farthest point from inside
    /// the hole or from past the exit.
    Exit,
    /// In a through hole's line past its exit, touching none of it.
    PastExit,
    /// Where the material that was already in the hole's line (a through hole past its exit)
    /// leaves the new material's place unread.
    Unread,
}

impl Filled {
    fn reason(self) -> &'static str {
        match self {
            Filled::Start => "a later feature closes part of the hole's start",
            Filled::Inside => "a later feature puts material inside the hole",
            Filled::Exit => "a later feature closes part of the hole's exit",
            Filled::PastExit => "a later feature puts material in the hole's line past its exit",
            Filled::Unread => "a later feature closes part of the hole or puts material inside it or in its line past its exit",
        }
    }
}

/// The bodies of `st` (B-rep) with a face whose name starts with `prefix`.
fn bore_bodies<'a>(st: &'a ModelState, prefix: &str) -> Vec<&'a crate::ModelBody> {
    st.bodies.iter().filter(|b| !b.body.is_mesh() && crate::naming::face_names(b).iter().any(|n| n.starts_with(prefix))).collect()
}

/// The bodies of `st` (B-rep) with a face whose name starts with `prefix`, and the bodies named in
/// `lumps` ([`join_lumps`]).
fn bore_bodies_and<'a>(st: &'a ModelState, prefix: &str, lumps: &[String]) -> Vec<&'a crate::ModelBody> {
    st.bodies
        .iter()
        .filter(|b| !b.body.is_mesh() && (lumps.contains(&b.name) || crate::naming::face_names(b).iter().any(|n| n.starts_with(prefix))))
        .collect()
}

/// The bodies of the final model that are material a later Join added to the hole's own body but
/// that the join left as a lump of its own (a plug meeting a countersink's cone along one circle
/// is split off the body: the hole's faces are in the other lump), by name in the final model.
///
/// Decided by the model's lineage, never by a name or a point: a lump is a body a Join feature
/// produced that was split off a body (`split_from`) made by the same feature as a body of the
/// hole (`feature`), and is not one of the hole's own. A body of its own (operation new) has a
/// feature of its own and no `split_from`, so it is never one, whatever it is called or where it is.
fn join_lumps(doc: &Document, model: &Model, id: u64, own: &ModelState) -> Vec<String> {
    let Some(i) = model.results.iter().position(|r| r.id == id) else { return Vec::new() };
    // The features that made the bodies the hole feature drilled.
    let prefix = format!("F{id}:");
    let drilled = |b: &crate::ModelBody| crate::naming::face_names(b).iter().any(|n| n.starts_with(&prefix));
    let made: Vec<_> = own.bodies.iter().filter(|b| !b.body.is_mesh() && drilled(b)).map(|b| b.feature).collect();
    let is_lump = |b: &crate::ModelBody| !b.body.is_mesh() && b.split_from.is_some() && made.contains(&b.feature);
    let mut joined = false;
    let mut before: &ModelState = own;
    for r in model.results.iter().skip(i + 1).filter(|r| !r.skipped) {
        let Some(g) = doc.feature(r.id).filter(|g| !g.suppressed) else { continue };
        if r.error.is_none() && matches!(crate::eval::feature_op(g).0, Operation::Join) {
            joined |= r.state.bodies.iter().any(|b| is_lump(b) && before.body(&b.name).is_none());
        }
        before = &r.state;
    }
    if !joined {
        return Vec::new();
    }
    model.state().bodies.iter().filter(|b| is_lump(b) && !drilled(b)).map(|b| b.name.clone()).collect()
}

/// How far from the start `at` any point of `bodies` lies, at most: to the farthest corner of
/// each one's exact box (cad-geom's `box_max_distance_to_point`), the farthest of them, so
/// the hole's space followed this far along it leaves none of them out. `None` when no box
/// can be measured.
fn reach_from(bodies: &[&crate::ModelBody], at: Vec3) -> Option<f64> {
    bodies
        .iter()
        .filter_map(|b| b.body.exact_bounds().ok())
        .filter_map(|bb| {
            let corner = |v: Vec3| [v.x, v.y, v.z];
            cad_geom::vector::box_max_distance_to_point(corner(bb.min), corner(bb.max), [at.x, at.y, at.z])
        })
        .filter(|d| d.is_finite())
        .reduce(f64::max)
}

/// The material of `bodies` inside `tools`: each piece of it, and its volume (a failed piece
/// counts as none).
fn common(bodies: &[&crate::ModelBody], tools: &[solidcraft_kernel::Body]) -> (f64, Vec<solidcraft_kernel::Body>) {
    use solidcraft_kernel::BoolOp;
    let (mut total, mut pieces) = (0.0, Vec::new());
    for b in bodies {
        for tool in tools {
            if let Ok(Some(piece)) = solidcraft_kernel::boolean(tool, &b.body, BoolOp::Intersect) {
                total += piece.volume_at(0.0).unwrap_or(0.0).max(0.0);
                pieces.push(piece);
            }
        }
    }
    (total, pieces)
}

/// The space a hole leaves empty, from its start `at` (drilling along `dir`) as far as `run`:
/// the bore of radius `r`, the counterbore or countersink of `form`, and a thin slice above the
/// start across the mouth, drawn a hair (`e`) inside the hole's faces so that its own walls and
/// floor are not in it. Empty when the hole is too small to draw one.
fn hole_space(at: Vec3, dir: Vec3, r: f64, form: &Form, run: f64) -> (Vec<solidcraft_kernel::Body>, f64) {
    let wide = match form {
        Form::Counterbore { diameter, .. } | Form::Countersink { diameter, .. } => diameter / 2.0,
        Form::Simple | Form::Drilled { .. } => 0.0,
    }
    .max(r);
    let e = 1e-3 * (1.0 + wide);
    let top = e;
    if !(wide.is_finite() && run.is_finite() && run > 4.0 * e && r > 2.0 * e) {
        return (Vec::new(), e);
    }
    // The profile in (distance from the axis, height above the start).
    let mut pts: Vec<[f64; 2]> = vec![[0.0, top]];
    match form {
        Form::Simple | Form::Drilled { .. } => pts.push([r - e, top]),
        Form::Counterbore { diameter, depth: cb } => {
            if !(*cb > 2.0 * e && *cb < run) {
                return (Vec::new(), e);
            }
            pts.extend([[diameter / 2.0 - e, top], [diameter / 2.0 - e, e - cb], [r - e, e - cb]]);
        }
        Form::Countersink { diameter, angle } => {
            let sink = ((diameter / 2.0 - r).max(0.0)) / (angle / 2.0).det_tan();
            if !(sink.is_finite() && sink > 2.0 * e && sink < run) {
                return (Vec::new(), e);
            }
            pts.extend([[diameter / 2.0 - e, top], [diameter / 2.0 - e, 0.0], [r - e, -sink]]);
        }
    }
    pts.extend([[r - e, e - run], [0.0, e - run]]);
    (solidcraft_kernel::revolve_about_axis(at, dir, &pts), e)
}

/// How deep below its start `at` (drilling along `dir`) a through hole of radius `r` exits the
/// bodies of `own` (the model just after the hole) that hold it, at its exit's farthest point:
/// the deepest level of their material in a thin sleeve round the bore, `w` wide, followed as
/// far as `reach`. `None` when no sleeve can be drawn or none of it holds material.
fn exit_depth(own: &[&crate::ModelBody], at: Vec3, dir: Vec3, r: f64, w: f64, reach: f64) -> Option<f64> {
    if !(reach.is_finite() && reach > 0.0 && w > 0.0) {
        return None;
    }
    let tools = solidcraft_kernel::revolve_about_axis(at, dir, &[[0.0, w], [r + w, w], [r + w, -reach - w], [0.0, -reach - w]]);
    let (_, pieces) = common(own, &tools);
    pieces
        .iter()
        .filter_map(|p| solidcraft_kernel::levels_along_direction(p, at, dir).ok())
        .map(|[_, high]| high)
        .filter(|h| h.is_finite())
        .reduce(f64::max)
}

/// Whether `after` (the model as it is now, the hole at `to`, moved with its body) has more
/// material in the hole's space than `own` (the model just after the hole feature, the hole at
/// `from`) had, and where it sits. The space runs to the hole's depth, or for a hole with none
/// as far as its bodies reach along it, in either model; `through` is a hole that reads through.
/// The model now is measured first: an open hole has none, and the model before is not read.
#[allow(clippy::too_many_arguments)]
fn filled_since(
    own: &ModelState,
    after: &ModelState,
    prefix: &str,
    lumps: &[String],
    from: (Vec3, Vec3),
    to: (Vec3, Vec3),
    r: f64,
    form: &Form,
    depth: Option<f64>,
    through: bool,
) -> Option<Filled> {
    let (was_bodies, now_bodies) = (bore_bodies(own, prefix), bore_bodies_and(after, prefix, lumps));
    let reach = || match (reach_from(&was_bodies, from.0), reach_from(&now_bodies, to.0)) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let run = depth.or_else(reach)?;
    if prefilter_enabled() && space_clear(&now_bodies, to, r, form, run, through) {
        return None;
    }
    let (tools, e) = hole_space(to.0, to.1, r, form, run);
    let (now, pieces) = common(&now_bodies, &tools);
    let least = 1e-6 * (1.0 + r * r);
    if now <= least {
        return None;
    }
    let (was_tools, _) = hole_space(from.0, from.1, r, form, run);
    let (was, _) = common(&was_bodies, &was_tools);
    if now <= was + least {
        return None;
    }
    if was > least {
        return Some(Filled::Unread);
    }
    // Where the new material lies along the hole, from its start, exactly.
    let levels: Vec<[f64; 2]> = pieces.iter().filter_map(|p| solidcraft_kernel::levels_along_direction(p, to.0, to.1).ok()).collect();
    let (Some(low), Some(high)) = (levels.iter().map(|l| l[0]).reduce(f64::min), levels.iter().map(|l| l[1]).reduce(f64::max)) else {
        return Some(Filled::Unread);
    };
    if low <= 2.0 * e {
        return Some(Filled::Start);
    }
    if !through {
        return Some(Filled::Inside);
    }
    let Some(exit) = exit_depth(&was_bodies, from.0, from.1, r, 4.0 * e, run) else { return Some(Filled::Unread) };
    Some(if low > exit + 2.0 * e {
        Filled::PastExit
    } else if high >= exit - 2.0 * e {
        Filled::Exit
    } else {
        Filled::Inside
    })
}

thread_local! {
    static PREFILTER_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn prefilter_enabled() -> bool {
    !PREFILTER_OFF.with(std::cell::Cell::get)
}

/// Runs `f` with the exact pre-check of [`space_clear`] off on this thread, so every callout
/// measures the hole's space with the full check. Tests use it to show that the pre-check never
/// changes an answer.
#[doc(hidden)]
pub fn without_space_prefilter<R>(f: impl FnOnce() -> R) -> R {
    let before = PREFILTER_OFF.with(|c| c.replace(true));
    let out = f();
    PREFILTER_OFF.with(|c| c.set(before));
    out
}

/// `p` moved `t` along `d`.
fn axpy(p: [f64; 3], d: [f64; 3], t: f64) -> [f64; 3] {
    [p[0] + d[0] * t, p[1] + d[1] * t, p[2] + d[2] * t]
}

/// Whether the exact geometry of `bodies` proves that none of their material lies in the space
/// of the hole drilled at `to` (start, direction), so [`filled_since`] has nothing to measure. Only
/// ever `true` when that is proved; any doubt (a form it does not read, a face it cannot place,
/// a tolerance, a failure of the kernel) is `false` and the space is measured as always. It
/// reads each body's exact box and exact record, never a mesh.
///
/// The space is the solid of revolution of [`hole_space`]: for a simple or drilled hole, the
/// cylinder of radius `rho = r - e` about the axis through `at` along `a`, from `e` above the
/// start to `run - e` below it. Let `m = e / 2`.
///
/// Proof. A body's material is a closed region and its boundary is its faces. Say every face
/// of the body is at least `m` from the space. The inside of the space is connected, so it is
/// wholly inside the material or wholly outside it, and it holds the mouth point on the axis
/// (`e` below the start): if that point is not in the material, none of the space is, the
/// body's share of it has no volume and `filled_since`'s boolean would return nothing. The mouth
/// point is outside every body already for a through hole (`measure` fails the hole otherwise,
/// before this); a blind hole is classified here, exactly. A body whose exact box is clear of the
/// space's box has no face or material there, whatever its faces are. For the other bodies each
/// face is placed by its exact surface, a superset of the face:
///
/// - a plane, when the whole space is on one side of it by more than `m` (a plane beside the
///   hole, above it or below it);
/// - a cylinder with an axis parallel to the hole's, when the space is inside it or outside it by
///   more than `m` (the hole's own bore, another hole, a round corner);
/// - a plane across the axis (the face the hole starts on, the faces at its exit), by its trim:
///   every edge of the face (lines and circles) is more than `rho + m` from the point `c` where
///   the plane meets the axis, so the disc of radius `rho` about `c`, which holds all of the
///   space that is in the plane, is wholly in the face or wholly out of it, and the kernel says
///   `c` is not on the face. A plug across the hole has a face with `c` on it, a web has an edge
///   near `c`, so each fails here and is measured;
/// - nothing else (cone, sphere, torus, spline, a tilted plane across the hole): not proved.
///
/// Faces are placed by geometry, never by name, so a feature that kept or changed the hole's face
/// names changes nothing. Material in the mouth slice above the start, in the bore or in the
/// stretch past the exit has a face meeting the space, or the body swallows the space (the mouth
/// point is in it); each of those is `false`.
fn space_clear(bodies: &[&crate::ModelBody], to: (Vec3, Vec3), r: f64, form: &Form, run: f64, mouth_open: bool) -> bool {
    if !matches!(form, Form::Simple | Form::Drilled { .. }) {
        return false;
    }
    let (at, dir) = ([to.0.x, to.0.y, to.0.z], [to.1.x, to.1.y, to.1.z]);
    let l = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if !((l - 1.0).abs() < 1e-6) {
        return false;
    }
    let a = [dir[0] / l, dir[1] / l, dir[2] / l];
    let e = 1e-3 * (1.0 + r);
    if !(r.is_finite() && run.is_finite() && at.iter().all(|x| x.is_finite()) && run > 4.0 * e && r > 2.0 * e) {
        return false;
    }
    let (rho, m) = (r - e, e / 2.0);
    // The space's axis runs from `top` (e above the start) to `bottom`.
    let (top, bottom) = (axpy(at, a, -e), axpy(at, a, run - e));
    let reach = rho + m;
    let lo = [top[0].min(bottom[0]) - reach, top[1].min(bottom[1]) - reach, top[2].min(bottom[2]) - reach];
    let hi = [top[0].max(bottom[0]) + reach, top[1].max(bottom[1]) + reach, top[2].max(bottom[2]) + reach];
    let mouth = axpy(at, a, e);
    let mouth = Vec3::new(mouth[0], mouth[1], mouth[2]);
    for b in bodies {
        let body = &b.body;
        let tol = body.tolerance();
        if body.is_mesh() || !(tol.is_finite() && tol <= e / 8.0) {
            return false;
        }
        let Ok(bb) = body.exact_bounds() else { return false };
        if bb.is_empty() || !bb.min.is_finite() || !bb.max.is_finite() {
            return false;
        }
        let pad = 2.0 * tol + 1e-6;
        let apart = bb.max.x + pad < lo[0]
            || hi[0] < bb.min.x - pad
            || bb.max.y + pad < lo[1]
            || hi[1] < bb.min.y - pad
            || bb.max.z + pad < lo[2]
            || hi[2] < bb.min.z - pad;
        if apart {
            continue;
        }
        if !mouth_open && !matches!(body.classify_point(mouth), Ok(PointClass::Outside)) {
            return false;
        }
        let (t, bt) = (Vec3::new(top[0], top[1], top[2]), Vec3::new(bottom[0], bottom[1], bottom[2]));
        if !body.faces_clear_of_cylinder(t, bt, rho, m) {
            return false;
        }
    }
    true
}

/// The cosine of the angle between unit directions `a` and `b`, through the kernel
/// ([`affine::distance_along`] from the origin).
fn cosine(a: Vec3, b: Vec3) -> f64 {
    affine::distance_along([0.0; 3], b.into(), a.into())
}

/// The bore whose faces' names start with `prefix` ([`bore_prefix`]) at `at` (drilled along
/// `dir`, of radius `r`, `depth` deep when blind) in `st`, and whether it keeps a floor: a face of
/// the bore across its axis below the start, the flat bottom or the drill point. Its wall is at `r`,
/// or at `sized`, the radius a modelled tapped hole's thread set it to. `None` when no face of that
/// bore is there at all.
fn bore_floor(st: &ModelState, prefix: &str, at: Vec3, dir: Vec3, (r, sized): (f64, Option<f64>), depth: Option<f64>) -> Option<Bore> {
    use solidcraft_kernel::FaceSurface;
    // The widest and the narrowest radius the wall may be at.
    let (widest, narrowest) = sized.map_or((r, r), |s| (s.max(r), s.min(r)));
    let (mut wall, mut floor, mut changed) = (false, false, false);
    let (mut body, mut outward) = (None, None);
    for b in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let names = crate::naming::face_names(b);
        if !names.iter().any(|n| n.starts_with(prefix)) {
            continue;
        }
        // One pass over the body's triangles for all its faces, not one per bore face.
        let spots = crate::naming::face_spots(b);
        for (face, (name, spot)) in names.iter().zip(spots.iter()).enumerate() {
            // A copy a pattern or mirror made (`…@F<pattern>.<instance>`) is another hole, even
            // where it lies on this one's axis: it is read by `count_copies`, not as this one's floor.
            let Some(spot) = spot.filter(|_| name.starts_with(prefix) && !name.contains('@')) else { continue };
            // The wall is a cylinder along the axis. Its radius is checked wherever its spot lies:
            // a wall moved out lies past the radius the spots are looked for in below.
            let cylinder = match spot.surface {
                Some(FaceSurface::Cylinder { axis, radius, .. }) if cosine(Vec3::from(axis), dir).abs() > 1.0 - 1e-6 => Some(radius),
                _ => None,
            };
            changed |= cylinder.is_some_and(|radius| {
                let apart = |w: f64| (radius - w).abs() > 1e-4 * (1.0 + w);
                apart(r) && sized.is_none_or(apart)
            });
            let v = spot.point - at;
            let along = affine::distance_along(at.into(), dir.into(), spot.point.into());
            let off = (v - dir * along).len();
            // On this hole's axis and below its start (or above `at` on a coaxial cylindrical
            // bore wall whose slanted or curved entry face rises above the entry point).
            if off > widest * 1.001 + 1e-6 || (cylinder.is_none() && along <= 0.0) {
                continue;
            }
            // A flat bottom or a drill point lies across the axis. Only a face of no known surface
            // is told by where its spot is: the wall at the radius (a facet of a curved face lies
            // inside it by its sag, so this is a fallback).
            let across = match spot.surface {
                _ if cylinder.is_some() => false,
                Some(FaceSurface::Plane { normal, .. }) if cosine(Vec3::from(normal), dir).abs() > 1.0 - 1e-6 => {
                    // A flat floor lies at the depth (a drill point's cone, below it, isn't checked).
                    changed |= depth.is_some_and(|d| (along - d).abs() > 1e-4 * (1.0 + d));
                    true
                }
                Some(FaceSurface::Cone { axis, .. }) if cosine(Vec3::from(axis), dir).abs() > 1.0 - 1e-6 => true,
                _ => off < narrowest * 0.999 - 1e-6,
            };
            if across {
                floor = true;
            } else {
                wall = true;
                // Out from the axis towards a point of the wall itself: the spot is on a triangle of
                // the display mesh, and lies in another direction in another mesh (#42580).
                if outward.is_none()
                    && let Ok(p) = b.body.point_inside_face(face)
                {
                    let out = p - at - dir * affine::distance_along(at.into(), dir.into(), p.into());
                    outward = Some(out * (1.0 / out.len())).filter(|u| u.is_finite());
                }
            }
            body.get_or_insert_with(|| b.name.clone());
        }
    }
    body.filter(|_| wall || floor).map(|body| Bore { floor, body, changed, outward })
}

/// The first face met by the ray from `from` along `along` among the bodies of `st` that have a
/// face of the bore whose names start with `prefix`, as its distance and its name.
fn first_face(st: &ModelState, prefix: &str, lumps: &[String], from: Vec3, along: Vec3) -> Option<(f64, String)> {
    st.bodies
        .iter()
        .filter(|b| !b.body.is_mesh())
        .filter_map(|b| {
            let names = crate::naming::face_names(b);
            if !names.iter().any(|n| n.starts_with(prefix)) && !lumps.contains(&b.name) {
                return None;
            }
            let (hit, face) = b.body.raycast_face(from, along)?;
            Some((hit, names.get(face).cloned().unwrap_or_default()))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The copies of a hole that later Patterns and Mirrors made: how many read as the hole itself
/// does, and how many read otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Copies {
    alike: usize,
    unlike: usize,
}

/// How far, relative to `1 + the length`, two lengths of a hole (a radius, a depth) may differ and
/// be one.
const SAME_LENGTH: f64 = 1e-6;
/// How far apart, relative to `1 + the radius`, two axes may be and still be one.
const COAXIAL: f64 = 1e-4;
/// How far apart, in radians, two half angles of a cone may be and be one.
const SAME_ANGLE: f64 = 1e-9;

/// Which part of a hole's tool a face of it comes from (`bore:…`, `cbore:…`, `csink:…`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Bore,
    Counterbore,
    Countersink,
}

/// One round wall of a hole as a body of the model has it, for telling whether two holes run into
/// each other: the bore, a counterbore's recess, a countersink's cone (as wide as its rim).
struct Wall {
    radius: f64,
    /// How far along the axis (from the hole's `on`) the wall reaches, as its edges' ends say.
    span: Option<[f64; 2]>,
}

/// How far a hole goes, as read from its faces.
enum Reach {
    Through,
    /// Blind: its floor, and where its axis meets the face it starts on.
    Blind(Blind),
    /// Blind or not, but its depth could not be read: why.
    Unread(String),
}

/// The surface of one face of a hole in the hole's own frame: its axis, and the level where the
/// axis meets the face the hole starts on, depths counted from there into the hole. Every face of
/// a hole is a surface of revolution about its axis, so these say all of its surface.
#[derive(Clone, Copy, Debug)]
enum Shape {
    Cylinder {
        radius: f64,
    },
    /// A cone: its half angle, how deep its apex is, and whether it widens towards the start.
    Cone {
        half_angle: f64,
        apex: f64,
        opens_up: bool,
    },
    /// A flat face across the axis: how deep it is, and whether it faces the start.
    Plane {
        depth: f64,
        faces_up: bool,
    },
}

fn same_length(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_LENGTH * (1.0 + a.abs().max(b.abs()))
}

impl Shape {
    fn same(&self, o: &Shape) -> bool {
        match (*self, *o) {
            (Shape::Cylinder { radius: a }, Shape::Cylinder { radius: b }) => same_length(a, b),
            (Shape::Cone { half_angle: a, apex: p, opens_up: u }, Shape::Cone { half_angle: b, apex: q, opens_up: v }) => {
                (a - b).abs() <= SAME_ANGLE && same_length(p, q) && u == v
            }
            (Shape::Plane { depth: p, faces_up: u }, Shape::Plane { depth: q, faces_up: v }) => same_length(p, q) && u == v,
            _ => false,
        }
    }
}

/// One face of a hole: the part of the tool it is from, its surface in the hole's frame (`None`
/// where it is no surface of revolution about the hole's axis, or the hole's start could not be
/// read) and how it is bounded ([`bore_copies::face_loops`]).
struct HoleFace {
    part: Part,
    shape: Option<Shape>,
    loops: Vec<[usize; 3]>,
}

impl HoleFace {
    fn same(&self, o: &HoleFace) -> bool {
        self.part == o.part && self.loops == o.loops && matches!((&self.shape, &o.shape), (Some(a), Some(b)) if a.same(b))
    }
}

/// A hole of one Hole feature as a body of the model has it: its axis, each of its walls (the
/// smallest first: the bore itself), how far it goes below the face it starts on, and its faces.
struct Seen {
    on: Vec3,
    dir: Vec3,
    walls: Vec<Wall>,
    reach: Reach,
    faces: Vec<HoleFace>,
    /// A copy a Pattern or Mirror made (its faces' names end in `@F<feature>.<instance>`).
    copy: bool,
}

/// The two ends of a blind hole on its axis.
#[derive(Clone, Copy)]
struct Blind {
    floor: Vec3,
    start: Vec3,
}

/// Where `p` is along the axis through `on` along `dir`, from `on`.
fn level(on: Vec3, dir: Vec3, p: Vec3) -> f64 {
    bore_copies::level(on.into(), dir.into(), p.into())
}

/// Whether the line through `origin` along `axis` is the one through `on` along `dir` (radius `r`).
fn coaxial(on: Vec3, dir: Vec3, origin: Vec3, axis: Vec3, r: f64) -> bool {
    bore_copies::along(axis.into(), dir.into()).is_some() && bore_copies::across(on.into(), dir.into(), origin.into()) <= COAXIAL * (1.0 + r)
}

/// The wall `w` of `s` as a bore for [`bore_copies::relate`]: the bore itself reaches as far as the
/// hole does, a recess as far as its own edges say.
fn bore_of(s: &Seen, w: &Wall, bore: bool) -> bore_copies::Bore {
    let at = |t: f64| (s.on + s.dir * t).into();
    let ends = match (&s.reach, w.span) {
        (Reach::Blind(b), _) if bore => Some([b.floor.into(), b.start.into()]),
        (_, Some([lo, hi])) if !bore => Some([at(lo), at(hi)]),
        _ => None,
    };
    bore_copies::Bore { origin: s.on.into(), axis: s.dir.into(), radius: w.radius, ends }
}

/// Conservative upper bound on `bore_copies`'s tangent tolerance (`1e-6`), used only to inflate
/// broadphase intervals so no `RunTogether` pair can be skipped.
const BROADPHASE_TANGENT: f64 = 1.0e-5;
/// Conservative upper bound on `bore_copies`'s coaxial tolerance (`1e-4`), used only to inflate
/// broadphase intervals so no `Same` pair can be skipped.
const BROADPHASE_COAXIAL: f64 = 2.0e-4;
/// Squared axis length bounds for the spatial broadphase (`bore_copies` uses `1e-24` as zero).
/// Anything outside this range falls back to exact linear scanning.
const BROADPHASE_MIN_AXIS_LEN2: f64 = 1.0e-20;
const BROADPHASE_MAX_AXIS_LEN2: f64 = 1.0e20;
/// Maximum finite coordinate/radius magnitude for the spatial broadphase; anything larger falls
/// back to exact linear scanning to avoid floating-point overflow or precision loss.
const BROADPHASE_MAX_COORD: f64 = 1.0e12;
/// Angular chord tolerance for grouping near-identical axes into one cluster (radians).
const AXIS_CLUSTER_CHORD_TOL: f64 = 1.0e-6;
/// Conservative upper bound on the unoriented chord distance `min(||u - v||, ||u + v||)` between
/// two unit axes that `bore_copies::relate` may treat as parallel (`PARALLEL_DEG` degrees).
/// Since `2 * sin(theta / 2) <= theta`, inflating the radian limit slightly is strictly conservative.
const PARALLEL_CHORD_LIMIT: f64 = bore_copies::PARALLEL_DEG * (std::f64::consts::PI / 180.0) * (1.0 + 1.0e-6) + 1.0e-12;

#[inline]
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[inline]
fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn len2_3(a: [f64; 3]) -> f64 {
    dot3(a, a)
}

#[inline]
fn finite3(a: [f64; 3]) -> bool {
    a[0].is_finite() && a[1].is_finite() && a[2].is_finite()
}

/// Unoriented chord distance `min(||u - v||, ||u + v||)` between two unit vectors.
#[inline]
fn unit_chord_distance(u: [f64; 3], v: [f64; 3]) -> f64 {
    let aligned = if dot3(u, v) < 0.0 { [-v[0], -v[1], -v[2]] } else { v };
    len2_3(sub3(u, aligned)).sqrt()
}

/// Orthonormal basis `(e1, e2)` spanning the plane orthogonal to unit vector `u`.
fn ortho_basis(u: [f64; 3]) -> Option<([f64; 3], [f64; 3])> {
    let helper = if u[0].abs() <= u[1].abs() && u[0].abs() <= u[2].abs() {
        [1.0, 0.0, 0.0]
    } else if u[1].abs() <= u[2].abs() {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let c1 = cross3(u, helper);
    let l1 = len2_3(c1).sqrt();
    if !(l1.is_finite() && l1 > 0.0) {
        return None;
    }
    let e1 = [c1[0] / l1, c1[1] / l1, c1[2] / l1];
    let c2 = cross3(u, e1);
    let l2 = len2_3(c2).sqrt();
    if !(l2.is_finite() && l2 > 0.0) {
        return None;
    }
    let e2 = [c2[0] / l2, c2[1] / l2, c2[2] / l2];
    Some((e1, e2))
}

/// How two holes stand to each other using precomputed [`bore_copies::Bore`] slices: the relation
/// of their bores, then (when they are two) of each pair of their walls, a counterbore's and a
/// countersink's too.
fn relation_bores(wa: &[bore_copies::Bore], wb: &[bore_copies::Bore]) -> bore_copies::Relation {
    use bore_copies::Relation;
    let (Some(first_a), Some(first_b)) = (wa.first(), wb.first()) else { return Relation::Apart };
    match bore_copies::relate(first_a, first_b) {
        Relation::Same => return Relation::Same,
        Relation::RunTogether => return Relation::RunTogether,
        Relation::Apart => {}
    }
    if wa.len() == 1 && wb.len() == 1 {
        return Relation::Apart;
    }
    for (ia, x) in wa.iter().enumerate() {
        for (ib, y) in wb.iter().enumerate() {
            if ia == 0 && ib == 0 {
                continue;
            }
            if bore_copies::relate(x, y) == Relation::RunTogether {
                return Relation::RunTogether;
            }
        }
    }
    Relation::Apart
}

/// Whether `relation_bores(wa, wb) == Relation::Same`, which depends only on each hole's primary bore.
#[inline]
fn is_same_bores(wa: &[bore_copies::Bore], wb: &[bore_copies::Bore]) -> bool {
    let (Some(first_a), Some(first_b)) = (wa.first(), wb.first()) else { return false };
    bore_copies::relate(first_a, first_b) == bore_copies::Relation::Same
}

/// A face name's role split into its point's part (`point:<id>:` or `point-digest:<hex>:`, or none) and
/// the rest (`bore:…`).
fn split_point(role: &str) -> (&str, &str) {
    for tag in ["point:", "point-digest:"] {
        if let Some(rest) = role.strip_prefix(tag)
            && let Some((id, _)) = rest.split_once(':')
        {
            return role.split_at(tag.len() + id.len() + 1);
        }
    }
    ("", role)
}

/// The surface of a hole's face in the hole's frame ([`Shape`]): the axis through `on` along `dir`,
/// the level `start` on it where the hole starts (none: not read) and `up`, `1.0` where the start
/// is towards `dir` from the hole and `-1.0` where it is against it.
fn shape_of(surface: &solidcraft_kernel::FaceSurface, on: Vec3, dir: Vec3, start: Option<(f64, f64)>) -> Option<Shape> {
    use solidcraft_kernel::FaceSurface;
    let depth = |p: Vec3| start.map(|(t, up)| (t - level(on, dir, p)) * up);
    match *surface {
        FaceSurface::Cylinder { origin, axis, radius } => coaxial(on, dir, origin, Vec3::from(axis), radius).then_some(Shape::Cylinder { radius }),
        FaceSurface::Cone { apex, axis, half_angle } => {
            let a = Vec3::from(axis);
            let sense = bore_copies::along(a.into(), dir.into())?;
            if bore_copies::across(on.into(), dir.into(), apex.into()) > COAXIAL {
                return None;
            }
            let (_, up) = start?;
            Some(Shape::Cone { half_angle, apex: depth(apex)?, opens_up: sense * up > 0.0 })
        }
        FaceSurface::Plane { normal, point } => {
            let sense = bore_copies::along(Vec3::from(normal).into(), dir.into())?;
            let (_, up) = start?;
            Some(Shape::Plane { depth: depth(point)?, faces_up: sense * up > 0.0 })
        }
        _ => None,
    }
}

/// The holes feature `id` has in `st`, read from the exact faces of their tools (named
/// `F<id>:bore:…`, `…:cbore:…` for a counterbore, `…:csink:…` for a countersink, and
/// `…@F<pattern>.<instance>` on a copy): per body, the faces of one hole share the point they were
/// drilled at and the copy they belong to. Each is read from its own faces and the faces beside
/// them, never from the whole body. Fails with what could not be read.
fn seen_holes(st: &ModelState, id: u64) -> std::result::Result<Vec<Seen>, String> {
    use solidcraft_kernel::FaceSurface;
    let feature = format!("F{id}:");
    let mut out = Vec::new();
    for b in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let names = crate::naming::face_names(b);
        // Each face of a hole with its surface and the part of the tool it is from.
        let mut holes: BTreeMap<(String, String), Vec<(usize, FaceSurface, Part)>> = BTreeMap::new();
        for (i, name) in names.iter().enumerate() {
            let Some(role) = name.strip_prefix(feature.as_str()) else { continue };
            // `…@F<pattern>.<instance>` on a copy, then `#<n>` where a tangent bore split the face.
            let (head, copy) = role.split_once('@').unwrap_or((role, ""));
            let copy = copy.split('#').next().unwrap_or_default();
            let (point, part) = split_point(head);
            let part = if part.starts_with("bore:") {
                Part::Bore
            } else if part.starts_with("cbore:") {
                Part::Counterbore
            } else if part.starts_with("csink:") {
                Part::Countersink
            } else {
                continue;
            };
            let surface = solidcraft_kernel::face_surface(&b.body, i).ok_or("a face of a bore lies on no plane, cylinder or cone")?;
            holes.entry((point.to_string(), copy.to_string())).or_default().push((i, surface, part));
        }
        let bores: BTreeSet<usize> = holes.values().flatten().map(|(i, _, _)| *i).collect();
        for ((_, copy), faces) in holes {
            let mut cylinders: Vec<(usize, Vec3, Vec3, f64)> = faces
                .iter()
                .filter_map(|(i, s, _)| match s {
                    FaceSurface::Cylinder { origin, axis, radius } => Some((*i, *origin, Vec3::from(*axis), *radius)),
                    _ => None,
                })
                .collect();
            cylinders.sort_by(|p, q| p.3.total_cmp(&q.3));
            // The bore is the smallest cylinder; the others on its axis are recesses (a counterbore).
            let Some(&(_, on, dir, radius)) = cylinders.first() else {
                return Err("a bore has no wall of its own: a copy joined it to another bore".into());
            };
            // The walls: the pieces of one wall are coaxial cylinders of one radius; a countersink's
            // cone is a wall as wide as its rim.
            let mut walls: Vec<Wall> = Vec::new();
            let mut pieces: Vec<Vec<usize>> = Vec::new();
            for &(i, origin, axis, r) in &cylinders {
                if !coaxial(on, dir, origin, axis, r) {
                    continue;
                }
                match walls.iter().position(|w| same_length(w.radius, r)) {
                    Some(k) => pieces[k].push(i),
                    None => {
                        walls.push(Wall { radius: r, span: None });
                        pieces.push(vec![i]);
                    }
                }
            }
            // No faces have no extent. A wall whose ends the body doesn't give isn't one without ends,
            // which would run into every hole on its line.
            let extent = |faces: &[usize]| match faces {
                [] => Ok(None),
                _ => bore_copies::extent(&b.body, faces, on.into(), dir.into()).map(Some).ok_or("a face of a bore could not be read"),
            };
            for (w, faces) in walls.iter_mut().zip(&pieces) {
                w.span = extent(faces)?.map(|e| e.span);
            }
            let cones: Vec<usize> = faces.iter().filter(|(_, _, p)| *p == Part::Countersink).map(|(i, _, _)| *i).collect();
            if let Some(e) = extent(&cones)? {
                walls.push(Wall { radius: e.reach, span: Some(e.span) });
            }
            // A floor is a flat face or a cone across the axis. One that faces up the bore, towards the
            // air, is tried first: one that faces down it is a ceiling (a hole into a sloped face has
            // one), which no start face lies above. The first that gives a depth is the floor; a copy
            // keeps its own sense of its axis, so each is tried.
            let facing = |axis: Vec3| bore_copies::along(axis.into(), dir.into());
            let mut floors: Vec<(f64, &FaceSurface)> = faces
                .iter()
                .filter(|(_, _, part)| *part == Part::Bore)
                .filter_map(|(_, s, _)| match s {
                    FaceSurface::Plane { normal, .. } => facing(Vec3::from(*normal)).map(|f| (f, s)),
                    FaceSurface::Cone { axis, .. } => facing(Vec3::from(*axis)).map(|f| (f, s)),
                    _ => None,
                })
                .collect();
            floors.sort_by(|p, q| p.0.total_cmp(&q.0));
            let group: Vec<usize> = faces.iter().map(|(i, _, _)| *i).collect();
            let reach = if floors.is_empty() {
                Reach::Through
            } else {
                let mut why = None;
                let mut found = None;
                for (_, floor) in &floors {
                    match blind_depth(b, &group, &bores, on, dir, radius, floor) {
                        Ok(blind) => {
                            found = Some(blind);
                            break;
                        }
                        Err(e) => {
                            why.get_or_insert(e);
                        }
                    }
                }
                match found {
                    Some(blind) => Reach::Blind(blind),
                    None => Reach::Unread(why.unwrap_or_default()),
                }
            };
            // The hole's frame: where it starts on its axis, and which way that is. A blind hole
            // starts above its floor; a through one with a counterbore or a countersink above the
            // recess; a plain through hole has nothing to read from its start (its faces are its
            // bore's cylinders).
            let start = match &reach {
                Reach::Blind(blind) => {
                    let (s, f) = (level(on, dir, blind.start), level(on, dir, blind.floor));
                    Some((s, if s >= f { 1.0 } else { -1.0 }))
                }
                Reach::Unread(_) => None,
                Reach::Through => {
                    let recess: Vec<usize> = faces.iter().filter(|(_, _, p)| *p != Part::Bore).map(|(i, _, _)| *i).collect();
                    let bore: Vec<usize> = faces.iter().filter(|(_, _, p)| *p == Part::Bore).map(|(i, _, _)| *i).collect();
                    match (extent(&recess)?, extent(&bore)?) {
                        (Some(r), Some(w)) => {
                            let up = if r.span[0] + r.span[1] >= w.span[0] + w.span[1] { 1.0 } else { -1.0 };
                            let deepest = if up > 0.0 { r.span[0] } else { r.span[1] };
                            start_level(b, &recess, &bores, on, dir, radius, deepest, up).ok().map(|t| (t, up))
                        }
                        _ => None,
                    }
                }
            };
            let mut read = Vec::with_capacity(faces.len());
            for (i, surface, part) in &faces {
                let loops = bore_copies::face_loops(&b.body, *i, &group).ok_or("a face of a bore could not be read")?;
                read.push(HoleFace { part: *part, shape: shape_of(surface, on, dir, start), loops });
            }
            out.push(Seen { on, dir, walls, reach, faces: read, copy: !copy.is_empty() });
        }
    }
    Ok(out)
}

/// The faces that share an edge with face `face` of `body`, each once, in face order: what
/// `solidcraft_kernel::face_neighbours` reads from solidcore's record, asked of the body's topology.
fn faces_beside(body: &solidcraft_kernel::Body, face: usize) -> BTreeSet<usize> {
    let topology = body.topology();
    let edges = topology.face_edge_loops(face).unwrap_or_default().into_iter().flatten();
    edges.flat_map(|(edge, _)| topology.edge_faces(edge as usize)).filter(|f| *f != face).collect()
}

/// The level on the axis through `on` along `dir` where the hole of the body `b` whose faces are
/// `group` starts: of the surfaces beside them that no bore of the feature (`bores`) is, the
/// nearest meeting with the axis past the level `deepest`, going `up` (`1.0` along `dir`, `-1.0`
/// against it), a curved face included (a torus too, where the axis meets its tube). The faces
/// must agree.
#[allow(clippy::too_many_arguments)]
fn start_level(
    b: &crate::ModelBody,
    group: &[usize],
    bores: &BTreeSet<usize>,
    on: Vec3,
    dir: Vec3,
    radius: f64,
    deepest: f64,
    up: f64,
) -> std::result::Result<f64, String> {
    let mut start_t: Option<f64> = None;
    for g in group {
        for n in faces_beside(&b.body, *g).into_iter().filter(|n| !bores.contains(n)) {
            let surface =
                solidcraft_kernel::face_surface(&b.body, n).ok_or("the face a hole starts on lies on no plane, cylinder, sphere or cone")?;
            let levels = solidcraft_kernel::meeting_levels_on_axis(&surface, on, dir).ok_or("a bore's direction is degenerate")?;
            let hit = levels
                .into_iter()
                .filter(|t| (t - deepest) * up > 1e-6 * (1.0 + radius))
                .min_by(|p, q| ((p - deepest) * up).total_cmp(&((q - deepest) * up)));
            let Some(hit) = hit else { continue };
            match start_t {
                Some(t) if (t - hit).abs() > 1e-6 * (1.0 + t.abs()) => return Err("could not tell which face the hole starts on".into()),
                _ => start_t = Some(hit),
            }
        }
    }
    start_t.ok_or_else(|| "no face starts the hole beside it".into())
}

/// How deep the blind hole of the body `b` is below the face it starts on, read from its own faces
/// `group` (the wall `on`/`dir`/`radius` and the floor `floor`: flat or the drill point, whose
/// shoulder is where the depth ends): the face it starts on is found by [`start_level`] above the
/// floor, and the depth is from where the axis meets that face's surface to the floor on the axis.
fn blind_depth(
    b: &crate::ModelBody,
    group: &[usize],
    bores: &BTreeSet<usize>,
    on: Vec3,
    dir: Vec3,
    radius: f64,
    floor: &solidcraft_kernel::FaceSurface,
) -> std::result::Result<Blind, String> {
    use solidcraft_kernel::FaceSurface;
    // The floor on the axis, and which way from it is up the bore (air): a face's normal points
    // out of the material, a cone's axis into the cone, which widens up the bore.
    let (at, up) = match *floor {
        FaceSurface::Plane { normal, point } => (on + dir * level(on, dir, point), Vec3::from(normal)),
        FaceSurface::Cone { apex, axis, half_angle } => {
            let a = Vec3::from(axis);
            let shoulder = apex + a * (radius / half_angle.det_tan());
            (on + dir * level(on, dir, shoulder), a)
        }
        _ => return Err("a bore's floor is not flat or conical".into()),
    };
    let sign = bore_copies::along(up.into(), dir.into()).ok_or("a bore's floor is not across its axis")?;
    let floor_t = level(on, dir, at);
    let start_t = start_level(b, group, bores, on, dir, radius, floor_t, sign)?;
    Ok(Blind { floor: at, start: on + dir * start_t })
}

/// Whether the copy `s` is the hole `own` again: through both, or blind both, and its faces are
/// the hole's moved, face for face. Each pair is of one part of the tool, on one surface in each
/// hole's own frame (the same kind, radius, half angle, and depth below the face the hole starts
/// on) and bounded alike ([`bore_copies::face_loops`]): a copy a part's end, a chamfer or another
/// cut notched, or whose counterbore or countersink breaks out, is not. A copy whose depth could
/// not be read is not like it.
fn is_alike(s: &Seen, own: &Seen) -> bool {
    let reach = matches!((&s.reach, &own.reach), (Reach::Through, Reach::Through) | (Reach::Blind(_), Reach::Blind(_)));
    if !reach || s.faces.len() != own.faces.len() {
        return false;
    }
    let mut used = vec![false; s.faces.len()];
    own.faces.iter().all(|f| {
        let found = s.faces.iter().zip(used.iter_mut()).find(|(g, taken)| !**taken && g.same(f));
        found.map(|(_, taken)| *taken = true).is_some()
    })
}

/// Finite, well-conditioned hole eligible for axis-clustered 2D spatial sweeping.
struct RegularHole {
    idx: usize,
    on: [f64; 3],
    unit_axis: [f64; 3],
    abs_axis: [f64; 3],
    max_radius: f64,
}

/// Group of holes whose unit axes lie within [`AXIS_CLUSTER_CHORD_TOL`] of `rep` (either sense).
struct AxisCluster {
    rep: [f64; 3],
    rep_abs: [f64; 3],
    max_chord: f64,
    /// Indices into the sorted `regular` slice.
    members: Vec<usize>,
}

/// One hole projected onto the 2D plane orthogonal to a cluster axis for sweep-and-prune.
#[derive(Clone, Copy)]
struct SweepItem {
    hole_idx: usize,
    x_min: f64,
    x_max: f64,
    x: f64,
    y: f64,
    pad: f64,
    from_b: bool,
}

/// Accumulates exact `RunTogether` / `Same` checks over candidate pairs emitted by the broadphase.
struct CopyPairState<'a> {
    seen: &'a [Seen],
    all_bores: &'a [bore_copies::Bore],
    bore_ranges: &'a [std::ops::Range<usize>],
    known_by_original: Vec<bool>,
    same_earlier_copies: Vec<Vec<usize>>,
}

impl<'a> CopyPairState<'a> {
    /// Evaluates unordered candidate pair `{a, b}` with exact argument ordering:
    /// - `RunTogether` is checked on `(min, max)` exactly as the pairwise scan does.
    /// - `Same` for a copy `s` is checked with `s` as the first argument (`relation(s, h)` or
    ///   `relation(s, c)`), preserving any floating-point asymmetry in `bore_copies::relate`.
    fn visit_pair(&mut self, a: usize, b: usize) -> std::result::Result<(), String> {
        use bore_copies::Relation;
        let (u, v) = if a < b { (a, b) } else { (b, a) };
        let (Some(ru), Some(rv)) = (self.bore_ranges.get(u), self.bore_ranges.get(v)) else {
            return Ok(());
        };
        let (Some(wu), Some(wv)) = (self.all_bores.get(ru.clone()), self.all_bores.get(rv.clone())) else {
            return Ok(());
        };
        let rel_uv = relation_bores(wu, wv);
        if rel_uv == Relation::RunTogether {
            return Err("two of the feature's bores run into each other, so they are no longer separate holes".into());
        }
        let u_copy = self.seen.get(u).is_some_and(|s| s.copy);
        let v_copy = self.seen.get(v).is_some_and(|s| s.copy);
        if u_copy
            && !v_copy
            && rel_uv == Relation::Same
            && let Some(slot) = self.known_by_original.get_mut(u)
        {
            *slot = true;
        }
        if v_copy {
            let already_known = self.known_by_original.get(v).copied().unwrap_or(false);
            if !already_known && is_same_bores(wv, wu) {
                if !u_copy {
                    if let Some(slot) = self.known_by_original.get_mut(v) {
                        *slot = true;
                    }
                } else if let Some(list) = self.same_earlier_copies.get_mut(v) {
                    list.push(u);
                }
            }
        }
        Ok(())
    }
}

/// Direct pairwise scan for small clusters or defensive numerical fallback.
fn direct_scan_groups(
    regular: &[RegularHole],
    members_a: &[usize],
    members_b: Option<&[usize]>,
    state: &mut CopyPairState<'_>,
) -> std::result::Result<(), String> {
    match members_b {
        None => {
            for (pos, &ra) in members_a.iter().enumerate() {
                let Some(ha) = regular.get(ra) else { continue };
                for &rb in members_a.iter().skip(pos + 1) {
                    if let Some(hb) = regular.get(rb) {
                        state.visit_pair(ha.idx, hb.idx)?;
                    }
                }
            }
        }
        Some(mb) => {
            for &ra in members_a {
                let Some(ha) = regular.get(ra) else { continue };
                for &rb in mb {
                    if let Some(hb) = regular.get(rb) {
                        state.visit_pair(ha.idx, hb.idx)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Conservative 2D sweep-and-prune in the plane orthogonal to `u_ref`.
///
/// For any pair `(a, b)` whose axes stay within chord distance `delta_max` of `u_ref`, projecting
/// `on - centroid` onto `(e1, e2)` satisfies
/// `||(b.on - a.on) x u_ref|| <= across(a.on, a.dir, b.on) + (||o_a|| + ||o_b||) * delta_max`
/// (and symmetrically for `across(b.on, b.dir, a.on)`). Inflating each hole's projected radius by
/// `max_radius * (1 + BROADPHASE_TANGENT) + BROADPHASE_COAXIAL + ||o|| * delta_max + float_eps`
/// guarantees that no pair with `relation(a, b) != Apart` or `relation(b, a) != Apart` is pruned.
fn sweep_projected_2d(
    regular: &[RegularHole],
    members_a: &[usize],
    members_b: Option<&[usize]>,
    u_ref: [f64; 3],
    delta_max: f64,
    buf: &mut Vec<SweepItem>,
    state: &mut CopyPairState<'_>,
) -> std::result::Result<(), String> {
    let total_count = members_a.len() + members_b.map_or(0, <[usize]>::len);
    if total_count < 2 {
        return Ok(());
    }
    let Some((e1, e2)) = ortho_basis(u_ref) else {
        return direct_scan_groups(regular, members_a, members_b, state);
    };
    let mut sum = [0.0_f64; 3];
    for &ri in members_a.iter().chain(members_b.into_iter().flatten()) {
        if let Some(h) = regular.get(ri) {
            sum[0] += h.on[0];
            sum[1] += h.on[1];
            sum[2] += h.on[2];
        }
    }
    let inv = 1.0 / (total_count as f64);
    let centroid = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
    if !finite3(centroid) {
        return direct_scan_groups(regular, members_a, members_b, state);
    }

    buf.clear();
    buf.reserve(total_count);
    let mut min_u = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;

    let mut push_group = |members: &[usize], from_b: bool| -> bool {
        for &ri in members {
            let Some(h) = regular.get(ri) else { continue };
            let o = sub3(h.on, centroid);
            let u_coord = dot3(o, e1);
            let v_coord = dot3(o, e2);
            let o_len = len2_3(o).sqrt();
            let on_len = len2_3(h.on).sqrt();
            let float_eps = 1.0e-11 * (1.0 + o_len + on_len + h.max_radius);
            let pad = h.max_radius * (1.0 + BROADPHASE_TANGENT) + BROADPHASE_COAXIAL + o_len * delta_max + float_eps;
            if !(u_coord.is_finite() && v_coord.is_finite() && pad.is_finite()) {
                return false;
            }
            min_u = min_u.min(u_coord);
            max_u = max_u.max(u_coord);
            min_v = min_v.min(v_coord);
            max_v = max_v.max(v_coord);
            buf.push(SweepItem { hole_idx: h.idx, x_min: u_coord - pad, x_max: u_coord + pad, x: u_coord, y: v_coord, pad, from_b });
        }
        true
    };

    if !(push_group(members_a, false) && members_b.is_none_or(|mb| push_group(mb, true))) {
        return direct_scan_groups(regular, members_a, members_b, state);
    }

    // Sweep along whichever projected axis has greater spread so row patterns stay linear.
    if max_v - min_v > max_u - min_u {
        for item in buf.iter_mut() {
            std::mem::swap(&mut item.x, &mut item.y);
            item.x_min = item.x - item.pad;
            item.x_max = item.x + item.pad;
        }
    }

    buf.sort_unstable_by(|a, b| a.x_min.total_cmp(&b.x_min));
    let cross_only = members_b.is_some();
    for (i, &a) in buf.iter().enumerate() {
        for &b in buf.iter().skip(i + 1) {
            if b.x_min > a.x_max {
                break;
            }
            if cross_only && a.from_b == b.from_b {
                continue;
            }
            let r_sum = a.pad + b.pad;
            let dy = (b.y - a.y).abs();
            if dy > r_sum {
                continue;
            }
            let dx = b.x - a.x;
            if dx * dx + dy * dy > r_sum * r_sum {
                continue;
            }
            state.visit_pair(a.hole_idx, b.hole_idx)?;
        }
    }
    Ok(())
}

/// Exact copy-counting logic over pre-collected [`Seen`] holes: precomputes each hole's
/// [`bore_copies::Bore`] descriptors once in `O(H)`, groups finite well-conditioned holes by
/// unoriented axis, and runs a conservative 2D projected sweep-and-prune so only genuinely near
/// parallel pairs invoke [`bore_copies::relate`].
fn count_copies_in_seen(seen: &[Seen], at: Vec3, dir: Vec3, r: f64) -> std::result::Result<Copies, String> {
    let own = seen.iter().find(|s| !s.copy && coaxial(at, dir, s.on, s.dir, r)).ok_or("the hole itself is not among its bores")?;
    if let Reach::Unread(why) = &own.reach {
        return Err(format!("the hole's own depth could not be read: {why}"));
    }

    let total_walls: usize = seen.iter().map(|s| s.walls.len()).sum();
    let mut all_bores: Vec<bore_copies::Bore> = Vec::with_capacity(total_walls);
    let mut bore_ranges: Vec<std::ops::Range<usize>> = Vec::with_capacity(seen.len());
    let mut regular: Vec<RegularHole> = Vec::with_capacity(seen.len());
    let mut fallback: Vec<usize> = Vec::new();

    for (idx, s) in seen.iter().enumerate() {
        let start = all_bores.len();
        for (wall_i, w) in s.walls.iter().enumerate() {
            all_bores.push(bore_of(s, w, wall_i == 0));
        }
        let end = all_bores.len();
        bore_ranges.push(start..end);
        if start == end {
            continue;
        }

        let on: [f64; 3] = s.on.into();
        let dir_raw: [f64; 3] = s.dir.into();
        let len2 = len2_3(dir_raw);
        let norm = len2.sqrt();
        let mut is_regular = finite3(on)
            && on[0].abs().max(on[1].abs()).max(on[2].abs()) < BROADPHASE_MAX_COORD
            && finite3(dir_raw)
            && len2.is_finite()
            && len2 > BROADPHASE_MIN_AXIS_LEN2
            && len2 < BROADPHASE_MAX_AXIS_LEN2
            && norm.is_finite()
            && norm > 0.0;
        let unit_axis = if is_regular {
            let u = [dir_raw[0] / norm, dir_raw[1] / norm, dir_raw[2] / norm];
            if !finite3(u) || (len2_3(u) - 1.0).abs() >= 1.0e-6 {
                is_regular = false;
            }
            u
        } else {
            [0.0; 3]
        };

        let mut max_radius = 0.0_f64;
        if is_regular && let Some(slice) = all_bores.get(start..end) {
            for b in slice {
                if !(b.radius.is_finite()
                    && b.radius >= 0.0
                    && b.radius < BROADPHASE_MAX_COORD
                    && finite3(b.origin)
                    && finite3(b.axis)
                    && b.ends.is_none_or(|[f, st]| finite3(f) && finite3(st)))
                {
                    is_regular = false;
                    break;
                }
                max_radius = max_radius.max(b.radius);
            }
        }

        if is_regular {
            regular.push(RegularHole { idx, on, unit_axis, abs_axis: [unit_axis[0].abs(), unit_axis[1].abs(), unit_axis[2].abs()], max_radius });
        } else {
            fallback.push(idx);
        }
    }

    let mut state = CopyPairState {
        seen,
        all_bores: &all_bores,
        bore_ranges: &bore_ranges,
        known_by_original: vec![false; seen.len()],
        same_earlier_copies: vec![Vec::new(); seen.len()],
    };

    // Any degenerate / non-finite / huge-coordinate hole is checked linearly against all non-empty holes.
    for (pos, &idx_a) in fallback.iter().enumerate() {
        for &idx_b in fallback.iter().skip(pos + 1) {
            state.visit_pair(idx_a, idx_b)?;
        }
        for reg in &regular {
            state.visit_pair(idx_a, reg.idx)?;
        }
    }

    if regular.len() >= 2 {
        // Choose the coordinate of `|unit_axis|` with widest spread for the axis-cluster sweep.
        let mut min_abs = [f64::INFINITY; 3];
        let mut max_abs = [f64::NEG_INFINITY; 3];
        for h in &regular {
            for ((lo, hi), &val) in min_abs.iter_mut().zip(max_abs.iter_mut()).zip(&h.abs_axis) {
                *lo = lo.min(val);
                *hi = hi.max(val);
            }
        }
        let spreads = [max_abs[0] - min_abs[0], max_abs[1] - min_abs[1], max_abs[2] - min_abs[2]];
        let primary = if spreads[1] > spreads[0] && spreads[1] >= spreads[2] {
            1usize
        } else if spreads[2] > spreads[0] && spreads[2] > spreads[1] {
            2usize
        } else {
            0usize
        };

        regular.sort_unstable_by(|a, b| a.abs_axis[primary].total_cmp(&b.abs_axis[primary]));

        let mut clusters: Vec<AxisCluster> = Vec::new();
        let mut active_start = 0usize;
        for (reg_i, h) in regular.iter().enumerate() {
            while let Some(front) = clusters.get(active_start)
                && h.abs_axis[primary] - front.rep_abs[primary] > AXIS_CLUSTER_CHORD_TOL
            {
                active_start += 1;
            }
            let mut matched = false;
            if let Some(window) = clusters.get_mut(active_start..) {
                for cluster in window {
                    if (h.abs_axis[0] - cluster.rep_abs[0]).abs() > AXIS_CLUSTER_CHORD_TOL
                        || (h.abs_axis[1] - cluster.rep_abs[1]).abs() > AXIS_CLUSTER_CHORD_TOL
                        || (h.abs_axis[2] - cluster.rep_abs[2]).abs() > AXIS_CLUSTER_CHORD_TOL
                    {
                        continue;
                    }
                    let chord = unit_chord_distance(cluster.rep, h.unit_axis);
                    if chord <= AXIS_CLUSTER_CHORD_TOL {
                        cluster.max_chord = cluster.max_chord.max(chord);
                        cluster.members.push(reg_i);
                        matched = true;
                        break;
                    }
                }
            }
            if !matched {
                clusters.push(AxisCluster { rep: h.unit_axis, rep_abs: h.abs_axis, max_chord: 0.0, members: vec![reg_i] });
            }
        }

        let mut sweep_buf: Vec<SweepItem> = Vec::new();

        // Intra-cluster pairs.
        for cluster in &clusters {
            if cluster.members.len() < 2 {
                continue;
            }
            if cluster.members.len() <= 8 {
                direct_scan_groups(&regular, &cluster.members, None, &mut state)?;
            } else {
                sweep_projected_2d(&regular, &cluster.members, None, cluster.rep, cluster.max_chord + 1.0e-12, &mut sweep_buf, &mut state)?;
            }
        }

        // Cross-cluster pairs whose axes could still lie within `PARALLEL_DEG`.
        let cluster_pair_gap = PARALLEL_CHORD_LIMIT + 2.0 * AXIS_CLUSTER_CHORD_TOL + 1.0e-12;
        for (k1, c1) in clusters.iter().enumerate() {
            for c2 in clusters.iter().skip(k1 + 1) {
                if c2.rep_abs[primary] - c1.rep_abs[primary] > cluster_pair_gap {
                    break;
                }
                if (c2.rep_abs[0] - c1.rep_abs[0]).abs() > cluster_pair_gap
                    || (c2.rep_abs[1] - c1.rep_abs[1]).abs() > cluster_pair_gap
                    || (c2.rep_abs[2] - c1.rep_abs[2]).abs() > cluster_pair_gap
                {
                    continue;
                }
                let chord = unit_chord_distance(c1.rep, c2.rep);
                if chord > PARALLEL_CHORD_LIMIT + c1.max_chord + c2.max_chord + 1.0e-12 {
                    continue;
                }
                if c1.members.len().saturating_mul(c2.members.len()) <= 64 {
                    direct_scan_groups(&regular, &c1.members, Some(&c2.members), &mut state)?;
                } else {
                    let delta_max = c1.max_chord.max(chord + c2.max_chord) + 1.0e-12;
                    sweep_projected_2d(&regular, &c1.members, Some(&c2.members), c1.rep, delta_max, &mut sweep_buf, &mut state)?;
                }
            }
        }
    }

    let mut is_counted = vec![false; seen.len()];
    let mut copies = Copies::default();
    for (i, s) in seen.iter().enumerate() {
        if !s.copy {
            continue;
        }
        let known = state.known_by_original.get(i).copied().unwrap_or(false)
            || state.same_earlier_copies.get(i).is_some_and(|list| list.iter().any(|&c| is_counted.get(c).copied().unwrap_or(false)));
        if known {
            continue;
        }
        if let Some(slot) = is_counted.get_mut(i) {
            *slot = true;
        }
        if is_alike(s, own) {
            copies.alike += 1;
        } else {
            copies.unlike += 1;
        }
    }
    Ok(copies)
}

/// The copies of the hole at `at` along `dir` (radius `r`) that later Patterns and Mirrors made of
/// feature `id`, in `st`. A copy on the hole or on another copy is no new hole (two through holes
/// on one axis are one, two blind ones are where they share a stretch of it); a copy over no
/// material left no faces; a copy that is not the hole again ([`is_alike`]) is counted apart
/// (`unlike`). Holes whose bores, counterbores or countersinks run into each other are refused:
/// one cut is left, not the holes they were.
fn count_copies(st: &ModelState, id: u64, at: Vec3, dir: Vec3, r: f64) -> std::result::Result<Copies, String> {
    let seen = seen_holes(st, id)?;
    count_copies_in_seen(&seen, at, dir, r)
}

/// The callout's text, one line each, the count on the first: for a thread of its own depth,
/// shorter than the hole, the thread first (ASME Y14.5, ISO 6410), then the drill and its extent;
/// then the counterbore or countersink. Both depths read from the face the hole starts on. A
/// tapped hole whose thread runs its length is one line, the thread in place of the drill.
pub fn text(c: &HoleCallout, style: &TextStyle) -> Result<Vec<String>> {
    Ok(text_with_measurements(c, style, Measurements::default())?.lines)
}

/// Warnings belong to the settings, never to the printed note.
pub struct CalloutText {
    pub lines: Vec<String>,
    pub warnings: Vec<String>,
}

/// As [`text`], with the requested precision and tolerance on each named length (#43555).
pub fn text_with_measurements(c: &HoleCallout, style: &TextStyle, mut measurements: Measurements) -> Result<CalloutText> {
    style.validate()?;
    measurements.validate()?;
    let mut warnings = Vec::new();
    let len = |mm: f64| length(mm, style, style.decimals).map(|shown| style.marker.written(&shown).into_owned());
    let (count, after) = match (c.count > 1, style.count) {
        (false, _) => (String::new(), String::new()),
        (true, CountPlace::Before) => (format!("{}× ", c.count), String::new()),
        (true, CountPlace::After) => (String::new(), format!(" (x{})", c.count)),
    };
    // A thread at least as deep as a blind hole runs its length: one line, as with no depth of
    // its own (the feature keeps a thread within the hole's wall, so it is never deeper).
    let thread_depth = match (c.thread_depth, &c.extent) {
        (Some(t), Extent::Blind { depth }) if t >= depth - 1e-9 * depth.max(1.0) => None,
        (t, _) => t,
    };
    let diameter = if c.thread.is_some() && thread_depth.is_none() {
        // A full-depth thread replaces the drill. Keep checking the length as before.
        len(c.diameter)?
    } else {
        measured_length("pilot_diameter", c.diameter, measurements.pilot_diameter.take(), style, &mut warnings)?
    };
    let extent = match c.extent {
        Extent::Through => format!(" {}", style.through),
        Extent::Blind { depth } => format!(" ↧ {}", len(depth)?),
    };
    let thread = c.thread.as_ref().map(|t| style.marker.written(&designation(t, c.thread_class.as_deref(), c.hand)).into_owned());
    let mut lines = match (thread, thread_depth) {
        (Some(t), Some(depth)) => vec![format!("{count}{t} ↧ {}", len(depth)?), format!("{DIAMETER_SIGN}{diameter}{extent}")],
        (Some(t), None) => vec![format!("{count}{t}{extent}")],
        (None, _) => vec![format!("{count}{DIAMETER_SIGN}{diameter}{extent}")],
    };
    match c.form {
        Form::Simple | Form::Drilled { .. } => {}
        Form::Counterbore { diameter, depth } => {
            let bore = measured_length("counterbore_diameter", diameter, measurements.counterbore_diameter.take(), style, &mut warnings)?;
            let depth = measured_length("counterbore_depth", depth, measurements.counterbore_depth.take(), style, &mut warnings)?;
            lines.push(format!("⌴ {DIAMETER_SIGN}{bore} ↧ {depth}"));
        }
        Form::Countersink { diameter, angle } => {
            lines.push(format!("⌵ {DIAMETER_SIGN}{} × {}°", len(diameter)?, style.marker.written(&degrees(angle)?)))
        }
    }
    if let Some(first) = lines.first_mut() {
        first.push_str(&after);
    }
    warnings.extend(measurements.unused_warnings());
    Ok(CalloutText { lines, warnings })
}

fn measured_length(name: &str, mm: f64, setting: Option<MeasurementStyle>, style: &TextStyle, warnings: &mut Vec<String>) -> Result<String> {
    use super::dimension::{DimensionTolerance, is_symmetric, shown_leaves_tolerance, tolerance_places};
    let setting = setting.unwrap_or_default();
    let nominal = length(mm, style, setting.decimals.unwrap_or(style.decimals))?;
    let Some(tolerance) = setting.tolerance else {
        return Ok(style.marker.written(&nominal).into_owned());
    };
    // Use the precision the callout actually needed, including a fourth inch digit or the
    // first significant digit of a small hole. The decimal mark is applied only on output.
    let decimals = nominal.split_once('.').map_or(0, |(_, digits)| digits.len() as u8);
    let scale = display_units::unit_scale(&style.units).0;
    let (tolerance, tolerance_decimals) = match tolerance {
        DimensionTolerance::PlusMinus { plus, minus } => {
            let places = tolerance_places(decimals, [plus, minus], scale);
            let shown = |v| display_units::format_value(v, Kind::Length, &style.units, places, &NumberFormat::default()).map(|n| n.value);
            let (upper, lower) = (shown(plus)?, shown(-minus)?);
            if upper <= lower || (plus != 0.0 && upper == 0.0) || (minus != 0.0 && lower == 0.0) {
                return Err(DocError::Invalid(format!("{name} tolerance is too small to show with {MAX_DECIMALS} decimals")));
            }
            let tolerance = if is_symmetric(plus, minus) {
                Tolerance::Symmetric { deviation: plus }
            } else {
                Tolerance::Deviations { upper: plus, lower: -minus }
            };
            (tolerance, places)
        }
        DimensionTolerance::Fit { fit } => (Tolerance::Fit { class: fit }, decimals),
        DimensionTolerance::Limits { .. } => return Err(DocError::Invalid(format!("{name} cannot have fixed limits"))),
    };
    let value = DimensionValue {
        nominal: mm,
        kind: Kind::Length,
        tolerance,
        presentation: TolerancePresentation::Deviations,
        role: Role::Normal,
        indicator: None,
        count: 1,
        not_to_scale: false,
    };
    let number = NumberFormat { marker: style.marker, ..Default::default() };
    let format = DimensionStyle { unit: style.units.clone(), number, decimals, tolerance_decimals, repeat: Repeat::Times };
    let mut formatted = format_dimension(&value, &format)?;
    // At a decimal tie the callout's length formatter can keep a different final digit
    // from a dimension's. Adding a tolerance must never change that nominal (even to zero).
    let shown = nominal.parse::<f64>().map_err(|_| DocError::Invalid(format!("cannot read the displayed {name}")))? / scale;
    if let Some((upper, lower)) = value.tolerance.deviations()
        && shown_leaves_tolerance(mm, shown, upper, lower)
    {
        warnings.push(format!("Rounding {name} puts its unrounded value outside the displayed tolerance."));
    }
    formatted.nominal = style.marker.written(&nominal).into_owned();
    Ok(formatted.plain())
}

/// A thread's designation with its tolerance class and hand: the class after the size, then `LH`
/// for a left-hand thread, each after a hyphen (ISO 965-1's designation of a metric thread,
/// `M22x1-6H-LH`; ASME B1.1's of a Unified one, `1/4-20 UNC-2B-LH`). A right-hand thread has no
/// mark of its hand.
fn designation(thread: &str, class: Option<&str>, hand: Option<ThreadHand>) -> String {
    let mut out = thread.to_string();
    if let Some(class) = class {
        out.push('-');
        out.push_str(class);
    }
    if hand == Some(ThreadHand::Left) {
        out.push_str("-LH");
    }
    out
}

/// A length in millimetres as the callout shows it: by the shared length formatter, as a
/// dimension's number is, so a callout and a dimension on one sheet read alike (including the
/// decimal mark, which is the formatter's and not the content language's). A positive length
/// that would read 0 at the style's decimals takes the decimals that show its first significant
/// digit instead (`⌀0.05`, never `⌀0`), as inch lengths already keep a meaningful fourth digit; one
/// too small to show even with [`MAX_DECIMALS`] is refused.
fn length(mm: f64, style: &TextStyle, decimals: u8) -> Result<String> {
    let nonzero = |s: &str| s.bytes().any(|b| (b'1'..=b'9').contains(&b));
    let shown = display_units::length_number(mm, &style.units, decimals);
    if mm.is_nan() || mm <= 0.0 || nonzero(&shown) {
        return Ok(shown);
    }
    // The decimals of its first significant digit, or one more where the binary value rounds
    // down there (0.0995 → 0.10).
    let value = mm * display_units::unit_scale(&style.units).0;
    let first = (-value.det_log10()).ceil();
    if first.is_finite() && first <= f64::from(MAX_DECIMALS) {
        let first = (first.max(0.0) as u8).max(decimals);
        for decimals in [first, first.saturating_add(1).min(MAX_DECIMALS)] {
            let shown = display_units::length_number(mm, &style.units, decimals);
            if nonzero(&shown) {
                return Ok(shown);
            }
        }
    }
    let unit: String = style.units.chars().take(32).collect();
    Err(DocError::Invalid(format!("a length of the hole is too small to show in {} with up to {MAX_DECIMALS} decimals", unit.escape_debug())))
}

/// The decimals an angle in a callout is shown with: the default drafting profile's angle
/// decimals, trailing zeros dropped, so a countersink reads `90°` or `82.5°` whatever decimals
/// its lengths take (ISO 129-1 writes angles in degrees).
const ANGLE_DECIMALS: u8 = 2;

/// An angle in radians, in degrees as the callout shows it.
fn degrees(radians: f64) -> Result<String> {
    let f = NumberFormat { trailing_zeros: false, ..NumberFormat::default() };
    let text = display_units::format_number(radians.to_degrees(), ANGLE_DECIMALS, &f)?.text;
    // Trailing zeros dropped leave a whole number's point behind (`90.`).
    Ok(text.trim_end_matches('.').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn style(units: &str, decimals: u8, language: &str) -> TextStyle {
        let through = if language.starts_with("de") { "DURCH" } else { "THRU" };
        TextStyle {
            units: units.into(),
            decimals,
            language: language.into(),
            count: CountPlace::Before,
            marker: DecimalMarker::Point,
            through: through.into(),
        }
    }

    fn callout(count: usize, extent: Extent, form: Form) -> HoleCallout {
        HoleCallout {
            count,
            diameter: 6.6,
            thread: None,
            thread_class: None,
            hand: None,
            thread_depth: None,
            unlike: 0,
            extent,
            form,
            start: [0.0; 3],
            start_face: String::new(),
            direction: [0.0, 0.0, -1.0],
        }
    }

    /// A tolerance never changes the digit a small hole kept at a rounding tie (#43555).
    #[test]
    fn callout_measurements_keep_the_nominal_at_a_decimal_tie() {
        use super::super::dimension::DimensionTolerance;
        let mut hole = callout(1, Extent::Through, Form::Simple);
        hole.diameter = 0.005;
        let style = style("mm", 2, "en");
        let measurements = Measurements {
            pilot_diameter: Some(MeasurementStyle { decimals: None, tolerance: Some(DimensionTolerance::PlusMinus { plus: 0.001, minus: 0.001 }) }),
            ..Default::default()
        };
        let plain = text(&hole, &style).unwrap();
        let toleranced = text_with_measurements(&hole, &style, measurements).unwrap();
        assert_eq!(plain, ["⌀0.01 THRU"]);
        assert_eq!(toleranced.lines, ["⌀0.01 ±0.001 THRU"]);
        assert_eq!(toleranced.warnings.len(), 1);
    }

    /// With the count after, it closes the first line, `(xN)`, and the other lines have none.
    #[test]
    fn text_can_put_the_count_after_the_first_line() {
        let after = TextStyle { count: CountPlace::After, ..style("mm", 1, "en") };
        let cb = callout(2, Extent::Through, Form::Counterbore { diameter: 11.0, depth: 6.8 });
        assert_eq!(text(&cb, &after).unwrap(), ["⌀6.6 THRU (x2)", "⌴ ⌀11.0 ↧ 6.8"]);
        let one = callout(1, Extent::Through, Form::Simple);
        assert_eq!(text(&one, &after).unwrap(), ["⌀6.6 THRU"]);
    }

    #[test]
    fn text_has_the_count_the_size_the_extent_and_the_top_form() {
        let en = style("mm", 1, "en");
        let cb = callout(2, Extent::Through, Form::Counterbore { diameter: 11.0, depth: 6.8 });
        assert_eq!(text(&cb, &en).unwrap(), ["2× ⌀6.6 THRU", "⌴ ⌀11.0 ↧ 6.8"]);
        let cs = callout(1, Extent::Blind { depth: 12.0 }, Form::Countersink { diameter: 12.0, angle: 90f64.to_radians() });
        assert_eq!(text(&cs, &en).unwrap(), ["⌀6.6 ↧ 12.0", "⌵ ⌀12.0 × 90°"]);
        let mut tapped = callout(1, Extent::Blind { depth: 12.0 }, Form::Simple);
        tapped.thread = Some("M8".into());
        assert_eq!(text(&tapped, &style("mm", 0, "en")).unwrap(), ["M8 ↧ 12"]);
        assert_eq!(text(&callout(1, Extent::Through, Form::Simple), &style("in", 2, "en")).unwrap(), ["⌀0.2598 THRU"]);
        // Any length unit a drawing may fix, such as yards or micrometres.
        assert_eq!(text(&callout(1, Extent::Through, Form::Simple), &style("um", 0, "en")).unwrap(), ["⌀6600 THRU"]);
    }

    #[test]
    fn a_thread_of_its_own_depth_gets_its_own_line() {
        let mut c = callout(2, Extent::Blind { depth: 15.0 }, Form::Simple);
        c.diameter = 6.75;
        c.thread = Some("M8".into());
        assert_eq!(text(&c, &style("mm", 2, "en")).unwrap(), ["2× M8 ↧ 15.00"]);
        c.thread_depth = Some(10.0);
        assert_eq!(text(&c, &style("mm", 2, "en")).unwrap(), ["2× M8 ↧ 10.00", "⌀6.75 ↧ 15.00"]);
        // As deep as the hole, or (never from the model, which keeps a thread within the wall)
        // deeper: the thread runs its length, one line as before, never two that disagree.
        for t in [15.0, 16.0] {
            c.thread_depth = Some(t);
            assert_eq!(text(&c, &style("mm", 2, "en")).unwrap(), ["2× M8 ↧ 15.00"]);
        }
        // Through: the thread's line keeps its own depth (from the start face, the counterbore's
        // 4 included), and no blind depth is shown anywhere.
        c.thread_depth = Some(14.0);
        c.extent = Extent::Through;
        c.form = Form::Counterbore { diameter: 14.0, depth: 4.0 };
        assert_eq!(text(&c, &style("mm", 2, "de")).unwrap(), ["2× M8 ↧ 14.00", "⌀6.75 DURCH", "⌴ ⌀14.00 ↧ 4.00"]);
    }

    /// BTUSALLC/solidcraft issue 19: the class after the size, then `-LH` (ISO 965-1, ASME B1.1).
    #[test]
    fn a_threads_class_and_hand_follow_its_size() {
        let mut c = callout(1, Extent::Blind { depth: 15.0 }, Form::Simple);
        c.thread = Some("M22x1".into());
        c.thread_class = Some("6H".into());
        c.hand = Some(ThreadHand::Left);
        assert_eq!(text(&c, &style("mm", 2, "en")).unwrap(), ["M22x1-6H-LH ↧ 15.00"]);
        c.thread_depth = Some(10.0);
        assert_eq!(text(&c, &style("mm", 2, "en")).unwrap(), ["M22x1-6H-LH ↧ 10.00", "⌀6.60 ↧ 15.00"]);
        assert_eq!(designation("1/4-20 UNC", Some("2B"), Some(ThreadHand::Right)), "1/4-20 UNC-2B");
        assert_eq!(designation("1/4-20 UNC", Some("2B"), Some(ThreadHand::Left)), "1/4-20 UNC-2B-LH");
        assert_eq!(designation("M10", None, Some(ThreadHand::Left)), "M10-LH");
        assert_eq!(designation("M8", None, Some(ThreadHand::Right)), "M8");
    }

    /// BTUSALLC/solidcraft issue 20: the thread's designation is the catalogue's, however typed.
    #[test]
    fn a_metric_thread_is_shown_by_its_standard_designation() {
        let shown = |t: &str| crate::tapped_thread(t).ok().map(|t| t.designation);
        assert_eq!(shown(" m8x1 ").as_deref(), Some("M8x1"));
        assert_eq!(shown("M8X1").as_deref(), Some("M8x1"));
        assert_eq!(shown("M8").as_deref(), Some("M8"));
        assert_eq!(shown("M8x1.25").as_deref(), Some("M8"), "coarse: no pitch (ISO 261)");
    }

    /// BTUSALLC/solidcraft issue 20: an angle with decimals of its own; a small length never 0;
    /// the numbers and the diameter sign as a dimension's on the same sheet, in any language.
    #[test]
    fn angles_and_small_lengths_read_as_a_drawing_writes_them() {
        let cs = |angle: f64| callout(1, Extent::Through, Form::Countersink { diameter: 12.0, angle: angle.to_radians() });
        assert_eq!(text(&cs(90.0), &style("mm", 6, "en")).unwrap(), ["⌀6.600000 THRU", "⌵ ⌀12.000000 × 90°"]);
        assert_eq!(text(&cs(82.0), &style("in", 0, "en")).unwrap(), ["⌀0.2598 THRU", "⌵ ⌀0.4724 × 82°"]);
        assert_eq!(text(&cs(82.5), &style("mm", 0, "en")).unwrap(), ["⌀7 THRU", "⌵ ⌀12 × 82.5°"]);
        assert_eq!(ANGLE_DECIMALS, crate::drafting_profile::DraftingProfile::default().angle_decimals);
        // 90° made from radians and back is not exactly 90.
        assert_eq!(degrees(std::f64::consts::FRAC_PI_2).unwrap(), "90");
        let mut tiny = callout(1, Extent::Blind { depth: 0.2 }, Form::Simple);
        tiny.diameter = 0.05;
        assert_eq!(text(&tiny, &style("mm", 0, "en")).unwrap(), ["⌀0.05 ↧ 0.2"]);
        assert_eq!(text(&tiny, &style("mm", 3, "en")).unwrap(), ["⌀0.050 ↧ 0.200"]);
        assert_eq!(text(&tiny, &style("um", 0, "en")).unwrap(), ["⌀50 ↧ 200"]);
        // Too small to show even with every decimal: refused, never `⌀0`.
        tiny.diameter = 1e-7;
        assert!(text(&tiny, &style("mm", 0, "en")).unwrap_err().to_string().contains("too small to show"));
        // A dimension and a callout on one German sheet read alike: the decimal mark is the
        // shared formatter's, not the language's, and the diameter sign is the dimensions'.
        let c = callout(1, Extent::Through, Form::Simple);
        let dimension = super::super::dimension::reading_label(super::super::dimension::LabelKind::Diameter, 6.6, "mm", 2);
        assert_eq!(text(&c, &style("mm", 2, "de-DE")).unwrap(), [format!("{dimension} DURCH")]);
        assert_eq!(dimension, "⌀6.60");
    }

    /// A through hole ends with the style's word, which the engine reads in the drawing's language
    /// (#22084); one that is empty, too long or has a control character is refused.
    #[test]
    fn a_through_hole_ends_with_the_styles_word() {
        let through = callout(6, Extent::Through, Form::Simple);
        let word = |w: &str| TextStyle { through: w.into(), ..style("mm", 1, "fr") };
        assert_eq!(text(&through, &word("DÉBOUCHANT")).unwrap(), ["6× ⌀6.6 DÉBOUCHANT"]);
        assert_eq!(text(&through, &word("貫通")).unwrap(), ["6× ⌀6.6 貫通"]);
        // A word's own point is a letter's, not a decimal mark: a comma drawing keeps it.
        let abbreviated = TextStyle { marker: DecimalMarker::Comma, ..word("СКВОЗН.") };
        assert_eq!(text(&through, &abbreviated).unwrap(), ["6× ⌀6,6 СКВОЗН."]);
        for bad in ["", "  ", "A\nB", "W".repeat(MAX_WORD_BYTES + 1).as_str()] {
            assert!(text(&through, &word(bad)).is_err(), "{bad:?}");
        }
    }

    /// With the drawing's decimal comma every number of a callout writes a comma, its sizes and
    /// depths, a thread's pitch and a countersink's angle, as the dimensions beside it (#22084).
    #[test]
    fn a_comma_drawings_callout_writes_its_numbers_with_a_comma() {
        let comma = |units: &str, decimals: u8| TextStyle { marker: DecimalMarker::Comma, ..style(units, decimals, "de") };
        let mut c = callout(2, Extent::Blind { depth: 15.0 }, Form::Counterbore { diameter: 11.0, depth: 6.8 });
        c.thread = Some("M6x0.75".into());
        c.thread_depth = Some(10.0);
        assert_eq!(text(&c, &comma("mm", 2)).unwrap(), ["2× M6x0,75 ↧ 10,00", "⌀6,60 ↧ 15,00", "⌴ ⌀11,00 ↧ 6,80"]);
        let cs = callout(1, Extent::Through, Form::Countersink { diameter: 12.0, angle: 82.5_f64.to_radians() });
        assert_eq!(text(&cs, &comma("mm", 1)).unwrap(), ["⌀6,6 DURCH", "⌵ ⌀12,0 × 82,5°"]);
        assert_eq!(text(&cs, &comma("in", 0)).unwrap(), ["⌀0,2598 DURCH", "⌵ ⌀0,4724 × 82,5°"]);
        // The point drawing is as before.
        assert_eq!(text(&cs, &style("mm", 1, "en")).unwrap(), ["⌀6.6 THRU", "⌵ ⌀12.0 × 82.5°"]);
    }

    #[test]
    fn a_bad_style_or_point_is_refused() {
        let c = callout(1, Extent::Through, Form::Simple);
        for bad in [style("furlong", 1, "en"), style("mm", 7, "en"), style("mm", 1, "e"), style("mm", 1, "en_GB"), style("mm", 1, "")] {
            assert!(text(&c, &bad).is_err(), "{bad:?}");
        }
        for point in ["", "a\nb", &"p".repeat(MAX_POINT_BYTES + 1)] {
            assert!(HoleRef { feature: 1, point: Some(point.into()) }.validate().is_err(), "{point:?}");
        }
        assert!(HoleRef { feature: 1, point: Some("p3".into()) }.validate().is_ok());
    }

    /// Verbatim pre-optimization `relation(a, b)` for parity and A+B benchmarking.
    fn naive_relation(a: &Seen, b: &Seen) -> bore_copies::Relation {
        use bore_copies::Relation;
        let walls = |s: &Seen| s.walls.iter().enumerate().map(|(i, w)| bore_of(s, w, i == 0)).collect::<Vec<_>>();
        let (wa, wb) = (walls(a), walls(b));
        let (Some(first_a), Some(first_b)) = (wa.first(), wb.first()) else { return Relation::Apart };
        if bore_copies::relate(first_a, first_b) == Relation::Same {
            return Relation::Same;
        }
        let together = wa.iter().any(|x| wb.iter().any(|y| bore_copies::relate(x, y) == Relation::RunTogether));
        if together { Relation::RunTogether } else { Relation::Apart }
    }

    /// Verbatim pre-optimization `count_copies` core over `seen: &[Seen]` for parity and A+B benchmarking.
    fn naive_count_copies(seen: &[Seen], at: Vec3, dir: Vec3, r: f64) -> std::result::Result<Copies, String> {
        use bore_copies::Relation;
        let own = seen.iter().find(|s| !s.copy && coaxial(at, dir, s.on, s.dir, r)).ok_or("the hole itself is not among its bores")?;
        if let Reach::Unread(why) = &own.reach {
            return Err(format!("the hole's own depth could not be read: {why}"));
        }
        for (i, a) in seen.iter().enumerate() {
            for c in seen.iter().skip(i + 1) {
                if naive_relation(a, c) == Relation::RunTogether {
                    return Err("two of the feature's bores run into each other, so they are no longer separate holes".into());
                }
            }
        }
        let mut counted: Vec<&Seen> = Vec::new();
        let mut copies = Copies::default();
        for s in seen.iter().filter(|s| s.copy) {
            let known = seen.iter().any(|h| !h.copy && naive_relation(s, h) == Relation::Same)
                || counted.iter().any(|c| naive_relation(s, c) == Relation::Same);
            if known {
                continue;
            }
            counted.push(s);
            if is_alike(s, own) {
                copies.alike += 1;
            } else {
                copies.unlike += 1;
            }
        }
        Ok(copies)
    }

    fn unit_vec(x: f64, y: f64, z: f64) -> Vec3 {
        let len = (x * x + y * y + z * z).sqrt();
        Vec3::new(x / len, y / len, z / len)
    }

    fn through_seen(on: Vec3, dir: Vec3, radius: f64, copy: bool, alike: bool) -> Seen {
        let loops = if alike { vec![[0, 1, 1], [0, 1, 1]] } else { vec![[0, 2, 1]] };
        Seen {
            on,
            dir,
            walls: vec![Wall { radius, span: None }],
            reach: Reach::Through,
            faces: vec![HoleFace { part: Part::Bore, shape: Some(Shape::Cylinder { radius }), loops }],
            copy,
        }
    }

    fn blind_seen(on: Vec3, dir: Vec3, radius: f64, floor_t: f64, start_t: f64, copy: bool, alike: bool) -> Seen {
        let depth = (start_t - floor_t).abs();
        let loops = if alike { vec![[0, 1, 1], [1, 0, 1]] } else { vec![[0, 2, 1]] };
        Seen {
            on,
            dir,
            walls: vec![Wall { radius, span: Some([floor_t.min(start_t), floor_t.max(start_t)]) }],
            reach: Reach::Blind(Blind { floor: on + dir * floor_t, start: on + dir * start_t }),
            faces: vec![
                HoleFace { part: Part::Bore, shape: Some(Shape::Cylinder { radius }), loops },
                HoleFace { part: Part::Bore, shape: Some(Shape::Plane { depth, faces_up: true }), loops: vec![[1, 0, 0]] },
            ],
            copy,
        }
    }

    fn counterbored_seen(
        on: Vec3,
        dir: Vec3,
        bore_r: f64,
        cbore_r: f64,
        cbore_span: Option<[f64; 2]>,
        reach: Reach,
        copy: bool,
        alike: bool,
    ) -> Seen {
        let loops = if alike { vec![[0, 1, 1], [1, 0, 1]] } else { vec![[0, 2, 1]] };
        Seen {
            on,
            dir,
            walls: vec![Wall { radius: bore_r, span: None }, Wall { radius: cbore_r, span: cbore_span }],
            reach,
            faces: vec![
                HoleFace { part: Part::Bore, shape: Some(Shape::Cylinder { radius: bore_r }), loops },
                HoleFace { part: Part::Counterbore, shape: Some(Shape::Cylinder { radius: cbore_r }), loops: vec![[1, 1, 1]] },
            ],
            copy,
        }
    }

    /// What the callout reads of a hole's wall and of how its faces are bounded.
    #[cfg(feature = "solidcore")]
    struct Expected {
        /// Each wall's radius and height.
        walls: Vec<(f64, f64)>,
        /// The blind hole's depth.
        depth: Option<f64>,
        /// Each face's part and boundaries, and the same of the mirrored copy when it differs.
        faces: Vec<(Part, Vec<[usize; 3]>)>,
        copy: Option<Vec<(Part, Vec<[usize; 3]>)>>,
    }

    /// A plate 120 by 40 by 10 (X from -60 to 60) with a hole of 6 drilled down from its top at
    /// x = 20, y = 20, `fields` added to the feature, its mirrored copy at x = -20 and then a box cut
    /// out (its corner and size). The state, and the hole's feature.
    #[cfg(feature = "solidcore")]
    fn drilled_plate(fields: &str, cut: Option<(Vec3, [&str; 3])>) -> (ModelState, u64) {
        let block = |corner: Vec3, [length, width, height]: [&str; 3], operation| FeatureKind::Box {
            corner: crate::point_expr(corner),
            length: length.into(),
            width: width.into(),
            height: height.into(),
            operation,
            centred: false,
            turn: None,
        };
        let mut doc = Document::new("drilled plate");
        let plate = block(Vec3::new(-60.0, 0.0, 0.0), ["120", "40", "10"], crate::Operation::NewBody);
        doc.add_feature(plate, Some("Plate")).unwrap();
        let hole = format!(r#"{{"type": "hole", "position": [20, 20, 10], "direction": [0, 0, -1], "diameter": "6"{fields}}}"#);
        let hole = doc.add_feature(serde_json::from_str(&hole).unwrap(), Some("Hole")).unwrap();
        let mirror = format!(r#"{{"type": "mirror", "features": [{hole}], "plane": {{"type": "origin", "name": "YZ"}}}}"#);
        doc.add_feature(serde_json::from_str(&mirror).unwrap(), Some("Copy")).unwrap();
        if let Some((corner, size)) = cut {
            doc.add_feature(block(corner, size, crate::Operation::Cut), Some("Cut")).unwrap();
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        for f in &doc.features {
            assert_eq!(model.result(f.id).and_then(|r| r.error.clone()), None, "{}", f.name);
        }
        ((*model.state()).clone(), hole)
    }

    /// Everything `seen` holds, each number to its last bit.
    #[cfg(feature = "solidcore")]
    fn written(seen: &[Seen]) -> Vec<String> {
        let one = |s: &Seen| {
            let walls: Vec<_> = s.walls.iter().map(|w| (w.radius, w.span)).collect();
            let reach = match &s.reach {
                Reach::Through => "through".to_string(),
                Reach::Blind(b) => format!("{:?} {:?}", b.floor, b.start),
                Reach::Unread(why) => why.clone(),
            };
            let faces: Vec<_> = s.faces.iter().map(|f| (f.part, f.shape, &f.loops)).collect();
            format!("{:?} {:?} {walls:?} {reach} {faces:?} {}", s.on, s.dir, s.copy)
        };
        seen.iter().map(one).collect()
    }

    /// The walls, the depth and the boundaries of a hole's faces are the ones worked out by hand, for
    /// a plain, stepped, countersunk, blind and pointed hole, one whose wall a slit parts and a copy a
    /// later cut notches. The same body in a kernel that gives no record reads the same to the last
    /// bit, and nobody asks for its record (#42580).
    #[test]
    #[cfg(feature = "solidcore")]
    fn the_holes_of_a_body_whose_kernel_gives_no_record_are_read() {
        use crate::sheet_surface_shadow::tests::sampled_once::{Gives, hold_giving};
        use Part::{Bore, Counterbore, Countersink};
        // A boundary is `[runs against the hole's own faces, runs against others, closed by a seam]`.
        // `mouth` ends a wall on the plate, `step` on the hole's next face.
        let (mouth, step) = ([0, 1, 1], [1, 0, 1]);
        let through = || vec![(Bore, vec![mouth, mouth])];
        let cases = [
            ("through", "", None, Expected { walls: vec![(3.0, 10.0)], depth: None, faces: through(), copy: None }),
            (
                "counterbored",
                r#", "hole": {"type": "counterbore", "cb_diameter": "11", "cb_depth": "4"}"#,
                None,
                Expected {
                    walls: vec![(3.0, 6.0), (5.5, 4.0)],
                    depth: None,
                    faces: vec![(Bore, vec![mouth, step]), (Counterbore, vec![mouth, step]), (Counterbore, vec![[1, 0, 0]; 2])],
                    copy: None,
                },
            ),
            // At 90 degrees the cone goes from 6 to 3 across in as much depth.
            (
                "countersunk",
                r#", "hole": {"type": "countersink", "cs_diameter": "12", "cs_angle": "90"}"#,
                None,
                Expected {
                    walls: vec![(3.0, 7.0), (6.0, 3.0)],
                    depth: None,
                    faces: vec![(Bore, vec![mouth, step]), (Countersink, vec![mouth, step])],
                    copy: None,
                },
            ),
            (
                "blind",
                r#", "depth": "6""#,
                None,
                Expected { walls: vec![(3.0, 6.0)], depth: Some(6.0), faces: vec![(Bore, vec![mouth, step]), (Bore, vec![[1, 0, 0]])], copy: None },
            ),
            // The depth is to the shoulder; the point's one boundary meets the wall, closed by its seam.
            (
                "pointed",
                r#", "depth": "6", "hole": {"type": "drilled", "tip_angle": "118"}"#,
                None,
                Expected { walls: vec![(3.0, 6.0)], depth: Some(6.0), faces: vec![(Bore, vec![mouth, step]), (Bore, vec![step])], copy: None },
            ),
            // A slit from z = 4 to 6 parts the wall in two, each ending on the plate at both ends.
            (
                "parted",
                "",
                Some((Vec3::new(10.0, -1.0, 4.0), ["20", "42", "2"])),
                Expected {
                    walls: vec![(3.0, 10.0)],
                    depth: None,
                    faces: vec![(Bore, vec![mouth, mouth]), (Bore, vec![mouth, mouth])],
                    copy: Some(through()),
                },
            ),
            // The notch takes the half of the copy's mouth past y = 20 down to z = 8: the mouth meets the
            // top, the notch's floor, and between them its side at either end.
            (
                "notched copy",
                "",
                Some((Vec3::new(-30.0, 20.0, 8.0), ["20", "10", "3"])),
                Expected { walls: vec![(3.0, 10.0)], depth: None, faces: through(), copy: Some(vec![(Bore, vec![mouth, [0, 4, 1]])]) },
            ),
        ];
        for (what, fields, cut, want) in cases {
            let (state, hole) = drilled_plate(fields, cut);
            let seen = seen_holes(&state, hole).unwrap();
            assert_eq!(seen.iter().filter(|s| s.copy).count(), 1, "{what}");
            assert_eq!(seen.len(), 2, "{what}");
            for s in &seen {
                let walls: Vec<_> = s.walls.iter().map(|w| (w.radius, w.span.map(|[lo, hi]| hi - lo).unwrap())).collect();
                assert_eq!(walls.len(), want.walls.len(), "{what}: {walls:?}");
                let near = |(a, b): (&(f64, f64), &(f64, f64))| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
                assert!(walls.iter().zip(&want.walls).all(near), "{what}: {walls:?}");
                match (&s.reach, want.depth) {
                    (Reach::Through, None) => {}
                    (Reach::Blind(b), Some(depth)) => assert!(((b.start - b.floor).len() - depth).abs() < 1e-9, "{what}"),
                    _ => panic!("{what}: its depth is not {:?}", want.depth),
                }
                let mut faces: Vec<_> = s.faces.iter().map(|f| (f.part, f.loops.clone())).collect();
                let mut wanted = want.copy.clone().filter(|_| s.copy).unwrap_or_else(|| want.faces.clone());
                for list in [&mut faces, &mut wanted] {
                    list.sort_by_key(|(part, loops)| (format!("{part:?}"), loops.clone()));
                }
                assert_eq!(faces, wanted, "{what}, copy: {}", s.copy);
            }
            let copies = count_copies_in_seen(&seen, Vec3::new(20.0, 20.0, 10.0), -Vec3::Z, 3.0).unwrap();
            let alike = usize::from(want.copy.is_none());
            assert_eq!(copies, Copies { alike, unlike: 1 - alike }, "{what}");

            // The names stay the ones worked out for the solidcore body: this is about what is read of
            // the faces they name.
            let held_giving = |gives: Gives| {
                let mut held = state.clone();
                held.bodies.iter_mut().for_each(|b| b.body = hold_giving(&b.body, gives));
                held
            };
            let held = held_giving(Gives { record: false, ..Gives::ALL });
            let read = seen_holes(&held, hole).unwrap_or_else(|e| panic!("{what}, held: {e}"));
            assert_eq!(written(&read), written(&seen), "{what}");
            for b in &held.bodies {
                assert_eq!(b.body.held_record_reads(), Some((false, 0)), "{what}: {:?}", solidcraft_kernel::record_reads().sites);
            }
            // Without the ends of its walls, whether two holes meet isn't known.
            let refused = seen_holes(&held_giving(Gives { record: false, vertices: false, ..Gives::ALL }), hole).err();
            assert_eq!(refused.as_deref(), Some("a face of a bore could not be read"), "{what}");
        }
    }

    fn assert_copies_parity(seen: &[Seen], at: Vec3, dir: Vec3, r: f64) -> std::result::Result<Copies, String> {
        let expected = naive_count_copies(seen, at, dir, r);
        let actual = count_copies_in_seen(seen, at, dir, r);
        assert_eq!(actual, expected);
        actual
    }

    #[test]
    fn count_copies_parity_empty_single_and_unread() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        // Empty input: own hole missing.
        let err = assert_copies_parity(&[], Vec3::new(0.0, 0.0, 0.0), z, 3.0).unwrap_err();
        assert_eq!(err, "the hole itself is not among its bores");

        // Single own hole, zero copies.
        let one = vec![through_seen(Vec3::new(0.0, 0.0, 0.0), z, 3.0, false, true)];
        let res = assert_copies_parity(&one, Vec3::new(0.0, 0.0, 0.0), z, 3.0).unwrap();
        assert_eq!(res, Copies { alike: 0, unlike: 0 });

        // Copy only (no non-copy original).
        let copy_only = vec![through_seen(Vec3::new(0.0, 0.0, 0.0), z, 3.0, true, true)];
        assert!(assert_copies_parity(&copy_only, Vec3::new(0.0, 0.0, 0.0), z, 3.0).is_err());

        // Own hole with unread depth must report unread error even if other holes run together.
        let unread = vec![
            Seen {
                on: Vec3::new(0.0, 0.0, 0.0),
                dir: z,
                walls: vec![Wall { radius: 3.0, span: None }],
                reach: Reach::Unread("no start face".into()),
                faces: Vec::new(),
                copy: false,
            },
            through_seen(Vec3::new(1.0, 0.0, 0.0), z, 3.0, true, true),
        ];
        let err = assert_copies_parity(&unread, Vec3::new(0.0, 0.0, 0.0), z, 3.0).unwrap_err();
        assert_eq!(err, "the hole's own depth could not be read: no start face");
    }

    #[test]
    fn count_copies_parity_large_parallel_grid() {
        let z = Vec3::new(0.0, 0.0, -1.0);
        let r = 3.0;
        let mut seen = Vec::new();
        // 12x12 grid = 144 holes, mix of originals (including one placed after copies), alike & unlike copies.
        for row in 0usize..12usize {
            for col in 0usize..12usize {
                let idx: usize = row * 12 + col;
                let is_original = idx == 0 || idx == 37 || idx == 121;
                let alike = !idx.is_multiple_of(7usize);
                seen.push(through_seen(Vec3::new((col as f64) * 20.0, (row as f64) * 20.0, 0.0), z, r, !is_original, alike));
            }
        }
        let res = assert_copies_parity(&seen, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap();
        assert_eq!(res.alike + res.unlike, 141);
        assert!(res.unlike > 0);

        // 1x40 row along Y (exercises sweeping along the second projected axis) and 40x1 row along X.
        let mut row_y = Vec::new();
        let mut row_x = Vec::new();
        for i in 0usize..40usize {
            let alike = i == 0 || !i.is_multiple_of(5usize);
            row_y.push(through_seen(Vec3::new(0.0, (i as f64) * 15.0, 0.0), z, r, i != 0, alike));
            row_x.push(through_seen(Vec3::new((i as f64) * 15.0, 0.0, 0.0), z, r, i != 0, alike));
        }
        assert_eq!(assert_copies_parity(&row_y, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap(), Copies { alike: 32, unlike: 7 });
        assert_eq!(assert_copies_parity(&row_x, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap(), Copies { alike: 32, unlike: 7 });
    }

    #[test]
    fn count_copies_parity_mixed_tilted_and_orthogonal_axes() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let r = 2.5;
        let mut seen = vec![through_seen(Vec3::new(0.0, 0.0, 0.0), z, r, false, true)];

        // Orthogonal axes (+X, -X, +Y, -Y, +Z, -Z) and 45-degree tilted axes.
        let axes = [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
            unit_vec(1.0, 1.0, 0.0),
            unit_vec(1.0, 0.0, 1.0),
            unit_vec(0.0, 1.0, -1.0),
        ];
        for (a_idx, &axis) in axes.iter().enumerate() {
            for k in 0usize..6usize {
                let offset = 40.0 + (a_idx as f64) * 50.0 + (k as f64) * 18.0;
                let pos = Vec3::new(offset, (k as f64) * 45.0, (a_idx as f64) * 60.0 + (k as f64) * 31.0);
                seen.push(through_seen(pos, axis, r, true, !k.is_multiple_of(3usize)));
            }
        }
        // Radial ring of 72 axes in the YZ plane (tests non-X primary axis sweep and antiparallel pairs).
        for step in 0usize..72usize {
            let theta = (step as f64) * (2.0 * std::f64::consts::PI / 72.0);
            let axis = Vec3::new(0.0, theta.det_cos(), theta.det_sin());
            let pos = Vec3::new(300.0 + (step as f64) * 12.0, 100.0 * theta.det_cos(), 100.0 * theta.det_sin());
            seen.push(through_seen(pos, axis, r, true, true));
        }
        assert_copies_parity(&seen, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap();

        // Transitive near-parallel tilt chain (0 deg, 0.015 deg, 0.030 deg, 0.045 deg):
        // adjacent pairs are parallel (< PARALLEL_DEG = 0.0256 deg) across distinct clusters!
        // Place the 0.015 deg and 0.030 deg holes 400 mm apart along Z and 1.0 mm apart laterally so they run together.
        let tilt = |deg: f64| {
            let rad = deg.to_radians();
            Vec3::new(rad.det_sin(), 0.0, rad.det_cos())
        };
        let chain_ok = vec![
            through_seen(Vec3::new(0.0, 0.0, 0.0), tilt(0.0), r, false, true),
            through_seen(Vec3::new(20.0, 0.0, 0.0), tilt(0.015), r, true, true),
            through_seen(Vec3::new(40.0, 0.0, 0.0), tilt(0.030), r, true, true),
            through_seen(Vec3::new(60.0, 0.0, 0.0), tilt(0.045), r, true, true),
        ];
        assert_eq!(assert_copies_parity(&chain_ok, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap(), Copies { alike: 3, unlike: 0 });

        // Cross-cluster RunTogether with large axial separation (400 mm) between 0.015 deg and 0.030 deg axes.
        let d15 = tilt(0.015);
        let d30 = tilt(0.030);
        let p_b = Vec3::new(20.0, 0.0, 0.0) + d15 * 400.0 + Vec3::new(1.0, 0.0, 0.0);
        let chain_hit = vec![
            through_seen(Vec3::new(0.0, 0.0, 0.0), tilt(0.0), r, false, true),
            through_seen(Vec3::new(20.0, 0.0, 0.0), d15, r, true, true),
            through_seen(p_b, d30, r, true, true),
            through_seen(Vec3::new(80.0, 0.0, 0.0), tilt(0.045), r, true, true),
        ];
        assert!(assert_copies_parity(&chain_hit, Vec3::new(0.0, 0.0, 0.0), z, r).is_err());
    }

    #[test]
    fn count_copies_parity_coaxial_duplicates_and_antiparallel() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let r = 3.0;
        let seen = vec![
            // Own hole at origin along +Z.
            through_seen(Vec3::new(0.0, 0.0, 0.0), z, r, false, true),
            // Coaxial duplicate on own hole with opposite-facing (-Z) axis and origin shifted by +1000 along Z.
            through_seen(Vec3::new(0.0, 0.0, 1000.0), -z, r, true, true),
            // Copy placed BEFORE an original at (50, 0, 0): must still be deduplicated by the later original!
            through_seen(Vec3::new(50.0, 0.0, 200.0), -z, r, true, true),
            // First copy at (20, 0, 0) (alike) and two coaxial duplicates of it (same & antiparallel, shifted along Z).
            through_seen(Vec3::new(20.0, 0.0, 0.0), z, r, true, true),
            through_seen(Vec3::new(20.0, 0.0, -500.0), -z, r, true, false),
            through_seen(Vec3::new(20.0, 0.0, 250.0), z, r, true, true),
            // Original at (50, 0, 0) appearing AFTER its copy at index 2.
            through_seen(Vec3::new(50.0, 0.0, 0.0), z, r, false, true),
            // Distinct unlike copy at (80, 0, 0).
            through_seen(Vec3::new(80.0, 0.0, 0.0), -z, r, true, false),
        ];
        let res = assert_copies_parity(&seen, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap();
        assert_eq!(res, Copies { alike: 1, unlike: 1 });

        // Coaxial blind holes: shared stretch -> Same (dedup), disjoint opposite-face stretches -> Apart (counted).
        let blind = vec![
            blind_seen(Vec3::new(0.0, 0.0, 0.0), z, r, 3.0, 10.0, false, true),
            // Coaxial with own, overlapping stretch [5, 12] -> Same.
            blind_seen(Vec3::new(0.0, 0.0, 0.0), -z, r, -12.0, -5.0, true, true),
            // Coaxial with own, disjoint stretch [-10, -3] -> Apart (counted!).
            blind_seen(Vec3::new(0.0, 0.0, 0.0), z, r, -10.0, -3.0, true, true),
            // Duplicate of the disjoint blind copy above -> Same with earlier counted copy.
            blind_seen(Vec3::new(0.0, 0.0, 0.0), -z, r, 4.0, 9.0, true, false),
        ];
        let blind_res = assert_copies_parity(&blind, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap();
        assert_eq!(blind_res, Copies { alike: 1, unlike: 0 });
    }

    #[test]
    fn count_copies_parity_run_together_bores_and_counterbores() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let r = 3.0;

        // Overlapping, exact tangent, and just-inside-tangent tolerance all return RunTogether error.
        for x in [4.0, 6.0, 6.0 * (1.0 + 5.0e-7)] {
            let hit = vec![through_seen(Vec3::new(0.0, 0.0, 0.0), z, r, false, true), through_seen(Vec3::new(x, 0.0, 0.0), -z, r, true, true)];
            let err = assert_copies_parity(&hit, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap_err();
            assert_eq!(err, "two of the feature's bores run into each other, so they are no longer separate holes");
        }

        // Just past tangent tolerance: separate holes.
        let clear = vec![
            through_seen(Vec3::new(0.0, 0.0, 0.0), z, r, false, true),
            through_seen(Vec3::new(6.0 * (1.0 + 2.0e-5), 0.0, 0.0), -z, r, true, true),
        ];
        assert_eq!(assert_copies_parity(&clear, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap(), Copies { alike: 1, unlike: 0 });

        // Counterbored holes: main bores apart (10 mm apart, bore_r = 3), counterbore rims overlap (cbore_r = 5.5 -> sum 11).
        let cb_hit = vec![
            counterbored_seen(Vec3::new(0.0, 0.0, 0.0), z, 3.0, 5.5, Some([0.0, 4.0]), Reach::Through, false, true),
            counterbored_seen(Vec3::new(10.0, 0.0, 0.0), z, 3.0, 5.5, Some([2.0, 6.0]), Reach::Through, true, true),
        ];
        assert!(assert_copies_parity(&cb_hit, Vec3::new(0.0, 0.0, 0.0), z, 3.0).is_err());

        // Same counterbored holes with disjoint counterbore axial spans: separate!
        let cb_disjoint = vec![
            counterbored_seen(Vec3::new(0.0, 0.0, 0.0), z, 3.0, 5.5, Some([0.0, 4.0]), Reach::Through, false, true),
            counterbored_seen(Vec3::new(10.0, 0.0, 0.0), z, 3.0, 5.5, Some([10.0, 14.0]), Reach::Through, true, true),
        ];
        assert_eq!(assert_copies_parity(&cb_disjoint, Vec3::new(0.0, 0.0, 0.0), z, 3.0).unwrap(), Copies { alike: 1, unlike: 0 });
    }

    #[test]
    fn count_copies_parity_degenerate_and_non_finite_fallback() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let r = 3.0;
        let seen = vec![
            through_seen(Vec3::new(0.0, 0.0, 0.0), z, r, false, true),
            // Regular copy.
            through_seen(Vec3::new(20.0, 0.0, 0.0), z, r, true, true),
            // Non-unit axis (length 3.0) coaxial duplicate of (20, 0, 0).
            through_seen(Vec3::new(20.0, 0.0, 50.0), Vec3::new(0.0, 0.0, 3.0), r, true, true),
            // Zero axis -> fallback.
            through_seen(Vec3::new(40.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0), r, true, false),
            // NaN origin -> fallback.
            through_seen(Vec3::new(f64::NAN, 0.0, 0.0), z, r, true, false),
            // Infinite origin -> fallback.
            through_seen(Vec3::new(f64::INFINITY, 0.0, 0.0), z, r, true, false),
            // NaN axis -> fallback.
            through_seen(Vec3::new(60.0, 0.0, 0.0), Vec3::new(0.0, f64::NAN, 1.0), r, true, false),
            // Negative radius -> fallback.
            through_seen(Vec3::new(80.0, 0.0, 0.0), z, -1.0, true, false),
            // NaN radius -> fallback.
            through_seen(Vec3::new(100.0, 0.0, 0.0), z, f64::NAN, true, false),
            // Huge coordinate (> 1e12) -> fallback, plus a coaxial duplicate at the same huge coordinate.
            through_seen(Vec3::new(1.0e15, 0.0, 0.0), z, r, true, true),
            through_seen(Vec3::new(1.0e15, 0.0, 100.0), -z, r, true, true),
            // Empty walls (both copy and non-copy).
            Seen { on: Vec3::new(120.0, 0.0, 0.0), dir: z, walls: Vec::new(), reach: Reach::Through, faces: Vec::new(), copy: true },
            Seen { on: Vec3::new(140.0, 0.0, 0.0), dir: z, walls: Vec::new(), reach: Reach::Through, faces: Vec::new(), copy: false },
        ];
        assert_copies_parity(&seen, Vec3::new(0.0, 0.0, 0.0), z, r).unwrap();

        // Fallback hole overlapping a regular hole must still trigger RunTogether.
        let hit = vec![
            through_seen(Vec3::new(0.0, 0.0, 0.0), z, r, false, true),
            through_seen(Vec3::new(1.0e15, 0.0, 0.0), z, r, true, true),
            through_seen(Vec3::new(1.0e15 + 2.0, 0.0, 0.0), z, r, true, true),
        ];
        assert!(assert_copies_parity(&hit, Vec3::new(0.0, 0.0, 0.0), z, r).is_err());
    }

    fn build_bench_seen(count: usize) -> Vec<Seen> {
        let axes = [Vec3::new(0.0, 0.0, -1.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), unit_vec(1.0, 0.0, 1.0), unit_vec(0.0, 1.0, 1.0)];
        let bases = [
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
            (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
            (unit_vec(1.0, 0.0, -1.0), Vec3::new(0.0, 1.0, 0.0)),
            (Vec3::new(1.0, 0.0, 0.0), unit_vec(0.0, 1.0, -1.0)),
        ];
        let bore_r = 3.0;
        let cbore_r = 5.5;
        let cols: usize = 30;
        let mut seen: Vec<Seen> = Vec::with_capacity(count);
        let mut per_axis_counts = [0usize; 5];
        for i in 0usize..count {
            let is_dup = i > 10 && i.is_multiple_of(17usize);
            let (on, dir) = if is_dup {
                let src = &seen[i - 10];
                let flip = if i.is_multiple_of(2usize) { -1.0 } else { 1.0 };
                (src.on + src.dir * 120.0, src.dir * flip)
            } else {
                let axis_i: usize = if i == 0 {
                    0
                } else if i.is_multiple_of(5usize) {
                    (i / 5usize) % axes.len()
                } else {
                    0
                };
                let slot = per_axis_counts[axis_i];
                per_axis_counts[axis_i] += 1;
                let row = slot / cols;
                let col = slot % cols;
                let (e1, e2) = bases[axis_i];
                let flip = if i > 0 && i.is_multiple_of(2usize) { -1.0 } else { 1.0 };
                (e1 * ((col as f64) * 20.0) + e2 * ((row as f64) * 20.0), axes[axis_i] * flip)
            };
            let alike = !i.is_multiple_of(9usize);
            if i.is_multiple_of(3usize) {
                seen.push(counterbored_seen(on, dir, bore_r, cbore_r, Some([0.0, 4.0]), Reach::Through, i != 0, alike));
            } else {
                seen.push(through_seen(on, dir, bore_r, i != 0, alike));
            }
        }
        seen
    }

    #[test]
    #[ignore = "A+B performance benchmark for hole_callout::count_copies (#27244)"]
    fn bench_hole_callout_count_copies_ab() {
        let at = Vec3::new(0.0, 0.0, 0.0);
        let dir = Vec3::new(0.0, 0.0, -1.0);
        let r = 3.0;
        for &h in &[500usize, 1500usize] {
            let seen = build_bench_seen(h);
            let before_res = naive_count_copies(&seen, at, dir, r);
            let after_res = count_copies_in_seen(&seen, at, dir, r);
            assert_eq!(after_res, before_res, "parity mismatch at H={h}");
            assert!(after_res.is_ok(), "benchmark scene must not fail with RunTogether at H={h}: {after_res:?}");

            let before_iters: usize = if h <= 500 { 5 } else { 2 };
            let after_iters: usize = if h <= 500 { 50 } else { 20 };

            let t0 = std::time::Instant::now();
            for _ in 0usize..before_iters {
                let res = naive_count_copies(std::hint::black_box(&seen), at, dir, r);
                std::hint::black_box(res).ok();
            }
            let before_ms = t0.elapsed().as_secs_f64() * 1000.0 / (before_iters as f64);

            let t1 = std::time::Instant::now();
            for _ in 0usize..after_iters {
                let res = count_copies_in_seen(std::hint::black_box(&seen), at, dir, r);
                std::hint::black_box(res).ok();
            }
            let after_ms = t1.elapsed().as_secs_f64() * 1000.0 / (after_iters as f64);
            let speedup = before_ms / after_ms.max(1.0e-9);
            println!("H={h}: before_ms={before_ms:.3} after_ms={after_ms:.3} speedup={speedup:.1}x result={after_res:?}");
        }
    }
}
