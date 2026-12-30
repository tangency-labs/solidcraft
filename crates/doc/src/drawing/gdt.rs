//! A drawing's GD&T (#26059): feature control frames and datum features on its views, built on the
//! records and rules of [`solidcraft_geom::gdt`] (#7362).
//!
//! - **What it controls** ([`Controls`]): a line of a view's model, saved by name as a dimension's
//!   reference is: an edge (a face seen edge-on is drawn by one), or the outline of a curved face (a
//!   cylinder seen side on); or a size dimension of the drawing, whose feature of size it controls;
//!   or the axis of a whole round hole or boss, picked by its rim or its wall (#35507).
//!   An edge or an outline is a surface; a size dimension and an axis are derived features of size,
//!   except that runout on a diameter dimension ([`is_diameter`]) controls the surface of revolution
//!   the diameter measures (#35504). That is the only thing that decides [`gdt::Feature`], so the
//!   frame's grammar follows its pick.
//!   A frame takes an axis only for position or concentricity ([`axis_takes`]); a datum feature
//!   takes none.
//! - **The place** is on paper, in millimetres from its view's centre, as a balloon's is: it moves
//!   with the view, not with the model. A frame's place is its lower-left corner; a datum's is the
//!   middle of its box's lower side, where the leader to its triangle starts.
//! - **The standard** is the drawing's ([`Drawing::gdt_standard`]): ISO or ASME for every frame and
//!   datum on it, saved once it is chosen. Until then a drawing on an ISO 216 A-size first sheet reads
//!   as ISO and any other as ASME ([`Drawing::gdt_standard_in_use`]). A drawing with a dimension, a
//!   frame or a datum on it keeps the standard it reads in when its paper changes
//!   ([`Drawing::keep_standard`]). A new drawing whose template nobody named starts in its design's
//!   standard instead, saved where its paper would say another ([`Drawing::follow_model_standard`]).
//! - **Datum letters** a frame names are the letters of the drawing's datum features. A letter no
//!   datum feature has, a frame whose grammar its standard or its pick refuses, and a frame or datum
//!   whose reference is lost are never refused when a drawing is read and never deleted: the drawing
//!   check lists them as needing attention ([`Drawing::gdt_findings`]).
//!
//! The rules, beside the record's: its view (and a dimension it controls) is one of the drawing's; a
//! dimension it controls is in the same view and measures a size ([`is_size`]); its references keep a
//! dimension's reference rules; its place is on paper ([`is_paper_coordinate`]); a datum's letters
//! are one or two capitals without I, O and Q; a frame has at most three datum references; at most
//! [`MAX_FEATURE_FRAMES`] frames and [`MAX_DATUM_FEATURES`] datum features, each listed by id.

use serde::{Deserialize, Serialize};
use solidcraft_geom::drawing_sheet::{PaperSize, SheetSize};
use solidcraft_geom::drawing_view::is_paper_coordinate;
use solidcraft_geom::gdt::{self, Characteristic, DatumReference, Feature, Standard, Zone};
use solidcraft_geom::paper::MAX_SIDE_MM;

use super::by_id::Record;
use cad_values::Vec3;

use super::dimension::{DimensionKind, Lookup, ModelEdge, ModelFace, Reference, Status, check_edge, check_face};
use super::{Drawing, require};
use crate::{Document, Model, Result, ids};

/// The most feature control frames a drawing may have.
pub const MAX_FEATURE_FRAMES: usize = 10_000;
/// The most datum features a drawing may have.
pub const MAX_DATUM_FEATURES: usize = 1_000;
/// The letters a datum feature may take, in the order the next free one is given: A to Z without
/// I, O and Q, then two letters (AA, AB, ...).
const LETTERS: &str = "ABCDEFGHJKLMNPRSTUVWXYZ";

/// What a frame controls, or what a datum feature is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Controls {
    /// An edge of the view's model: the surface a face seen edge-on shows as. Its leader ends `along`
    /// it, as a part of its length from its start; none, its middle.
    Edge {
        edge: ModelEdge,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        along: Option<f64>,
    },
    /// The outline of a curved face (a cylinder seen side on). An outline has no place on the face of
    /// its own, so its leader ends where it was picked, `end`, on paper from the view's centre.
    Face { face: ModelFace, end: [f64; 2] },
    /// A size dimension of the same view: its feature of size. A frame sits by the dimension with no
    /// leader of its own; a datum's triangle goes on the dimension line.
    Dimension(#[serde(with = "crate::ids")] u64),
    /// The axis of a whole round hole or boss, picked by a rim or its wall: its derived feature of
    /// size, as its size dimension's is, with the leader of the edge or outline it was picked by.
    /// Frames only ([`axis_takes`]).
    Axis(AxisPick),
}

/// What an axis was picked by: a rim of its hole or boss, or the outline of its wall, each with its
/// leader as [`Controls::Edge`] and [`Controls::Face`] have it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AxisPick {
    Edge {
        edge: ModelEdge,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        along: Option<f64>,
    },
    Face {
        face: ModelFace,
        end: [f64; 2],
    },
}

/// Whether a frame of `characteristic` takes a hole's or boss's axis: position, and concentricity
/// (ISO's coaxiality), which control a derived feature of size and no surface. Symmetry controls a
/// median plane, not an axis; orientation and straightness also control the surface the same pick
/// shows, so those stay on its size dimension.
pub fn axis_takes(characteristic: Characteristic) -> bool {
    matches!(characteristic, Characteristic::Position | Characteristic::Concentricity)
}

/// Why a frame refuses an axis for its characteristic ([`axis_takes`]).
pub const AXIS_TAKES_ONLY: &str = "a hole's or boss's axis takes position or concentricity only";

impl Controls {
    /// The model reference it keeps, if it keeps one.
    pub fn reference(&self) -> Option<Reference<'_>> {
        match self {
            Controls::Edge { edge, .. } | Controls::Axis(AxisPick::Edge { edge, .. }) => Some(Reference::Edge(edge)),
            Controls::Face { face, .. } | Controls::Axis(AxisPick::Face { face, .. }) => Some(Reference::Face(face)),
            Controls::Dimension(_) => None,
        }
    }

    /// The edge or outline it was picked by, read as that surface: an axis's own pick, anything
    /// else as it is.
    pub fn surface(&self) -> Controls {
        match self {
            Controls::Axis(AxisPick::Edge { edge, along }) => Controls::Edge { edge: edge.clone(), along: *along },
            Controls::Axis(AxisPick::Face { face, end }) => Controls::Face { face: face.clone(), end: *end },
            other => other.clone(),
        }
    }

    /// The axis an edge or an outline picks, if it is a rim or the wall of a whole round hole or
    /// boss (the caller checks that, [`Document::whole_round`]); anything else as it is.
    pub fn axis(&self) -> Controls {
        match self {
            Controls::Edge { edge, along } => Controls::Axis(AxisPick::Edge { edge: edge.clone(), along: *along }),
            Controls::Face { face, end } => Controls::Axis(AxisPick::Face { face: face.clone(), end: *end }),
            other => other.clone(),
        }
    }

    /// The dimension it controls, if it controls one.
    pub fn dimension(&self) -> Option<u64> {
        match self {
            Controls::Dimension(id) => Some(*id),
            _ => None,
        }
    }

    /// What its grammar treats it as without looking at its dimension's kind: a surface, an axis's
    /// derived feature of size, or a dimension's size, taken as a diameter.
    /// [`Drawing::controlled_feature`] looks at the kind.
    pub fn feature(&self) -> Feature {
        match self {
            Controls::Dimension(_) => Feature::DiameterOfSize,
            Controls::Axis(_) => Feature::DerivedFeatureOfSize,
            Controls::Edge { .. } | Controls::Face { .. } => Feature::Surface,
        }
    }
}

/// Whether a dimension of `kind` measures a size: a feature of size a frame can control. Angles and
/// sets of dimensions do not.
pub fn is_size(kind: &DimensionKind) -> bool {
    !matches!(kind, DimensionKind::Angle { .. } | DimensionKind::Chain { .. } | DimensionKind::Baseline { .. } | DimensionKind::Ordinate { .. })
}

/// Whether a dimension of `kind` gives the diameter of a cylinder or of a circular edge: the sizes a
/// runout frame can sit at. A radius, a length, a sphere's or a cone's size and a cut-out of a flat
/// pattern do not.
pub fn is_diameter(kind: &DimensionKind) -> bool {
    matches!(kind, DimensionKind::Cylinder { .. } | DimensionKind::Radial { diameter: true, .. })
}

/// One feature control frame on a view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureFrame {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The view it sits in and moves with.
    #[serde(with = "crate::ids")]
    pub view: u64,
    pub controls: Controls,
    /// Its lower-left corner, in millimetres of paper from its view's centre.
    pub at: [f64; 2],
    pub characteristic: Characteristic,
    pub zone: Zone,
    /// Words or a mark beside the tolerance value ([`gdt::check_tolerance_text`]); empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tolerance_text: String,
    /// Primary, secondary and tertiary, as many as it has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub datums: Vec<DatumReference>,
}

impl Record for FeatureFrame {
    fn id(&self) -> u64 {
        self.id
    }
}

impl FeatureFrame {
    /// Why the frame's grammar refuses it in `standard`, if it does: an axis for a characteristic
    /// that takes none ([`axis_takes`]), then [`gdt::Frame::validate`]'s reasons. Its dimension's
    /// kind is not looked at here: [`Drawing::check_frame`] does, so a frame whose dimension changed
    /// is still drawn.
    pub fn check(&self, standard: Standard) -> std::result::Result<(), String> {
        self.check_as(self.controls.feature(), standard)
    }

    /// [`FeatureFrame::check`], with what it controls read as `feature`.
    fn check_as(&self, feature: Feature, standard: Standard) -> std::result::Result<(), String> {
        if matches!(self.controls, Controls::Axis(_)) && !axis_takes(self.characteristic) {
            return Err(AXIS_TAKES_ONLY.into());
        }
        gdt::Frame { feature, ..self.frame(standard) }.validate().map_err(|e| e.0.to_string())
    }

    /// The frame as [`gdt`] writes and draws it, in `standard`.
    pub fn frame(&self, standard: Standard) -> gdt::Frame {
        gdt::Frame {
            standard,
            characteristic: self.characteristic,
            feature: self.controls.feature(),
            zone: self.zone.clone(),
            tolerance_text: self.tolerance_text.clone(),
            datums: self.datums.clone(),
        }
    }
}

/// One datum feature on a view: its boxed letters, with a leader to the filled triangle on what it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatumFeature {
    #[serde(with = "crate::ids")]
    pub id: u64,
    #[serde(with = "crate::ids")]
    pub view: u64,
    pub controls: Controls,
    /// The middle of its box's lower side, in millimetres of paper from its view's centre.
    pub at: [f64; 2],
    pub letters: String,
}

impl Record for DatumFeature {
    fn id(&self) -> u64 {
        self.id
    }
}

/// What decided the standard a new drawing starts in ([`Drawing::follow_model_standard`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandardSource {
    /// The one asked for.
    Given,
    /// Its template, which has a standard or a drafting profile of its own.
    Template,
    /// The one chosen on the design's model.
    Model,
    /// The design's units.
    Units,
    /// Its first sheet's paper ([`Drawing::gdt_standard_in_use`]).
    Paper,
}

/// Why a GD&T record needs attention, beside its reference's own status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attention {
    /// A frame names a datum letter no datum feature on the drawing has.
    MissingDatum { frame: u64, letters: String },
    /// A frame whose grammar its standard or its pick refuses: why, in [`gdt::Invalid`]'s words.
    InvalidFrame { frame: u64, why: String },
    /// Two or more datum features share a letter: each one after the first.
    DuplicateDatum { datum: u64, letters: String },
}

/// The next free datum letter after `taken`: A, B, ... Z (without I, O and Q), then AA, AB, ...
pub fn next_letter<'a>(taken: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let taken: std::collections::BTreeSet<&str> = taken.into_iter().collect();
    let singles = LETTERS.chars().map(String::from);
    let doubles = LETTERS.chars().flat_map(|a| LETTERS.chars().map(move |b| format!("{a}{b}")));
    singles.chain(doubles).find(|letters| !taken.contains(letters.as_str()))
}

/// Whether `letters` is a datum feature's letters: one or two capitals without I, O and Q.
pub fn check_letters(letters: &str) -> Result<()> {
    gdt::DatumIdentifier { standard: Standard::AsmeY14_5_2018, letters: letters.into() }.validate().map_err(|e| crate::DocError::Invalid(e.0.into()))
}

impl Drawing {
    /// The standard its GD&T reads in: the one chosen, else ISO on an ISO 216 A-size first sheet and
    /// ASME on any other.
    pub fn gdt_standard_in_use(&self) -> Standard {
        self.gdt_standard.unwrap_or_else(|| {
            let iso = self.sheets.first().is_some_and(|sheet| {
                matches!(
                    sheet.sheet.size,
                    SheetSize::Standard(PaperSize::A0 | PaperSize::A1 | PaperSize::A2 | PaperSize::A3 | PaperSize::A4 | PaperSize::A5)
                )
            });
            if iso { Standard::Iso1101_2017Iso5459_2024 } else { Standard::AsmeY14_5_2018 }
        })
    }

    /// Keeps the standard `before` this change it read in, when it has something written in one: a
    /// dimension, a feature control frame or a datum feature. A change of paper, or of which sheet is
    /// first, then leaves how those are written alone (#33961). With none of them it still takes its
    /// standard from its first sheet, as a new drawing does; one already chosen is left as it is. One
    /// kept is saved like one chosen: it stays when the last dimension, frame or datum is deleted.
    pub fn keep_standard(&mut self, before: &Drawing) {
        let written = !(self.dimensions.is_empty() && self.feature_frames.is_empty() && self.datum_features.is_empty());
        let standard = before.gdt_standard_in_use();
        if self.gdt_standard.is_none() && written && self.gdt_standard_in_use() != standard {
            self.gdt_standard = Some(standard);
        }
    }

    /// What decides the standard of a drawing just made from a template: the template when it has a
    /// standard or a profile of its own (one a newer file saved, which can't be read, among them),
    /// else the paper.
    pub fn standard_from_template(&self) -> StandardSource {
        let unread_profile = self.newer_file.as_ref().is_some_and(|file| file.has_unread_profile());
        if self.gdt_standard.is_some() || self.drafting_profile.is_some() || unread_profile {
            StandardSource::Template
        } else {
            StandardSource::Paper
        }
    }

    /// Starts a drawing just made from a template in the standard of `doc`, the design it draws
    /// (#40776): the one chosen on its model, else ASME for a design in inches or feet. The template's
    /// own standard or profile wins. It is saved only where the paper would say another, and paper,
    /// projection and profile stay. A metric design with nothing chosen leaves the drawing as it is:
    /// ISO, or ASME on paper that isn't ISO's. Answers what decided.
    pub fn follow_model_standard(&mut self, doc: &crate::Document) -> StandardSource {
        if self.standard_from_template() == StandardSource::Template {
            return StandardSource::Template;
        }
        // The design's own is its root component's.
        let chosen = doc.annotations.standards.contains_key(&0);
        let standard = doc.annotations.standard_in_use(0, &doc.units);
        if self.gdt_standard_in_use() != standard {
            if !chosen && standard == Standard::Iso1101_2017Iso5459_2024 {
                return StandardSource::Paper;
            }
            self.gdt_standard = Some(standard);
        }
        // It starts in this standard now, whatever an older template printed.
        self.repeats_as_saved = false;
        if chosen { StandardSource::Model } else { StandardSource::Units }
    }

    pub fn feature_frame(&self, id: u64) -> Option<&FeatureFrame> {
        self.feature_frames.by_id(id)
    }

    pub fn datum_feature(&self, id: u64) -> Option<&DatumFeature> {
        self.datum_features.by_id(id)
    }

    /// The datum feature with `letters`, the first by id when several share them.
    pub fn datum_lettered(&self, letters: &str) -> Option<&DatumFeature> {
        self.datum_features.iter().map(|d| &**d).find(|d| d.letters == letters)
    }

    /// The next free datum letter on the drawing.
    pub fn next_datum_letter(&self) -> Option<String> {
        next_letter(self.datum_features.iter().map(|d| d.letters.as_str()))
    }

    /// The frames that name datum `letters`, by id.
    pub fn frames_naming(&self, letters: &str) -> Vec<u64> {
        self.feature_frames.iter().filter(|f| f.datums.iter().any(|d| d.identifier == letters)).map(|f| f.id).collect()
    }

    /// What `controls` is to a frame's grammar: a surface, a diameter dimension, or another size (an
    /// axis's among them).
    pub fn controlled_feature(&self, controls: &Controls) -> Feature {
        match controls {
            Controls::Dimension(id) if !self.dimension(*id).is_some_and(|d| is_diameter(&d.kind)) => Feature::DerivedFeatureOfSize,
            other => other.feature(),
        }
    }

    /// Whether the drawing's standard and what `frame` controls allow it, and why not.
    pub fn check_frame(&self, frame: &FeatureFrame) -> std::result::Result<(), String> {
        frame.check_as(self.controlled_feature(&frame.controls), self.gdt_standard_in_use())
    }

    /// What needs attention in the drawing's GD&T apart from lost references, in id order: frames
    /// naming a letter no datum feature has, frames whose grammar their standard or pick refuses,
    /// and datum features repeating a letter.
    pub fn gdt_findings(&self) -> Vec<Attention> {
        let mut out = Vec::new();
        for frame in &self.feature_frames {
            if let Err(why) = self.check_frame(frame) {
                out.push(Attention::InvalidFrame { frame: frame.id, why });
            }
            for datum in &frame.datums {
                if self.datum_lettered(&datum.identifier).is_none() {
                    out.push(Attention::MissingDatum { frame: frame.id, letters: datum.identifier.clone() });
                }
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for datum in &self.datum_features {
            if !seen.insert(datum.letters.as_str()) {
                out.push(Attention::DuplicateDatum { datum: datum.id, letters: datum.letters.clone() });
            }
        }
        out
    }

    pub(super) fn check_gdt(&self) -> Result<()> {
        self.feature_frames.check(MAX_FEATURE_FRAMES, "feature control frame", |f| {
            self.check_controls(f.view, &f.controls)?;
            check_at(f.at)?;
            require(f.datums.len() <= 3, || "a frame names at most three datums".into())?;
            for datum in &f.datums {
                check_letters(&datum.identifier)?;
            }
            gdt::check_tolerance_text(&f.tolerance_text).map_err(|e| crate::DocError::Invalid(e.0.into()))?;
            require(f.zone.value_mm.is_finite() && f.zone.projected_height_mm.is_none_or(f64::is_finite), || {
                "its tolerance is a finite number".into()
            })
        })?;
        self.datum_features.check(MAX_DATUM_FEATURES, "datum feature", |d| {
            require(!matches!(d.controls, Controls::Axis(_)), || {
                "a datum feature is on an edge, an outline or a size dimension, not an axis".into()
            })?;
            self.check_controls(d.view, &d.controls)?;
            check_at(d.at)?;
            check_letters(&d.letters)
        })
    }

    pub(super) fn check_controls(&self, view: u64, controls: &Controls) -> Result<()> {
        require(self.view(view).is_some(), || format!("it is on view {}, which the drawing doesn't have", ids::encode(view)))?;
        match controls {
            Controls::Edge { edge, along } | Controls::Axis(AxisPick::Edge { edge, along }) => {
                check_edge(edge)?;
                require(along.is_none_or(|t| (0.0..=1.0).contains(&t)), || "where its leader ends along its edge is a part of it from 0 to 1".into())
            }
            Controls::Face { face, end } | Controls::Axis(AxisPick::Face { face, end }) => {
                check_face(face)?;
                check_at(*end)
            }
            Controls::Dimension(id) => {
                let dimension = self
                    .dimension(*id)
                    .ok_or_else(|| crate::DocError::Invalid(format!("it controls dimension {}, which the drawing doesn't have", ids::encode(*id))))?;
                require(dimension.view == view, || "a dimension it controls is in its own view".into())?;
                require(is_size(&dimension.kind), || "it controls a size dimension, not an angle or a set".into())
            }
        }
    }
}

impl Document {
    /// Where edge `edge` stands with the model now, and the point `along` it (a part of its length
    /// from its start; none, its middle) a leader ends on: one lookup for drawing and model GD&T.
    pub fn edge_along(&self, model: &Model, edge: &ModelEdge, along: Option<f64>) -> (Status, Option<Vec3>) {
        let (status, point, _) = Lookup::new(self, model).along(edge, along);
        (status, point)
    }

    /// Where what `controls` names stands with the model now, and the model point its leader ends on
    /// when it ends on one: an edge's middle (or `along` it). An outline's leader ends at its saved
    /// place on paper and a dimension's frame has none, so neither gives a point.
    pub fn resolve_controls(&self, model: &Model, drawing: &Drawing, controls: &Controls) -> (Status, Option<Vec3>) {
        match controls {
            Controls::Edge { edge, along } => self.edge_along(model, edge, *along),
            Controls::Face { face, .. } => {
                if self.finds_one(model, Reference::Face(face)) {
                    (Status::Ok, None)
                } else {
                    (Status::lost(format!("face `{}` is not found as one face", face.name)), None)
                }
            }
            Controls::Dimension(id) => match drawing.dimension(*id) {
                Some(_) => (Status::Ok, None),
                None => (Status::lost(format!("dimension {} is gone", ids::encode(*id))), None),
            },
            // Still the rim or wall of a whole round hole or boss, never read as a surface again; then
            // where its leader ends, as its pick's. A rim a later change splits is still that axis,
            // but has no one place along it: ambiguous, as a split edge is for a balloon, until it is
            // picked again.
            Controls::Axis(pick) => {
                let reference = match pick {
                    AxisPick::Edge { edge, .. } => Reference::Edge(edge),
                    AxisPick::Face { face, .. } => Reference::Face(face),
                };
                match self.whole_round(model, reference) {
                    Ok(()) => match pick {
                        AxisPick::Edge { edge, along } => self.edge_along(model, edge, *along),
                        AxisPick::Face { .. } => (Status::Ok, None),
                    },
                    Err(status) => (status, None),
                }
            }
        }
    }
}

/// Whether each choice of a frame's panel is open for a pick of `feature` in `standard`, and why not
/// when it isn't: #7362's grammar ([`gdt::Frame::validate`]) asked of the choice alone, so a type is
/// never closed for a value or a datum still to be filled in.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    /// Each characteristic, in [`Characteristic::ALL`]'s order, with why it is closed.
    pub characteristics: Vec<(Characteristic, Option<String>)>,
    /// A diameter zone for `characteristic`, and why not.
    pub diameter: Option<String>,
    /// Maximum and least material on the tolerance, and why not.
    pub material: Option<String>,
    /// A projected tolerance zone (Ⓟ), and why not.
    pub projected: Option<String>,
    /// Datum references, and why not (form tolerances have none).
    pub datums: Option<String>,
    /// Whether it needs at least one datum reference.
    pub needs_datum: bool,
}

/// [`Choices`] for a frame of `characteristic` on a pick of `feature` in `standard`.
pub fn choices(standard: Standard, feature: Feature, characteristic: Characteristic) -> Choices {
    let probe = |characteristic: Characteristic, zone: Zone, datums: bool| {
        let datums = if datums { vec![DatumReference { identifier: "A".into(), material: None }] } else { Vec::new() };
        gdt::Frame { standard, characteristic, feature, zone, tolerance_text: String::new(), datums }.validate().err().map(|e| e.0.to_string())
    };
    let plain = Zone { value_mm: 0.1, shape: gdt::ZoneShape::Width, material: None, projected_height_mm: None };
    let round = Zone { shape: gdt::ZoneShape::Diameter, ..plain.clone() };
    // Each type is asked of the four simplest frames: a width or a diameter zone, with or without a
    // datum. It is open when one of them stands; the first refusal says why it isn't.
    let simplest =
        |c: Characteristic| [(&plain, true), (&plain, false), (&round, true), (&round, false)].map(|(zone, datums)| probe(c, zone.clone(), datums));
    let characteristics = Characteristic::ALL
        .iter()
        .map(|c| {
            let tried = simplest(*c);
            let open = tried.iter().any(Option::is_none);
            (*c, if open { None } else { tried.into_iter().flatten().next() })
        })
        .collect();
    let [width_with, width_without, round_with, round_without] = simplest(characteristic);
    let needs_datum = width_without.is_some() && round_without.is_some() && (width_with.is_none() || round_with.is_none());
    let refuses_datums = (width_without.is_none() || round_without.is_none()) && width_with.is_some() && round_with.is_some();
    let with = needs_datum;
    // A modifier is asked of the zone the type takes: concentricity's is a diameter.
    let base = if width_with.is_none() || width_without.is_none() { plain.clone() } else { round.clone() };
    let diameter = probe(characteristic, round.clone(), with).filter(|_| probe(characteristic, round, !with).is_some());
    let material = probe(characteristic, Zone { material: Some(gdt::MaterialModifier::Maximum), ..base.clone() }, with);
    let projected = probe(characteristic, Zone { projected_height_mm: Some(1.0), ..base.clone() }, with);
    let datums = if refuses_datums { probe(characteristic, base, true) } else { None };
    Choices { characteristics, diameter, material, projected, datums, needs_datum }
}

pub(super) fn check_at([x, y]: [f64; 2]) -> Result<()> {
    require(is_paper_coordinate(x) && is_paper_coordinate(y), || format!("its place is at most {MAX_SIDE_MM} mm on paper"))
}

#[cfg(test)]
#[path = "gdt_tests.rs"]
mod tests;
