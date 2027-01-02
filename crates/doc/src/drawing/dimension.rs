//! A drawing's dimensions (W19b, #4896): each the distance or angle between named parts of its
//! view's model, measured as the view shows it ([`super::measure`]). A dimension
//! saves what it measures by name, never a picked point, so when the model changes it follows the
//! model or says what it lost: it never moves to other geometry. Its value and status come from
//! the model each time. The one thing worked out that is saved is its last good value, what it last
//! read, for when it can't be measured any more: nothing reads that as its value.
//!
//! - **Linear**: between two points ([`ModelPoint`]): corners, or the centres of circles and arcs
//!   (a hole's), horizontal, vertical or aligned as the view shows them, or along a direction on
//!   the view. Measured along a direction of its own (not aligned), a point can also be the
//!   outermost point of a circle, an arc or another curved edge along it ([`Extreme`], #28247):
//!   across a ring seen face on, to the far side of a rounded end or to the tip of a round pipe's
//!   mitred end, where no corner is.
//! - **Length**: a straight edge's ends ([`ModelEdge`]).
//! - **Angle**: between two lines, each a straight edge or the axis of a cylinder or cone face
//!   ([`AngleArm`], #33251), the smaller angle between them, or on its other side π minus it,
//!   whichever way the kernel runs the edges or the axes.
//! - **Radial** (W20a): a circle's or an arc's radius, or its diameter, on a view that sees it face
//!   on, read exactly from the body. An edge held as a spline that keeps to the circle its ends and
//!   end directions give, such as a variable fillet's end (#26625), reads that circle's: the
//!   fillet's radius there.
//! - **Chain** (W20c): from each of its points to the next along one line, as the view shows them,
//!   the members adding up to the overall from the first point to the last.
//! - **Baseline** (W41, #13052): from one origin to each of its targets along one line, as the view
//!   shows them, each dimension stacked above the last on paper, nearest first.
//! - **Ordinate** (W41, #13052): the same distances, each shown as a number at the end of a leader
//!   from its target, the origin's as 0, with no dimension lines. A target before the origin reads
//!   negative (#15539): the line runs right, or up when it is upright, as its layout runs it.
//! - **Cylinder** (W20b): a whole cylinder's diameter between its two silhouettes, on a view that
//!   doesn't look along its axis (a face, [`ModelFace`]).
//! - **Sphere** (R2b): a sphere's size on any view (a face, [`ModelFace`]): SØ, its diameter, when
//!   the body's faces on it are the whole sphere, else SR, its radius, where its contour in the
//!   view lies on them (a ball end, a dome).
//! - **Cone** (R2b): a cone's included angle between its two silhouettes, on a view that doesn't
//!   look along its axis (a face, [`ModelFace`]): a chamfer's, a countersink's, a drill point's.
//! - **Silhouettes** (W20b): between a silhouette of one cylinder and a silhouette of another, each
//!   named by its face and by whether it is the one nearer the other cylinder or the one farther,
//!   as the view shows them ([`Silhouette`]). Two silhouettes of one cylinder are its diameter.
//! - **Faces**: between two flat, parallel faces the view sees edge-on, which a fillet that takes
//!   their corners leaves measured. An outside cylinder or sphere can bound it at its tangent
//!   square to the direction measured: an overall size to a round extreme.
//! - **Pitch**: a pitch circle's radius or diameter, its PCD (a centre circle of the drawing, by id).
//! - **Centres**: between two ends ([`CentreEnd`]), each a centre mark's centre, a centre line or
//!   one of its ends, a pitch circle's centre (each of the drawing's, by id), a model point or a
//!   straight model edge. Between points it reads as a linear one does; to a line, square to it, as
//!   the view shows it; between two lines, only when they are parallel. A centre annotation deleted
//!   since leaves it lost, as a pitch dimension is, until an undo brings the annotation back.
//! - **CentreAngle**: between two lines ([`AngleLine`]), each a centre line (by id), a straight model edge
//!   or a pitch circle's radius through one of its holes: as **Angle** between lines; between two radii of
//!   one pitch circle, the angle at its centre from one hole to the other.
//!
//! A reference names its body, the feature that made the body (so a suppressed feature can be told
//! from a deleted one) and its occurrence path (so a part placed twice has a dimension on each copy).
//! The dimension line sits `offset_mm` of paper from what it measures, and the text at a place on
//! paper from its view's centre, so it moves with the view and not with the model; or centred on
//! the dimension line.
//!
//! The rules, beside the record's: a dimension is on one of the drawing's views; a reference names
//! a body and its feature, 1 to [`MAX_REFERENCE_NAME_BYTES`] bytes in the body's and a face's name
//! and 1 to [`MAX_REFERENCE_EDGE_NAME_BYTES`] in an edge's, without control characters; a corner
//! names 2 to [`MAX_VERTEX_EDGES`] edges, or one with `end_of_first` alone (the end of it no other
//! edge reaches, such as where a revolved face closes on its axis) or midpoint (the middle of a
//! straight edge), a slot's centre the two arcs at its ends, a centre one, an outermost point one, and only on a dimension measured along a
//! direction of its own; a chain has 3 to
//! [`MAX_CHAIN_POINTS`] points, a baseline set 2 to [`MAX_SET_TARGETS`] targets and an ordinate set 1
//! to [`MAX_SET_TARGETS`], and each shows its members' numbers, never a text instead; an occurrence
//! path is at most [`MAX_PLACEMENT_DEPTH`] ids, none 0; a true length is measured aligned; a
//! direction to measure along isn't zero, and is at most [`MAX_REAL`] each way, as every number a
//! drawing saves (a whole number past it reads, then saves as one the file's check refuses); the
//! offset and the text place are on paper ([`is_paper_coordinate`]); at most [`MAX_DECIMALS`]
//! decimals; an override text of 1 to [`MAX_TEXT_BYTES`] bytes; a last good value from 0 to
//! [`MAX_REAL`]; a model dimension's constraint id or parameter label, the one it shows and the one
//! whose tolerance it shows, of 1 to [`MAX_MODEL_NAME_BYTES`] bytes; at most [`MAX_DIMENSIONS`]
//! dimensions, listed by id. Two dimensions that show one model dimension aren't refused, so a file a
//! hand edit doubled opens.
//!
//! [`Document::resolve_dimensions`] finds what a dimension measures again, strictly: an edge by
//! its name, or the one edge between the faces it names, never the piece nearest an old pick; a
//! corner where all its named edges meet, never the nearer of two, or of one named edge the one end
//! of it no other edge of the body reaches, by the body's topology; a centre the centre of its one
//! named edge, which must be a circle or an arc; an outermost point that point of the exact circle
//! its one named edge is, along the dimension's direction as the view shows it now, where the edge,
//! or one that runs on from it round the same circle, still reaches it, and of another curved edge
//! the point where it turns back along that direction; a cylinder the faces its
//! named face is now, all on one cylinder, with the silhouettes it measures on them; a flat face
//! the faces its named face is now, all on one oriented plane and not split on purpose. What it can't decide it says
//! ([`Status`]), and it never chooses: a lost one lists leads to what took its place (the face a
//! fillet put where its edge was), which only a repair, the user's own pick, puts in.
//! [`Document::edge_reference`], [`Document::corner_reference`] and [`Document::face_reference`]
//! turn what a command picks (a point, or an edge's or a face's index) into those names, and
//! refuse a pick that doesn't name one thing.

use cad_geom::circle_points;
use cad_geom::det::DetMath;
use cad_geom::line_pair::{NoFoot, foot, parallel_foot};
use cad_geom::loop_lines::same_way;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use super::line_maths::LineCoords;
use super::measure::{self, AngleFrom, Cone, Cylinder, LinearDirection, Measured, Reading, SilhouetteSide, Sphere, Torus};
use cad_values::{Plane, Seg2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::drawing_view::{Invalid, is_paper_coordinate};
use solidcraft_geom::gdt::Standard;
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::brep::{Curve, Frame};

use super::centre_mark::MarkCircle;
use super::coverage::{edge_makers, face_maker, measures_sketched};
use super::flat_ref::{self, FlatFeatures, FlatPlace, FlatRef};
use super::length_format::{LengthFormat, fractional_inches, rounded_to_fraction};
use super::view::{MAX_BODY_BYTES, ResolvedView};
use super::{Drawing, Units, add_by_id, in_id_order, require};
use crate::annotations::LeaderEnd;
use crate::config::MAX_REFERENCE_NAME_BYTES;
use crate::construct::{MAX_VERTEX_EDGES, point_tolerance, shared_ends};
use crate::display_units::{
    self, AlternateLengthText, AlternatePlacement, AlternateUnit, NumberFormat, Shown, alternate_length, decimal_text, dimension_unit_mark,
    format_value, unit_scale,
};
use crate::expr;
use crate::format::MAX_REAL;
use crate::tolerance::{
    DIAMETER_SIGN, DimensionStyle, DimensionValue, DimensionWarning, Repeat, Role, SPHERICAL_DIAMETER, Tolerance, TolerancePresentation,
    ToleranceText, format_dimension, format_limits_pair,
};
use solidcraft_feature_drawing::arc_span::{CircleArc, arcs_span_across};
use solidcraft_feature_drawing::line_intersection::{self, Line3};
use solidcraft_kernel::{
    EdgeCircle, EdgeCurveKind, FaceSurface, FaceSurfaceKind, PointClass, SketchPlane, edge_circle, face_surface, face_surface_kind,
};

use crate::appearance::{face_index_at, pick_tolerance};
pub use crate::model_ref::{
    AngleArm, AxisLine, BodyPoint, Candidate, CentrePoint, CrossingPoint, EdgeCrossing, EdgeEnd, Extreme, IntersectionPoint, LineIntersection,
    ModelEdge, ModelFace, ModelLine, ModelPoint, Reference, Status,
};
use crate::name_lookup::{BodyEdges, EdgeMatch, edges_between_named_faces, face_has_name, faces_with_stem};
use crate::naming::{face_name_exact, face_names, strip_piece};
use crate::persistent_name::{Base, EdgeName, FaceName, FeatureId, MAX_NAME_LEN, Rounds};
use crate::{
    DocError, Document, MAX_PLACEMENT_DEPTH, Mat, Model, ModelBody, ModelState, Result, apply_point, apply_vector, ids, map_plane, mat_inverse,
};

/// What a reading's number is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelKind {
    Length,
    Angle,
    Radius,
    Diameter,
    /// A sphere's radius, SR (ISO 129-1).
    SphericalRadius,
    /// A sphere's diameter, SØ (ISO 129-1).
    SphericalDiameter,
}

/// Round a length or angle on its decimal digits as the tolerance beside it is, then apply the
/// profile's number format. At two places, 3/8 in reads 0.38 even if the unit conversion left it
/// a fraction below 0.375. The default format keeps the drawing's hyphen-minus (#15539).
fn rounded_as_asked(value: f64, kind: expr::Kind, unit: &str, decimals: u8, converted: f64, number: NumberFormat) -> String {
    let default = number == NumberFormat::default();
    match format_value(value, kind, unit, decimals, &number) {
        Ok(shown) if default => shown.text.replace('\u{2212}', "-"),
        Ok(shown) => shown.text,
        Err(_) if !default && converted.is_finite() => {
            decimal_text(&format!("{:.*}", usize::from(decimals), converted.abs()), converted.is_sign_negative(), &number)
        }
        Err(_) => format!("{:.*}", usize::from(decimals), converted),
    }
}

/// A length this short, in model millimetres, is none: two places in line that the model's arithmetic
/// or an imported file's tolerance leaves a hair apart. It reads as many zeros as it is asked for.
const NO_LENGTH_MM: f64 = 1e-4;

/// How many decimals a length of `mm` reads with in `units` when it is asked for `decimals`: as many,
/// unless it would read 0 there. Then as many as show its first significant digit, up to `most`, as a
/// hole callout does: 4 mm in metres at 2 reads `0.004`, never `0.00` (#43636).
fn places_shown(mm: f64, units: &str, decimals: u8, most: u8) -> u8 {
    let (scale, unit) = unit_scale(units);
    let reads_zero = || format_value(mm, expr::Kind::Length, unit, decimals, &NumberFormat::default()).is_ok_and(|shown| shown.value == 0.0);
    if mm.abs() <= NO_LENGTH_MM || !reads_zero() {
        return decimals;
    }
    display_units::first_digit_decimals(mm * scale, decimals, most).unwrap_or(decimals)
}

/// The decimals beside which the tolerance of a length of `mm` is written: its own as shown
/// ([`places_shown`]), or `decimals` where it is written as a fraction.
fn nominal_places(mm: f64, units: &str, decimals: u8, format: LengthFormat) -> u8 {
    if fraction_shown_mm(mm, units, format).is_some() { decimals } else { places_shown(mm, units, decimals, MAX_DECIMALS) }
}

/// Fractional inches when the drawing asks for them, or a decimal in the resolved units.
/// Where a length of `mm` reads on paper when `format` writes it as fractional inches in `units`,
/// in model millimetres: the fraction [`length_in_format`] shows, read back. `None` when it is
/// written as a decimal (another unit, the decimal format, or a length no fraction can show).
fn fraction_shown_mm(mm: f64, units: &str, format: LengthFormat) -> Option<f64> {
    let LengthFormat::FractionalInch { denominator } = format else { return None };
    let (scale, _) = unit_scale(units);
    let inch = unit_scale("in").0;
    (scale == inch).then(|| rounded_to_fraction(mm * scale, denominator)).flatten().map(|inches| inches / inch)
}

/// What a length of `mm` reads on paper ([`length_in_format`]), read back in model millimetres: the
/// fraction or the rounded decimal it is written as; `mm` itself for one no number can show.
fn length_shown_mm(mm: f64, units: &str, decimals: u8, format: LengthFormat, number: &NumberFormat) -> f64 {
    fraction_shown_mm(mm, units, format).unwrap_or_else(|| {
        let (scale, unit) = unit_scale(units);
        let places = places_shown(mm, units, decimals, MAX_DECIMALS);
        format_value(mm, expr::Kind::Length, unit, places, number).map_or(mm, |shown| shown.value / scale)
    })
}

/// The lower and upper limits of `tolerance` as printed on `d`, measuring `value`, in model
/// millimetres: 25.44 mm printed 25.4 ±0.1 allows 25.3 to 25.5, and each deviation or limit counts as rounded
/// too. None without a tolerance, or with a fit code, whose limits are ISO 286's.
fn limits_shown_mm(
    d: &Dimension,
    tolerance: Option<&DimensionTolerance>,
    value: f64,
    units: &str,
    format: LengthFormat,
    number: &NumberFormat,
) -> Option<(f64, f64)> {
    // The tolerance's own numbers are always decimals, in the default style.
    let shown = |mm: f64, places: u8| length_shown_mm(mm, units, places, LengthFormat::Decimal, &NumberFormat::default());
    let scale = unit_scale(units).0;
    // Every number shown has few decimals, so a sum of two has too: what the arithmetic adds past them goes,
    // or a limit near zero would keep the rounding of the larger numbers it is worked out from.
    let sum = |mm: f64| {
        const PARTS: f64 = 1e9;
        (mm * scale * PARTS).round() / PARTS / scale
    };
    match tolerance? {
        DimensionTolerance::PlusMinus { plus, minus } => {
            let nominal = length_shown_mm(value, units, d.decimals, format, number);
            let places = tolerance_places(nominal_places(value, units, d.decimals, format), [*plus, *minus], scale);
            // One printed after a ± is the upper one.
            let minus = if is_symmetric(*plus, *minus) { plus } else { minus };
            Some((sum(nominal - shown(*minus, places)), sum(nominal + shown(*plus, places))))
        }
        DimensionTolerance::Limits { upper, lower } => {
            let places = tolerance_places(d.decimals, [*upper, *lower], scale);
            Some((shown(*lower, places), shown(*upper, places)))
        }
        DimensionTolerance::Fit { .. } => None,
    }
}

/// How many decimals a tolerance's two `numbers` print with, beside a number with `decimals`: as many as they
/// need, `scale` turning them into the unit shown.
fn tolerance_places(decimals: u8, numbers: [f64; 2], scale: f64) -> u8 {
    numbers.into_iter().fold(decimals, |places, number| places.max(needed_decimals(number * scale))).min(MAX_DECIMALS)
}

/// Whether showing `shown` for `value` leaves `value` outside the shown nominal's tolerance
/// (`lower` to `upper` from it, all in model millimetres), as [`DimensionWarning::RoundingOutsideTolerance`]
/// says for a decimal. A nominal rounding doesn't move never warns.
fn shown_leaves_tolerance(value: f64, shown: f64, upper: f64, lower: f64) -> bool {
    // Reading the fraction back through the unit's scale puts an unmoved nominal a few
    // floating-point steps away: allow for that, never a slack at the tolerance bounds.
    let roundoff = 2.0 * f64::EPSILON * shown.abs().max(value.abs());
    (shown - value).abs() > roundoff && !(shown + lower..=shown + upper).contains(&value)
}

fn length_in_format(mm: f64, units: &str, decimals: u8, format: LengthFormat, number: NumberFormat) -> String {
    let (scale, unit) = unit_scale(units);
    let value = mm * scale;
    if let LengthFormat::FractionalInch { denominator } = format
        && scale == unit_scale("in").0
        && let Some(text) = fractional_inches(value, denominator)
    {
        return text;
    }
    rounded_as_asked(mm, expr::Kind::Length, unit, places_shown(mm, units, decimals, MAX_DECIMALS), value, number)
}

/// What a drawing that shows its units ([`Drawing::show_units`]) writes after a length in `units` and
/// `format`: a space and the unit's sign, as in `80 mm`. Nothing for a drawing that doesn't.
fn unit_after(drawing: &Drawing, units: &str, format: LengthFormat) -> String {
    if !drawing.show_units {
        return String::new();
    }
    // Every format is named, so one that writes its own marks (10' 3") says that it takes no more.
    match format {
        LengthFormat::Decimal | LengthFormat::FractionalInch { .. } => {
            let mark = dimension_unit_mark(expr::Kind::Length, units, units, true).ok().flatten();
            mark.map(|mark| format!(" {mark}")).unwrap_or_default()
        }
    }
}

/// What a reading says: `value`, in model millimetres or radians for an angle, in `units` with
/// `decimals`. The one rule for a dimension's text and a view's measurements. A length that would
/// read zero at those decimals takes the ones that show its first digit; one of nothing, or a hair
/// before its origin, reads `0`, never `-0`.
pub fn reading_label(kind: LabelKind, value: f64, units: &str, decimals: u8) -> String {
    reading_label_in(kind, value, units, decimals, LengthFormat::Decimal)
}

/// [`reading_label`] with the drawing's [`LengthFormat`]. An angle is always a decimal.
pub fn reading_label_in(kind: LabelKind, value: f64, units: &str, decimals: u8, format: LengthFormat) -> String {
    profiled_label(kind, value, units, decimals, format, NumberFormat::default())
}

fn profiled_label(kind: LabelKind, value: f64, units: &str, decimals: u8, format: LengthFormat, number: NumberFormat) -> String {
    let length = || {
        // A length before its origin that reads as zero is at it: `0`, never `-0`.
        if value <= 0.0 {
            let zero = length_in_format(0.0, units, decimals, format, number);
            if length_in_format(-value, units, decimals, format, number) == zero {
                return zero;
            }
        }
        length_in_format(value, units, decimals, format, number)
    };
    match kind {
        LabelKind::Length => length(),
        LabelKind::Angle => {
            let number = NumberFormat { trailing_zeros: true, ..number };
            format!("{}°", rounded_as_asked(value, expr::Kind::Angle, "deg", decimals, value.to_degrees(), number))
        }
        LabelKind::Radius => format!("R{}", length()),
        LabelKind::Diameter => format!("{DIAMETER_SIGN}{}", length()),
        LabelKind::SphericalRadius => format!("SR{}", length()),
        LabelKind::SphericalDiameter => format!("{SPHERICAL_DIAMETER}{}", length()),
    }
}

/// The token of a dimension's text that stands for its measured number as it reads with no text of
/// its own: with its R or diameter sign, in the drawing's units, with the dimension's decimals.
pub const VALUE_TOKEN: &str = "{value}";

/// A piece of a dimension's text ([`Dimension::override_text`]): words as they are, or the
/// measured number.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TextPiece {
    Words(String),
    Value,
}

/// A dimension's text read as a template: `{value}` is the measured number, `{{` and `}}` are a
/// brace each, everything else is itself. A brace on its own, or a name in braces other than
/// `value`, is refused, saying which.
fn text_pieces(text: &str) -> std::result::Result<Vec<TextPiece>, String> {
    let mut pieces = Vec::new();
    let mut words = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        words.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            words.push_str(&tail[..1]);
            rest = &tail[2..];
        } else if tail.starts_with('}') {
            return Err("a `}` on its own: write `}}` for a brace".into());
        } else {
            let end = tail.find('}').ok_or("a `{` on its own: write `{{` for a brace, or `{value}` for the measured number")?;
            let name = &tail[1..end];
            if name != "value" {
                return Err(format!("`{{{name}}}` is not something a dimension's text can show: `{{value}}` is its measured number"));
            }
            if !words.is_empty() {
                pieces.push(TextPiece::Words(std::mem::take(&mut words)));
            }
            pieces.push(TextPiece::Value);
            rest = &tail[end + 1..];
        }
    }
    words.push_str(rest);
    if !words.is_empty() {
        pieces.push(TextPiece::Words(words));
    }
    Ok(pieces)
}

/// Whether `text` shows the measured number somewhere ([`VALUE_TOKEN`]): it then follows the model.
/// A text without it is shown instead of the number. A text that can't be read shows none.
pub fn text_shows_value(text: &str) -> bool {
    text_pieces(text).is_ok_and(|pieces| pieces.contains(&TextPiece::Value))
}

/// `text` as a dimension shows it, with `number` where it says `{value}` (a question mark while
/// there is nothing measured to show). A text that can't be read as a template is shown as typed.
pub fn text_shown(text: &str, number: Option<&str>) -> String {
    let Ok(pieces) = text_pieces(text) else { return text.to_owned() };
    pieces
        .iter()
        .map(|piece| match piece {
            TextPiece::Words(words) => words.as_str(),
            TextPiece::Value => number.unwrap_or("?"),
        })
        .collect()
}

/// `text` written so that a template reads it back as these very characters: each brace doubled.
pub fn text_literal(text: &str) -> String {
    text.replace('{', "{{").replace('}', "}}")
}

/// The most dimensions a drawing may have.
pub const MAX_DIMENSIONS: usize = 10_000;
/// The most decimals a dimension shows.
pub const MAX_DECIMALS: u8 = 6;
/// How many decimals a new dimension or hole callout shows unless told: the length-decimals
/// preference's default, one constant for both so a callout and a dimension on one sheet read alike.
pub const DEFAULT_DECIMALS: u8 = 2;
/// The most candidates an ambiguous dimension lists.
pub const MAX_CANDIDATES: usize = 16;
/// The longest text shown instead of a dimension's number, in bytes.
pub const MAX_TEXT_BYTES: usize = 1024;
/// The most points a chain of dimensions runs through.
pub const MAX_CHAIN_POINTS: usize = 64;
/// The longest constraint id or parameter label a model dimension names, in bytes.
pub const MAX_MODEL_NAME_BYTES: usize = 256;
/// How far a dimension's reading may be from the sketch dimension it follows, for each unit of the
/// value (model millimetres, or radians for an angle), and at least: both come from exact geometry.
const FOLLOWS: f64 = 1e-6;
/// The most targets a set of dimensions from one origin measures.
pub const MAX_SET_TARGETS: usize = 64;

/// A tolerance or ISO 286 fit code on a single dimension (#26390): the one type sketch dimensions,
/// model annotations and drawing dimensions share (RFC 0025, §4.3), saved as drawings always saved it.
pub use solidcraft_sketch::DimensionTolerance;

/// What a dimension is beside its value (#23559): a normal one, an auxiliary (reference) one, its
/// text in parentheses, or an exact (basic) one, its text in a box; the one type sketch dimensions
/// use. Auxiliary and exact dimensions take no tolerance.
pub use solidcraft_sketch::DimensionRole;

/// What a dimension says beside its value: its tolerance or fit code, and its role. A drawing
/// dimension's own, or those of the sketch dimension it follows ([`Dimension::tolerance_from`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Annotated {
    pub tolerance: Option<DimensionTolerance>,
    pub role: DimensionRole,
}

impl Annotated {
    /// Whether it says nothing: no tolerance, and a normal role.
    pub fn is_plain(&self) -> bool {
        self.tolerance.is_none() && self.role.is_normal()
    }
}

/// One dimension of a drawing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dimension {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The view it measures in and moves with.
    #[serde(with = "crate::ids")]
    pub view: u64,
    pub kind: DimensionKind,
    /// How far the dimension line is from what it measures, in paper millimetres; the sign says on
    /// which side.
    pub offset_mm: f64,
    pub text: TextPlace,
    /// 0 to [`MAX_DECIMALS`]. A length that would read 0 shows more: its first significant digit's.
    pub decimals: u8,
    /// Shown instead of the number, which is still worked out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_text: Option<String>,
    /// The height of its capitals on paper, in millimetres, when it sets its own; otherwise the
    /// drawing's height ([`super::Drawing::text_height`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_height: Option<f64>,
    /// How its text sits, when it sets its own; otherwise as the drawing's standard sets it
    /// ([`TextDirection::of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_direction: Option<TextDirection>,
    /// How it writes a length, when it sets its own (#27833): a decimal with its own `decimals`, or
    /// fractional inches; otherwise the drawing's ([`super::Drawing::length_format`]). An angle is
    /// always a decimal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_format: Option<LengthFormat>,
    /// Its own second unit (#22084): none, or a unit of its own; otherwise the drawing's
    /// ([`super::Drawing::alternate_unit`]). An angle never shows one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternate_unit: Option<SecondUnit>,
    /// Tolerance or ISO 286 fit code on this dimension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<DimensionTolerance>,
    /// Normal, auxiliary (in parentheses) or exact (boxed); a chain or a set is always normal.
    #[serde(default, skip_serializing_if = "DimensionRole::is_normal")]
    pub role: DimensionRole,
    /// What it last read (model millimetres, or radians for an angle), as of the last save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_good: Option<f64>,
    /// The model dimension it shows, when it was brought in from the model: each shows once on the
    /// drawing ([`Drawing::showing`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_model: Option<ModelDimension>,
    /// The sketch dimension whose tolerance and role it shows while it has neither of its own
    /// (#39134): read from the sketch each time, never copied here, so a change there shows. A
    /// copied view's dimension keeps it, where `from_model` stays with the first. None for one
    /// brought in before #39134, which shows only its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance_from: Option<ModelDimension>,
    /// How its dimension lines end at the first thing it measures from, over its sheet's end style
    /// ([`super::Drawing::dimension_ends`]): whichever end the view shows on the left. A radius has
    /// this end only, and a diameter's is the rim nearest its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_end: Option<solidcraft_geom::paper::annotate::EndStyle>,
    /// How its dimension lines end at the other end, over its sheet's end style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_end: Option<solidcraft_geom::paper::annotate::EndStyle>,
    /// Its extension lines start at a gap from the points it measures, as before #32542, even where a
    /// visible edge is in line with them: set only on a linear, length, flat length, chain or baseline
    /// dimension saved before then, so an older drawing draws as it did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extension_from_point: bool,
    /// Its extension lines start beside the round of a rounded corner, as before #44296, not past it:
    /// set only on a dimension saved before then, so an older drawing draws as it did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extension_beside_round: bool,
}

impl Dimension {
    /// The second unit its lengths show (#22084): its own choice, else the drawing's.
    pub fn second_unit<'a>(&'a self, drawing: &'a Drawing) -> Option<&'a AlternateUnit> {
        match &self.alternate_unit {
            None => drawing.alternate_unit.as_ref(),
            Some(SecondUnit::None) => None,
            Some(SecondUnit::Unit(unit)) => Some(unit),
        }
    }
}

/// A dimension's own choice of second unit, over the drawing's (#22084).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecondUnit {
    /// No second value, whatever the drawing shows.
    None,
    /// This unit, its decimals and its place.
    Unit(AlternateUnit),
}

/// A length's second value in `alternate`'s unit (#22084), converted from the unrounded `mm` with
/// the drawing's number rules: none in the first unit itself, or for a value no unit can write. A
/// small length takes the decimals that show its first digit, and one before its origin that reads
/// as zero is at it, as the first value does.
fn second_value(mm: f64, units: &str, alternate: &AlternateUnit, number: &NumberFormat) -> Option<AlternateLengthText> {
    let scale = |unit: &str| expr::unit_info(unit).map(|(_, scale)| scale);
    if scale(units).is_some_and(|first| Some(first) == scale(&alternate.unit)) {
        return None;
    }
    let at = |mm: f64| {
        let decimals = places_shown(mm, &alternate.unit, alternate.decimals, display_units::MAX_DECIMALS);
        alternate_length(mm, units, &AlternateUnit { decimals, ..alternate.clone() }, number).ok()
    };
    let shown = at(mm)?;
    if mm < 0.0 && at(-mm).zip(at(0.0)).is_some_and(|(away, zero)| away.number.text == zero.number.text) {
        return at(0.0);
    }
    Some(shown)
}

/// The second unit's limits for a tolerance from `lower` to `upper` (model millimetres, #22084),
/// each rounded inward at its decimals so its range never reaches past the first unit's: the upper
/// limit down and the lower up. Written `upper/lower`, as limits are, with the unit's mark. None
/// where [`second_value`] shows none, or when the decimals are too few to show any of the range.
fn second_limits(lower: f64, upper: f64, units: &str, alternate: &AlternateUnit, number: &NumberFormat) -> Option<AlternateLengthText> {
    let mark = second_value(upper, units, alternate, number)?.unit;
    let scale = expr::unit_info(&alternate.unit).map(|(_, scale)| scale)?;
    let step = 10_f64.det_powi(i32::from(alternate.decimals));
    // A limit already on a step stays there, however its millimetres round: only by what the arithmetic
    // can lose, a thousandth of a step at most, never by a share of a long length.
    let inward = |mm: f64, up: bool| {
        let steps = mm / scale * step;
        let slack = (8.0 * f64::EPSILON * steps.abs()).clamp(1e-9, 1e-3);
        (if up { (steps - slack).ceil() } else { (steps + slack).floor() }) / step * scale
    };
    let (high, low) = (inward(upper, false), inward(lower, true));
    if high < low {
        return None;
    }
    let (high, low) = (second_value(high, units, alternate, number)?, second_value(low, units, alternate, number)?);
    let number = Shown { text: format!("{}/{}", high.number.text, low.number.text), value: high.number.value };
    Some(AlternateLengthText { number, unit: mark, place: alternate.place })
}

/// `text`, a dimension's text showing `number`, with that number's `second` value: in brackets
/// after the number (a `{value}` in the dimension's own `template` carries both), or on a line
/// under the whole text.
fn with_second_value(text: Option<String>, number: &str, template: Option<&str>, second: &AlternateLengthText) -> Option<String> {
    match second.place {
        AlternatePlacement::Brackets => {
            let mut both = number.to_owned();
            second.push_to(&mut both);
            Some(template.map_or_else(|| both.clone(), |template| text_shown(template, Some(&both))))
        }
        AlternatePlacement::Below => text.map(|mut text| {
            second.push_to(&mut text);
            text
        }),
    }
}

/// One of the model's own dimensions, by what defines it: ids, so it is still the same one after
/// the model is edited.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelDimension {
    /// A sketch's dimension: the sketch's feature and the constraint's own id.
    Sketch { sketch: u64, constraint: String },
    /// A feature's parameter: the feature and the parameter's label (`Distance`).
    Feature { feature: u64, param: String },
}

impl ModelDimension {
    /// The constraint id or the parameter label.
    pub fn name(&self) -> &str {
        match self {
            ModelDimension::Sketch { constraint: name, .. } | ModelDimension::Feature { param: name, .. } => name,
        }
    }

    /// It in words, for a message: "dimension `c3` of sketch `Plate`".
    pub fn in_words(&self, doc: &Document) -> String {
        let (id, what, of) = match self {
            ModelDimension::Sketch { sketch, .. } => (*sketch, "dimension", "sketch"),
            ModelDimension::Feature { feature, .. } => (*feature, "parameter", "feature"),
        };
        match doc.feature(id) {
            Some(f) => format!("{what} `{}` of {of} `{}`", self.name(), f.name),
            None => format!("{what} `{}`", self.name()),
        }
    }
}

impl Dimension {
    /// Its own tolerance and role, as saved.
    pub fn own(&self) -> Annotated {
        Annotated { tolerance: self.tolerance.clone(), role: self.role }
    }
}

/// What a dimension measures.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DimensionKind {
    /// The distance between two corners.
    Linear { a: ModelPoint, b: ModelPoint, direction: LinearDirection, reading: Reading },
    /// A straight edge's length: the distance between its ends. A round edge the view sees
    /// edge-on is drawn as a line, and its length is that line's.
    Length { edge: ModelEdge, direction: LinearDirection, reading: Reading },
    /// The angle between two lines (straight edges, round edges the view sees edge-on, or the axes
    /// of cylinder or cone faces): the smaller one, or with `other_side` π minus it.
    Angle {
        a: AngleArm,
        b: AngleArm,
        reading: Reading,
        #[serde(default, skip_serializing_if = "is_false")]
        other_side: bool,
    },
    /// A circle's or an arc's radius, or with `diameter` its diameter, on a view that sees it face
    /// on.
    Radial {
        edge: ModelEdge,
        #[serde(default, skip_serializing_if = "is_false")]
        diameter: bool,
        /// A diameter shown as a linear dimension along this way: its extension lines from the
        /// circle's two sides, its line between them. `None`: a leader from the rim, as a radius is.
        /// Never `Aligned`, as a circle has no segment to align with.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        linear: Option<LinearDirection>,
    },
    /// A pitch circle's radius, or with `diameter` its diameter: the drawing's centre circle
    /// `circle` on the same view, by its id, so it follows the holes the circle goes through. Lost
    /// while the circle is deleted; an undo that brings the circle back finds it again.
    Pitch {
        #[serde(with = "crate::ids")]
        circle: u64,
        #[serde(default, skip_serializing_if = "is_false")]
        diameter: bool,
    },
    /// The distances from each point to the next, in order along one line as the view shows them.
    Chain { points: Vec<ModelPoint>, direction: LinearDirection },
    /// The distances from `origin` to each of `targets`, in any order, along one line as the view
    /// shows them: a dimension each, stacked on paper.
    Baseline { origin: ModelPoint, targets: Vec<ModelPoint>, direction: LinearDirection },
    /// The same distances as a baseline set's, each shown at the end of a leader from its target.
    Ordinate { origin: ModelPoint, targets: Vec<ModelPoint>, direction: LinearDirection },
    /// A whole cylinder's diameter between its two silhouettes, on a view that doesn't look along
    /// its axis: the cylinder a face of it lies on.
    Cylinder { face: ModelFace },
    /// A sphere's size, on any view: its diameter when the body's faces on the sphere a face of it
    /// lies on are the whole sphere, else its radius.
    Sphere { face: ModelFace },
    /// A cone's included angle, between its two silhouettes, on a view that doesn't look along its
    /// axis: the cone a face of it lies on.
    Cone { face: ModelFace },
    /// The radius of a torus's tube, on a view square to its axis: the round of a round part's
    /// edge, read on the arc of its outline that lies on the torus a face of it lies on (#32589).
    Torus { face: ModelFace },
    /// The distance between a silhouette of one cylinder and a silhouette of another, as the view
    /// shows them.
    Silhouettes { a: Silhouette, b: Silhouette, direction: LinearDirection },
    /// The distance between two flat, parallel faces, on a view that sees both edge-on. An outside
    /// cylinder or sphere can bound it at its tangent square to the direction measured.
    Faces { a: ModelFace, b: ModelFace, direction: LinearDirection },
    /// The distance between ends `a` and `b`, where either may be a centre annotation of the
    /// drawing on the same view ([`CentreEnd`]): as `Linear` between two points; square to a line,
    /// `aligned` and `projected`, when either is one ([`check_centres`]).
    Centres { a: CentreEnd, b: CentreEnd, direction: LinearDirection, reading: Reading },
    /// The angle between lines `a` and `b`, where either may be a centre line or a pitch circle's
    /// radius through one of its holes ([`AngleLine`]): as `Angle` between lines, the smaller one
    /// or with `other_side` π minus it; between two radii of one pitch circle, the angle at its
    /// centre from one hole to the other, up to π, or with `other_side` the reflex angle round the
    /// other side of the centre, 2π minus it.
    CentreAngle {
        a: AngleLine,
        b: AngleLine,
        reading: Reading,
        #[serde(default, skip_serializing_if = "is_false")]
        other_side: bool,
    },
    /// On a flat pattern view of sheet metal body `body`: the distance between two places of its
    /// flat (#19754). Two points are measured between; a point to a line square to the line; two
    /// parallel lines (an edge and a bend line, two opposite edges) across where they face.
    FlatDistance { body: String, a: FlatRef, b: FlatRef, direction: LinearDirection },
    /// On a flat pattern view of sheet metal body `body`: the length of a straight edge or a bend
    /// line of its flat.
    FlatLength { body: String, line: FlatRef, direction: LinearDirection },
    /// On a flat pattern view of sheet metal body `body`: a round cut-out's radius, or with
    /// `diameter` its diameter.
    FlatRadial {
        body: String,
        hole: FlatRef,
        #[serde(default, skip_serializing_if = "is_false")]
        diameter: bool,
    },
}

/// One line of an angle between centre lines ([`DimensionKind::CentreAngle`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AngleLine {
    /// A centre line, by its id.
    Line(#[serde(with = "crate::ids")] u64),
    /// A straight model edge as the line it lies on.
    Edge(ModelEdge),
    /// A pitch circle's radius through hole `hole`, one of the holes it goes through: the ray from
    /// the circle's centre out to the hole's.
    Radius {
        #[serde(with = "crate::ids")]
        circle: u64,
        hole: ModelEdge,
    },
}

impl AngleLine {
    /// Its model reference: an edge's, or a radius's hole.
    fn reference(&self) -> Option<Reference<'_>> {
        match self {
            AngleLine::Edge(edge) | AngleLine::Radius { hole: edge, .. } => Some(Reference::Edge(edge)),
            AngleLine::Line(_) => None,
        }
    }
    /// The centre annotation it lies on, by id: a centre line, or a radius's pitch circle.
    pub fn annotation(&self) -> Option<u64> {
        match self {
            AngleLine::Line(id) | AngleLine::Radius { circle: id, .. } => Some(*id),
            AngleLine::Edge(_) => None,
        }
    }
}

/// Whether an angle between `a` and `b` is at a pitch circle's centre, between two of its radii,
/// which reads from one hole to the other rather than the smaller angle between two lines.
pub fn at_pitch_centre(a: &AngleLine, b: &AngleLine) -> bool {
    matches!((a, b), (AngleLine::Radius { .. }, AngleLine::Radius { .. }))
}

/// One end of a dimension between centres ([`DimensionKind::Centres`]): a centre annotation of the
/// drawing by its id, found again through its own model references each time, or a model point or
/// straight edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CentreEnd {
    /// A centre mark's centre.
    Mark(#[serde(with = "crate::ids")] u64),
    /// One of a centre line's own ends, `end` 0 for `a` and 1 for `b`: its point, not where its
    /// overshoot ends.
    LineEnd {
        #[serde(with = "crate::ids")]
        line: u64,
        end: u8,
    },
    /// A centre line, measured square to it.
    Line(#[serde(with = "crate::ids")] u64),
    /// A pitch circle's centre.
    Circle(#[serde(with = "crate::ids")] u64),
    /// A model point, as a linear dimension's corner.
    Point(ModelPoint),
    /// A straight model edge as the line it lies on, measured square to it.
    Edge(ModelEdge),
}

impl CentreEnd {
    /// Whether it is a line, which a distance is measured square to.
    pub fn is_line(&self) -> bool {
        matches!(self, CentreEnd::Line(_) | CentreEnd::Edge(_))
    }

    /// Its model references: a model point's or edge's. A centre annotation's are the annotation's.
    pub fn references(&self) -> Vec<Reference<'_>> {
        match self {
            CentreEnd::Point(point) => point.references(),
            CentreEnd::Edge(edge) => vec![Reference::Edge(edge)],
            CentreEnd::Mark(_) | CentreEnd::LineEnd { .. } | CentreEnd::Line(_) | CentreEnd::Circle(_) => Vec::new(),
        }
    }
    /// The point of a chain or a set it is ([`CentrePoint`]): a mark's centre, a line's own end or a
    /// pitch circle's centre; none for a line or a model reference.
    pub fn point(&self) -> Option<CentrePoint> {
        match *self {
            CentreEnd::Mark(id) => Some(CentrePoint::Mark(id)),
            CentreEnd::LineEnd { line, end } => Some(CentrePoint::LineEnd { line, end }),
            CentreEnd::Circle(id) => Some(CentrePoint::Circle(id)),
            CentreEnd::Line(_) | CentreEnd::Point(_) | CentreEnd::Edge(_) => None,
        }
    }

    /// The centre annotation it is, by id: a mark, a line (or one of its ends) or a pitch circle.
    pub fn annotation(&self) -> Option<u64> {
        match self {
            CentreEnd::Mark(id) | CentreEnd::LineEnd { line: id, .. } | CentreEnd::Line(id) | CentreEnd::Circle(id) => Some(*id),
            CentreEnd::Point(_) | CentreEnd::Edge(_) => None,
        }
    }
}

impl From<&CentrePoint> for CentreEnd {
    /// A chain's or a set's centre point as the same end of a distance between centres.
    fn from(point: &CentrePoint) -> CentreEnd {
        match *point {
            CentrePoint::Mark(id) => CentreEnd::Mark(id),
            CentrePoint::LineEnd { line, end } => CentreEnd::LineEnd { line, end },
            CentrePoint::Circle(id) => CentreEnd::Circle(id),
        }
    }
}

/// The rule of a dimension between centres beyond a linear one's: two ends, and to a line it is
/// measured square to it as the view shows it, so `aligned` and `projected`.
pub fn check_centres(a: &CentreEnd, b: &CentreEnd, direction: LinearDirection, reading: Reading) -> Result<()> {
    require(a != b, || "it names one end twice".into())?;
    let square = direction == LinearDirection::Aligned && reading == Reading::Projected;
    require(square || !(a.is_line() || b.is_line()), || {
        "a distance to a line is measured square to it as the view shows it: `aligned` and `projected`".into()
    })
}

/// The rule of an angle at centre annotations beyond each line's own: two lines, and two radii only of
/// one pitch circle. Checked before the angle is read, so naming one line twice says so rather than
/// reading as parallel.
pub fn check_centre_angle(a: &AngleLine, b: &AngleLine) -> Result<()> {
    require(a != b, || "it names one line twice".into())?;
    if let (AngleLine::Radius { circle: one, .. }, AngleLine::Radius { circle: other, .. }) = (a, b) {
        require(one == other, || "an angle between radii is at the centre of one pitch circle".into())?;
    }
    Ok(())
}

impl LinearDirection {
    /// The way that measures the same way across the model, once the view it is on is seen as `to` takes
    /// its directions: a level or upright one stays one where the view's axes only swap or turn round, and
    /// is along a direction of its own on a section whose cutting line is slanted.
    fn carried(self, to: impl Fn(Vec2) -> Vec2) -> LinearDirection {
        let way = match self {
            LinearDirection::Aligned => return self,
            LinearDirection::Horizontal => Vec2::X,
            LinearDirection::Vertical => Vec2::Y,
            LinearDirection::Along(along) => return LinearDirection::Along(to(along)),
        };
        let way = to(way);
        let level = |c: f64| c.abs() <= solidcraft_geom::EPS;
        match (level(way.x), level(way.y)) {
            (_, true) => LinearDirection::Horizontal,
            (true, _) => LinearDirection::Vertical,
            _ => LinearDirection::Along(way),
        }
    }
}

impl Dimension {
    /// Keeps it on the same part of its view's picture, once the view is seen as `to` takes its
    /// directions: the way it measures, so its number stays, the side its line is on and its text's place.
    /// An `aligned` line runs as its points do, which the drawing alone doesn't know: its side is a level
    /// line's.
    pub(super) fn carry(&mut self, to: impl Fn(Vec2) -> Vec2) {
        if let TextPlace::At(at) = &mut self.text {
            *at = to((*at).into()).into();
        }
        let Some(direction) = self.kind.direction_mut() else { return };
        let was = *direction;
        *direction = was.carried(&to);
        let line = |way: LinearDirection, seen: Vec2| LineCoords::forward(way, seen).map(|line| line.normal);
        let sides = line(was, Vec2::X).zip(line(*direction, to(Vec2::X)));
        if self.offset_mm != 0.0 && sides.is_some_and(|(was, now)| !same_way(to(was), now)) {
            self.offset_mm = -self.offset_mm;
        }
    }
}

impl DimensionKind {
    /// The way its line runs, wherever a kind saves one.
    fn direction_mut(&mut self) -> Option<&mut LinearDirection> {
        match self {
            DimensionKind::Linear { direction, .. }
            | DimensionKind::Length { direction, .. }
            | DimensionKind::Chain { direction, .. }
            | DimensionKind::Baseline { direction, .. }
            | DimensionKind::Ordinate { direction, .. }
            | DimensionKind::Silhouettes { direction, .. }
            | DimensionKind::Faces { direction, .. }
            | DimensionKind::Centres { direction, .. }
            | DimensionKind::FlatDistance { direction, .. }
            | DimensionKind::FlatLength { direction, .. } => Some(direction),
            DimensionKind::Radial { linear, .. } => linear.as_mut(),
            DimensionKind::Angle { .. }
            | DimensionKind::CentreAngle { .. }
            | DimensionKind::Pitch { .. }
            | DimensionKind::Cylinder { .. }
            | DimensionKind::Sphere { .. }
            | DimensionKind::Cone { .. }
            | DimensionKind::Torus { .. }
            | DimensionKind::FlatRadial { .. } => None,
        }
    }

    /// The direction it measures along, for a kind that has one.
    #[must_use]
    pub fn direction(&self) -> Option<LinearDirection> {
        match self {
            DimensionKind::Linear { direction, .. }
            | DimensionKind::Length { direction, .. }
            | DimensionKind::Chain { direction, .. }
            | DimensionKind::Baseline { direction, .. }
            | DimensionKind::Ordinate { direction, .. }
            | DimensionKind::Silhouettes { direction, .. }
            | DimensionKind::Faces { direction, .. } => Some(*direction),
            _ => None,
        }
    }

    /// Whether one of its points is the outermost point of a circle or an arc (#28247), which is
    /// found along its direction.
    #[must_use]
    pub fn ends_at_an_outermost_point(&self) -> bool {
        self.references().iter().any(|r| matches!(r, Reference::Point(point) if point.extreme.is_some()))
    }

    /// Each model reference it measures, in its order: the one list of them that what reads a
    /// dimension's references goes through.
    pub fn references(&self) -> Vec<Reference<'_>> {
        match self {
            DimensionKind::Linear { a, b, .. } => a.references().into_iter().chain(b.references()).collect(),
            DimensionKind::Length { edge, .. } | DimensionKind::Radial { edge, .. } => vec![Reference::Edge(edge)],
            DimensionKind::Angle { a, b, .. } => vec![a.reference(), b.reference()],
            DimensionKind::Chain { points, .. } => points.iter().flat_map(ModelPoint::references).collect(),
            DimensionKind::Baseline { origin, targets, .. } | DimensionKind::Ordinate { origin, targets, .. } => {
                std::iter::once(origin).chain(targets).flat_map(ModelPoint::references).collect()
            }
            DimensionKind::Cylinder { face } | DimensionKind::Sphere { face } | DimensionKind::Cone { face } | DimensionKind::Torus { face } => {
                vec![Reference::Face(face)]
            }
            DimensionKind::Silhouettes { a, b, .. } => vec![Reference::Face(&a.face), Reference::Face(&b.face)],
            DimensionKind::Faces { a, b, .. } => vec![Reference::Face(a), Reference::Face(b)],
            // It names a record of the drawing; the circle's holes are the circle's references.
            DimensionKind::Pitch { .. } => Vec::new(),
            DimensionKind::Centres { a, b, .. } => a.references().into_iter().chain(b.references()).collect(),
            DimensionKind::CentreAngle { a, b, .. } => a.reference().into_iter().chain(b.reference()).collect(),
            // The flat's own places, which name no model edge or face.
            DimensionKind::FlatDistance { .. } | DimensionKind::FlatLength { .. } | DimensionKind::FlatRadial { .. } => Vec::new(),
        }
    }

    /// The sheet metal body whose flat it measures, for one measured on a flat pattern view.
    pub fn flat_body(&self) -> Option<&str> {
        match self {
            DimensionKind::FlatDistance { body, .. } | DimensionKind::FlatLength { body, .. } | DimensionKind::FlatRadial { body, .. } => Some(body),
            _ => None,
        }
    }

    /// The occurrence path of each model reference it measures, in its order.
    pub fn paths(&self) -> Vec<&[u64]> {
        self.references().into_iter().map(Reference::path).collect()
    }
    /// The drawing's centre annotations it measures, by id: what its lines and text never break.
    pub fn centre_annotations(&self) -> Vec<u64> {
        match self {
            DimensionKind::Pitch { circle, .. } => vec![*circle],
            DimensionKind::Centres { a, b, .. } => [a, b].into_iter().filter_map(CentreEnd::annotation).collect(),
            DimensionKind::CentreAngle { a, b, .. } => [a, b].into_iter().filter_map(AngleLine::annotation).collect(),
            DimensionKind::Chain { points, .. } => points.iter().filter_map(ModelPoint::annotation).collect(),
            DimensionKind::Baseline { origin, targets, .. } | DimensionKind::Ordinate { origin, targets, .. } => {
                std::iter::once(origin).chain(targets).filter_map(ModelPoint::annotation).collect()
            }
            DimensionKind::Linear { .. }
            | DimensionKind::Length { .. }
            | DimensionKind::Angle { .. }
            | DimensionKind::Radial { .. }
            | DimensionKind::Cylinder { .. }
            | DimensionKind::Sphere { .. }
            | DimensionKind::Cone { .. }
            | DimensionKind::Torus { .. }
            | DimensionKind::Silhouettes { .. }
            | DimensionKind::Faces { .. }
            | DimensionKind::FlatDistance { .. }
            | DimensionKind::FlatLength { .. }
            | DimensionKind::FlatRadial { .. } => Vec::new(),
        }
    }

    /// Whether it reads an angle, as its label says: between two lines, or a cone's.
    pub fn is_angle(&self) -> bool {
        label_of(self) == Some(LabelKind::Angle)
    }
}

/// One of a cylinder's two silhouettes on a view: the cylinder by a face of it, and the side by
/// where the other cylinder of its dimension is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Silhouette {
    pub face: ModelFace,
    pub side: SilhouetteSide,
}

/// Where a dimension's text sits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TextPlace {
    /// At this point of paper, in millimetres from its view's centre: it stays there when the
    /// model changes.
    At([f64; 2]),
    /// On the middle of the dimension line, wherever that is.
    Centred,
}

/// How a dimension's text sits on paper: aligned with and above an unbroken dimension line
/// (ISO 129-1), or horizontal inside a broken dimension line (unidirectional, ASME Y14.5-2018 §1.7.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextDirection {
    /// Aligned with, and above, an unbroken dimension line (ISO 129-1).
    Aligned,
    /// Horizontal, reading from the bottom of the sheet, inside a broken dimension line
    /// (ASME Y14.5-2018 §1.7.1).
    Unidirectional,
}

impl TextDirection {
    /// The dimension text direction for `drawing`: unidirectional under ASME Y14.5-2018 §1.7.1,
    /// aligned above an unbroken line under ISO 129-1.
    pub fn of(drawing: &Drawing) -> TextDirection {
        match drawing.gdt_standard_in_use() {
            Standard::AsmeY14_5_2018 => TextDirection::Unidirectional,
            Standard::Iso1101_2017Iso5459_2024 => TextDirection::Aligned,
        }
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Whether a dimension's record may keep `value` as its last good one.
fn is_last_good(value: f64) -> bool {
    (0.0..=MAX_REAL).contains(&value)
}

/// How a drawing spaces a new dimension from what it measures ([`Drawing::dimension_spacing`]), in
/// millimetres on paper, whatever a view's scale (#32542).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DimensionSpacing {
    /// How far a new dimension's line sits from what it measures when the command adding it gives
    /// no offset or drag, more than 0 and at most [`MAX_SIDE_MM`]. A linear, length, chain or set one
    /// takes its side by itself. A dimension keeps the offset it was placed with.
    pub offset_mm: f64,
}

impl DimensionSpacing {
    /// The spacing a drawing with none of its own uses: the 10 mm every new dimension has always
    /// taken, so such a drawing places as before.
    pub const DEFAULT: Self = Self { offset_mm: 10.0 };
}

impl Drawing {
    /// Adds `dimensions`, each where its id puts it, as [`Drawing::add_views`] adds views.
    pub fn add_dimensions(&mut self, dimensions: impl IntoIterator<Item = Arc<Dimension>>) {
        add_by_id(&mut self.dimensions, dimensions, |d| d.id);
    }

    /// Dimension `id`, found by halves in the dimensions' id order.
    pub fn dimension(&self, id: u64) -> Option<&Dimension> {
        self.dimension_index(id).and_then(|i| self.dimensions.get(i)).map(|d| &**d)
    }

    /// The dimension that shows model dimension `model`, if one does: the first, on any view of any
    /// sheet.
    pub fn showing(&self, model: &ModelDimension) -> Option<u64> {
        self.dimensions.iter().find(|d| d.from_model.as_ref() == Some(model)).map(|d| d.id)
    }

    /// Where dimension `id` is in [`Drawing::dimensions`].
    pub fn dimension_index(&self, id: u64) -> Option<usize> {
        self.dimensions.binary_search_by_key(&id, |d| d.id).ok()
    }

    /// How it spaces a new dimension: its own spacing, else [`DimensionSpacing::DEFAULT`].
    pub fn dimension_spacing(&self) -> DimensionSpacing {
        self.dimension_spacing.unwrap_or(DimensionSpacing::DEFAULT)
    }

    /// Sets how it spaces a new dimension. The default is kept as none, so a drawing set back to it
    /// saves as before.
    pub fn set_dimension_spacing(&mut self, spacing: DimensionSpacing) {
        self.dimension_spacing = (spacing != DimensionSpacing::DEFAULT).then_some(spacing);
    }

    /// Its own spacing's rule ([`DimensionSpacing::offset_mm`]).
    pub(super) fn check_dimension_spacing(&self) -> Result<()> {
        let Some(spacing) = &self.dimension_spacing else { return Ok(()) };
        require(spacing.offset_mm > 0.0 && spacing.offset_mm <= MAX_SIDE_MM, || {
            format!("the drawing's dimension spacing is more than 0 and at most {MAX_SIDE_MM} mm")
        })
    }

    /// The dimensions' rules (the module's notes). The views are checked first, so they are in id
    /// order here.
    pub(super) fn check_dimensions(&self) -> Result<()> {
        require(self.dimensions.len() <= MAX_DIMENSIONS, || format!("a drawing has at most {MAX_DIMENSIONS} dimensions"))?;
        require(in_id_order(&self.dimensions, |d| d.id), || "a drawing lists its dimensions by id".into())?;
        for dimension in &self.dimensions {
            self.check_dimension(dimension).map_err(|e| DocError::Invalid(format!("dimension {}: {e}", ids::encode(dimension.id))))?;
        }
        Ok(())
    }

    fn check_dimension(&self, d: &Dimension) -> Result<()> {
        let on = || format!("it is on view {}, which the drawing doesn't have", ids::encode(d.view));
        require(self.view(d.view).is_some(), on)?;
        match &d.kind {
            DimensionKind::Linear { a, b, direction, reading } => {
                check_dimension_point(a, *direction)?;
                check_dimension_point(b, *direction)?;
                check_direction(*direction, *reading)?;
            }
            DimensionKind::Length { edge, direction, reading } => {
                check_edge(edge)?;
                check_direction(*direction, *reading)?;
            }
            DimensionKind::Angle { a, b, .. } => {
                check_arm(a)?;
                check_arm(b)?;
            }
            DimensionKind::Radial { edge, diameter, linear } => {
                check_edge(edge)?;
                if let Some(way) = linear {
                    require(*diameter, || "a radius is never shown as a linear dimension: only a diameter is".into())?;
                    let aligned = || "a linear diameter runs horizontal, vertical or along a way: a circle has no segment to align with".into();
                    require(*way != LinearDirection::Aligned, aligned)?;
                    check_direction(*way, Reading::Projected)?;
                }
            }
            // A circle deleted since is no fault: the dimension is lost until an undo brings it back.
            DimensionKind::Pitch { circle, .. } => {
                let elsewhere = self.centre_circle(*circle).is_some_and(|c| c.view != d.view);
                require(!elsewhere, || format!("pitch circle {} is on another view", ids::encode(*circle)))?;
            }
            DimensionKind::Centres { a, b, direction, reading } => {
                self.check_centre_end(a, d.view)?;
                self.check_centre_end(b, d.view)?;
                check_direction(*direction, *reading)?;
                check_centres(a, b, *direction, *reading)?;
            }
            DimensionKind::CentreAngle { a, b, .. } => {
                self.check_angle_line(a, d.view)?;
                self.check_angle_line(b, d.view)?;
                check_centre_angle(a, b)?;
            }
            DimensionKind::Chain { points, direction } => {
                check_chain_length(points.len())?;
                points.iter().try_for_each(|point| self.check_set_point(point, d.view, *direction))?;
                check_direction(*direction, Reading::Projected)?;
                let instead = || "a chain shows its members' numbers, never a text instead".into();
                require(d.override_text.is_none(), instead)?;
                require(d.tolerance.is_none() && d.tolerance_from.is_none(), || "a chain shows its members' numbers, never a tolerance".into())?;
                require(d.role.is_normal(), || "a chain's members are normal dimensions, never auxiliary or exact".into())?;
            }
            DimensionKind::Baseline { origin, targets, direction } | DimensionKind::Ordinate { origin, targets, direction } => {
                d.kind.set().map_or(Ok(()), |set| check_set_targets(set, targets.len()))?;
                std::iter::once(origin).chain(targets).try_for_each(|point| self.check_set_point(point, d.view, *direction))?;
                check_direction(*direction, Reading::Projected)?;
                let instead = || "a set shows each target's number, never a text instead".into();
                require(d.override_text.is_none(), instead)?;
                require(d.tolerance.is_none() && d.tolerance_from.is_none(), || "a set shows each target's number, never a tolerance".into())?;
                require(d.role.is_normal(), || "a set's numbers are normal dimensions, never auxiliary or exact".into())?;
            }
            DimensionKind::Cylinder { face } | DimensionKind::Sphere { face } | DimensionKind::Cone { face } | DimensionKind::Torus { face } => {
                check_face(face)?
            }
            DimensionKind::Silhouettes { a, b, direction } => {
                check_face(&a.face)?;
                check_face(&b.face)?;
                check_direction(*direction, Reading::Projected)?;
            }
            DimensionKind::Faces { a, b, direction } => {
                check_face(a)?;
                check_face(b)?;
                check_direction(*direction, Reading::Projected)?;
            }
            DimensionKind::FlatDistance { body, a, b, direction } => {
                check_flat_body(body)?;
                a.check()?;
                b.check()?;
                check_direction(*direction, Reading::Projected)?;
            }
            DimensionKind::FlatLength { body, line, direction } => {
                check_flat_body(body)?;
                line.check()?;
                let straight = matches!(line, FlatRef::Edge { .. } | FlatRef::Bend { .. });
                require(straight, || "a flat pattern length is a straight edge's or a bend line's".into())?;
                check_direction(*direction, Reading::Projected)?;
            }
            DimensionKind::FlatRadial { body, hole, .. } => {
                check_flat_body(body)?;
                hole.check()?;
                require(matches!(hole, FlatRef::Hole { .. }), || "a flat pattern radius or diameter is a round cut-out's".into())?;
            }
        }
        if let Some(body) = d.kind.flat_body() {
            let flat_of_it = self.flat_body_of(d.view) == Some(body);
            require(flat_of_it, || format!("it measures the flat of `{body}`, so it is on a flat pattern view of that body"))?;
        }
        let off_paper = || format!("its offset and its text's place are at most {MAX_SIDE_MM} mm on paper");
        let text = match d.text {
            TextPlace::At([x, y]) => is_paper_coordinate(x) && is_paper_coordinate(y),
            TextPlace::Centred => true,
        };
        require(is_paper_coordinate(d.offset_mm) && text, off_paper)?;
        require(d.decimals <= MAX_DECIMALS, || format!("it shows at most {MAX_DECIMALS} decimals"))?;
        require(d.text_height.is_none_or(|height| super::TEXT_HEIGHT_MM.contains(&height)), || {
            format!("its text height is {} to {} mm", super::TEXT_HEIGHT_MM.start(), super::TEXT_HEIGHT_MM.end())
        })?;
        require(d.length_format.is_none_or(|format| format.validate().is_ok()), || {
            "its length format rounds to 1/2, 1/4, 1/8, 1/16, 1/32 or 1/64".into()
        })?;
        require(!matches!(&d.alternate_unit, Some(SecondUnit::Unit(unit)) if unit.validate().is_err()), || {
            "its second unit is a length unit with at most 8 decimals".into()
        })?;
        require(d.last_good.is_none_or(is_last_good), || format!("its last good value is from 0 to {MAX_REAL}"))?;
        let name_fits = |model: &ModelDimension| {
            let name = model.name();
            !name.is_empty() && name.len() <= MAX_MODEL_NAME_BYTES && !name.chars().any(char::is_control)
        };
        require(d.from_model.as_ref().is_none_or(name_fits), || {
            format!("the model dimension it shows is named in 1 to {MAX_MODEL_NAME_BYTES} bytes, without control characters")
        })?;
        require(d.tolerance_from.as_ref().is_none_or(name_fits), || {
            format!("the model dimension whose tolerance it shows is named in 1 to {MAX_MODEL_NAME_BYTES} bytes, without control characters")
        })?;
        solidcraft_sketch::tolerance::check_annotation(d.role, d.tolerance.as_ref(), None, d.kind.is_angle()).map_err(DocError::Invalid)?;
        match &d.override_text {
            Some(text) => check_text(text, "the text shown instead of its number"),
            None => Ok(()),
        }
    }

    /// A dimension's end on view `view`, or a leader's ([`super::note::Anchor::Centre`]): a model
    /// reference by its rules, a centre annotation on the same view. One deleted since is no fault, as
    /// a pitch circle isn't ([`DimensionKind::Pitch`]).
    pub(super) fn check_centre_end(&self, end: &CentreEnd, view: u64) -> Result<()> {
        let (on, named, id) = match end {
            CentreEnd::Point(point) => return check_point(point),
            CentreEnd::Edge(edge) => return check_edge(edge),
            CentreEnd::Mark(id) => (self.centre_mark(*id).map(|m| m.view), "centre mark", id),
            CentreEnd::LineEnd { line, end } => {
                require(usize::from(*end) < super::centre_line::ENDS.len(), || "a centre line's end is 0 (`a`) or 1 (`b`)".into())?;
                (self.centre_line(*line).map(|l| l.view), "centre line", line)
            }
            CentreEnd::Line(id) => (self.centre_line(*id).map(|l| l.view), "centre line", id),
            CentreEnd::Circle(id) => (self.centre_circle(*id).map(|c| c.view), "pitch circle", id),
        };
        require(on.is_none_or(|on| on == view), || format!("{named} {} is on another view", ids::encode(*id)))
    }

    /// A chain's point or a set's origin or target on view `view`: a model point by its rules, or a
    /// centre annotation's point as [`Drawing::check_centre_end`] checks a dimension's end.
    fn check_set_point(&self, point: &ModelPoint, view: u64, direction: LinearDirection) -> Result<()> {
        match point {
            ModelPoint::Centre(centre) => self.check_centre_end(&CentreEnd::from(centre), view),
            ModelPoint::Body(_) | ModelPoint::Intersection(_) | ModelPoint::Crossing(_) => check_dimension_point(point, direction),
        }
    }

    /// A line of an angle on view `view`, as [`Drawing::check_centre_end`] checks an end.
    fn check_angle_line(&self, line: &AngleLine, view: u64) -> Result<()> {
        match line {
            AngleLine::Line(id) => self.check_centre_end(&CentreEnd::Line(*id), view),
            AngleLine::Edge(edge) => check_edge(edge),
            AngleLine::Radius { circle, hole } => {
                check_edge(hole)?;
                self.check_centre_end(&CentreEnd::Circle(*circle), view)
            }
        }
    }
}

/// A dimension's own text, or the drawing's text for new ones (`named` says which): 1 to
/// [`MAX_TEXT_BYTES`] bytes, readable as a template ([`text_pieces`]).
pub(super) fn check_text(text: &str, named: &str) -> Result<()> {
    require(!text.is_empty() && text.len() <= MAX_TEXT_BYTES, || format!("{named} is 1 to {MAX_TEXT_BYTES} bytes"))?;
    text_pieces(text).map(|_| ()).map_err(|why| DocError::Invalid(format!("{named}: {why}")))
}

/// A chain's number of points: 3 (2 make a linear dimension) to [`MAX_CHAIN_POINTS`].
pub fn check_chain_length(points: usize) -> Result<()> {
    require((3..=MAX_CHAIN_POINTS).contains(&points), || format!("a chain has 3 to {MAX_CHAIN_POINTS} points"))
}

/// The two kinds of dimension set, each measured from one origin to each of its targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetKind {
    Baseline,
    Ordinate,
}

impl DimensionKind {
    /// The kind of set it is, if it is one.
    pub fn set(&self) -> Option<SetKind> {
        match self {
            DimensionKind::Baseline { .. } => Some(SetKind::Baseline),
            DimensionKind::Ordinate { .. } => Some(SetKind::Ordinate),
            _ => None,
        }
    }
}

/// A set's number of targets: a baseline set's 2 (one makes a linear dimension) to
/// [`MAX_SET_TARGETS`], an ordinate set's 1 (beside its origin's 0) to it.
pub fn check_set_targets(set: SetKind, targets: usize) -> Result<()> {
    let (named, least) = match set {
        SetKind::Baseline => ("a baseline set", 2),
        SetKind::Ordinate => ("an ordinate set", 1),
    };
    require((least..=MAX_SET_TARGETS).contains(&targets), || format!("{named} has {least} to {MAX_SET_TARGETS} targets"))
}

/// An edge reference's rules (a balloon's edge keeps them too).
pub(crate) fn check_edge(edge: &ModelEdge) -> Result<()> {
    check_body(&edge.body, edge.origin_feature, &edge.path)?;
    check_edge_name(&edge.name)
}

/// A flat pattern dimension's body name: 1 to [`MAX_BODY_BYTES`] bytes.
fn check_flat_body(body: &str) -> Result<()> {
    require(!body.is_empty() && body.len() <= MAX_BODY_BYTES, || format!("its body's name is 1 to {MAX_BODY_BYTES} bytes"))
}

/// A point reference's rules.
pub(crate) fn check_face(face: &ModelFace) -> Result<()> {
    check_body(&face.body, face.origin_feature, &face.path)?;
    check_reference_name(&face.name)
}

fn check_line(line: &ModelLine) -> Result<()> {
    match line {
        ModelLine::Edge(edge) => check_edge(edge),
        ModelLine::Axis(face) => check_face(face),
    }
}

fn check_arm(arm: &AngleArm) -> Result<()> {
    match arm {
        AngleArm::Edge(edge) => check_edge(edge),
        AngleArm::Axis(line) => check_face(&line.axis),
    }
}

/// A point's rules where no dimension's direction goes with it (a note's corner, a centre line's
/// end): as [`check_dimension_point`]'s, and it is never a round edge's outermost point.
pub(super) fn check_point(point: &ModelPoint) -> Result<()> {
    check_point_along(point, None)
}

/// The rules of a point of a dimension that measures along `direction`.
fn check_dimension_point(point: &ModelPoint, direction: LinearDirection) -> Result<()> {
    check_point_along(point, Some(direction))
}

/// A point's rules. An outermost point of a circle or an arc names that one edge, and is only on
/// a dimension measured along a direction of its own (#28247): an aligned one runs from point to
/// point, so it has none to find that point along.
fn check_point_along(point: &ModelPoint, direction: Option<LinearDirection>) -> Result<()> {
    match point {
        ModelPoint::Body(point) => {
            check_body(&point.body, point.origin_feature, &point.path)?;
            // A corner of one named edge is the end of it no other edge reaches, saved as such (#30320).
            let alone = point.end_of_first == Some(EdgeEnd::Alone);
            require(point.extreme.is_some() || point.extreme_along.is_none(), || {
                "only an outermost point has a direction it was picked along".into()
            })?;
            // The middle of one named straight edge (#32542).
            let midpoint = point.end_of_first == Some(EdgeEnd::Midpoint);
            // The middle of the slot whose two round ends are named (#38838).
            let slot = point.end_of_first == Some(EdgeEnd::SlotCentre);
            if point.extreme.is_some() {
                require(point.edges.len() == 1 && !point.centre && point.end_of_first.is_none(), || {
                    "an outermost point is of one named circle or arc".into()
                })?;
                require(direction.is_some_and(|d| !matches!(d, LinearDirection::Aligned)), || {
                    "an outermost point of a circle or an arc is on a dimension measured horizontally, vertically or along a direction".into()
                })?;
                require(point.extreme_along.is_none_or(|d| (Vec3::from(d).length() - 1.0).abs() <= 1e-6), || {
                    "the direction an outermost point was picked along is a unit direction".into()
                })?;
            } else if point.centre {
                require(point.edges.len() == 1, || "a centre is of one named circle or arc".into())?;
            } else if alone {
                require(point.edges.len() == 1, || "the end no other edge reaches is of a corner of one named edge".into())?;
            } else if midpoint {
                require(point.edges.len() == 1, || "a midpoint is of one named straight edge".into())?;
            } else if slot {
                require(point.edges.len() == 2, || "a slot's centre is of its two named round ends".into())?;
            } else {
                require((2..=MAX_VERTEX_EDGES).contains(&point.edges.len()), || {
                    format!("a corner is where 2 to {MAX_VERTEX_EDGES} named edges meet")
                })?;
            }
            require(point.end_of_first.is_none() || (!point.centre && (alone || midpoint || point.edges.len() == 2)), || {
                "the end of the first edge is of a corner of two edges".into()
            })?;
            point.edges.iter().try_for_each(|name| check_edge_name(name))
        }
        ModelPoint::Intersection(point) => {
            check_line(&point.intersection.a)?;
            check_line(&point.intersection.b)
        }
        ModelPoint::Crossing(point) => {
            let near = point.crossing.near;
            require([near.x, near.y, near.z].iter().all(|v| v.is_finite() && v.abs() <= MAX_REAL), || {
                "a crossing's point is finite and within range".into()
            })?;
            check_edge(&point.crossing.edge)
        }
        // A chain or a set checks its own ([`Drawing::check_set_point`]).
        ModelPoint::Centre(_) => {
            Err(DocError::Invalid("a centre annotation is a point of a chain or a set only: between two centres, use a `centres` dimension".into()))
        }
    }
}

/// The body a reference is on: its name, the feature that made it, and its occurrence path.
fn check_body(body: &str, origin_feature: u64, path: &[u64]) -> Result<()> {
    check_reference_name(body)?;
    require(origin_feature != 0, || "a reference names the feature that made its body".into())?;
    require(path.len() <= MAX_PLACEMENT_DEPTH && !path.contains(&0), || {
        format!("an occurrence path is at most {MAX_PLACEMENT_DEPTH} occurrences, none of them 0")
    })
}

/// The longest edge name a reference keeps, in bytes: the longest name the model's names are read
/// in at all ([`MAX_NAME_LEN`]), so every edge name a model gives is one a reference keeps (#24361).
/// An edge is named after the faces on its sides, two or more, and a fillet's face after the whole
/// edge it rounds, so a face's name can pass a face's limit and no multiple of that limit bounds
/// every edge's name. A longer one couldn't be read to find the edge again.
pub const MAX_REFERENCE_EDGE_NAME_BYTES: usize = MAX_NAME_LEN;

/// How near, in mm, the points of [`Document::torus_face_edges`] keep their edge's curve.
const OUTLINE_EDGE_SAG_MM: f64 = 1e-3;

/// An edge's name in a reference, alone or as one of a corner's edges.
fn check_edge_name(name: &str) -> Result<()> {
    require(!name.is_empty() && name.len() <= MAX_REFERENCE_EDGE_NAME_BYTES && !name.chars().any(char::is_control), || {
        format!("an edge's name in a reference is 1 to {MAX_REFERENCE_EDGE_NAME_BYTES} bytes, without control characters")
    })
}

/// A body's or a face's name in a reference.
fn check_reference_name(name: &str) -> Result<()> {
    require(!name.is_empty() && name.len() <= MAX_REFERENCE_NAME_BYTES && !name.chars().any(char::is_control), || {
        format!("a name in a reference is 1 to {MAX_REFERENCE_NAME_BYTES} bytes, without control characters")
    })
}

/// A linear dimension's direction and reading: a true length is the segment's own, so it is
/// measured aligned (as [`measure::linear`] reads it), and a direction to
/// measure along isn't zero.
fn check_direction(direction: LinearDirection, reading: Reading) -> Result<()> {
    if let LinearDirection::Along(along) = direction {
        require(along.normalized().is_some(), || "the direction to measure along is zero or not finite".into())?;
        require(along.x.abs() <= MAX_REAL && along.y.abs() <= MAX_REAL, || format!("the direction to measure along is at most {MAX_REAL} each way"))?;
    }
    require(reading == Reading::Projected || direction == LinearDirection::Aligned, || "a true length is measured aligned".into())
}

/// Formatted tolerance runs ready for paper layout (`drawing_dimension_paper`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedTolerance {
    /// Single-line suffix on the same baseline as the nominal (e.g. `±0.10` or `H7`).
    Inline(String),
    /// Unequal deviations stacked beside the nominal (upper above lower).
    Stacked { before: String, upper: String, lower: String, after: String },
    /// Upper and lower limits stacked in place of the nominal (upper above lower).
    Limits { before: String, upper: String, lower: String, after: String },
}

/// A dimension as the model has it now ([`Document::resolve_dimensions`]): never saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub status: Status,
    /// What it reads (model millimetres, or radians for an angle), and whether a measured line
    /// leaves the view's plane: whenever what it measures was found and measured, so an
    /// overridden dimension has it too.
    pub measured: Option<Measured>,
    /// What it shows: the text given instead of its number, else the number in the drawing's
    /// units with its decimals (degrees for an angle, after R or Ø for a radius or a diameter, SR
    /// or SØ for a sphere's). `None` with neither, and for a chain, which shows its members'.
    pub text: Option<String>,
    /// Its measured number as it reads with no text of its own (R, the diameter sign and the
    /// degree sign included, and the unit where the drawing shows it), whenever it was measured; none
    /// for a chain.
    pub number: Option<String>,
    /// What its number is, whenever it was measured, a chain's members aside: a sphere's says
    /// whether it is drawn as a diameter or a radius.
    pub label: Option<LabelKind>,
    /// Structured tolerance layout when the dimension displays a tolerance or fit code.
    pub tolerance: Option<ResolvedTolerance>,
    /// The tolerance and role it shows: its own, else those it follows.
    pub shows: Annotated,
    /// What the sketch dimension it follows says beside its value, when it says anything and this
    /// still reads that dimension ([`Dimension::tolerance_from`]).
    pub followed: Option<Annotated>,
    /// The second unit's line under a stacked `tolerance` (#22084), which is laid out from its
    /// parts; `text` has it after a line break. None otherwise.
    pub second_line: Option<String>,
    /// Warnings about how the dimension reads (such as rounding moving the nominal outside tolerance).
    pub warnings: Vec<String>,
    /// A chain's members, from its first point to its last, or a set's, one for each target in its
    /// order, each as it reads and its text (an ordinate set's with a sign): empty unless measured,
    /// and for other kinds. `measured` is then the chain's overall, or how far the set's farthest
    /// target is.
    pub members: Vec<Member>,
    /// What the origin of an ordinate set reads: 0, with the unit where the drawing shows it.
    pub origin: String,
    /// Every name it measures was found by exact history, each as one edge.
    pub exact: bool,
    /// What it measures, in the design's frame: a linear dimension's two points, an angle's two
    /// lines (four points, each line from its first to its second), a radial dimension's
    /// centre and its arc's start, middle and end (a sphere's: the arc of its contour on its faces,
    /// or the whole contour from one point round to it again), a chain's points, a set's origin then
    /// its targets, or the ends of
    /// each silhouette measured (a cylinder's two, from its faces' one end along its axis to the
    /// other). Empty unless measured.
    pub points: Vec<Vec3>,
    /// Optional 3D segments `[start, end]` in the design's frame for a linear dimension's two
    /// endpoints: an edge-on circular/arc rim for a centre endpoint, or straight/edge-on incident
    /// edges meeting at a corner endpoint, so extension lines start a gap past the nearest end of
    /// the edge or rim instead of running across the part. A dimension between centres has one where
    /// an end's centre annotation is drawn along its extension line (`Lookup::centre_reach`): the
    /// extension line then starts past it. Empty for all other dimensions.
    pub reach: [Vec<[Vec3; 2]>; 2],
}

/// One of a chain's members as the model has it now.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub measured: Measured,
    /// Its number in the drawing's units with the chain's decimals.
    pub text: String,
}

/// How a command names an edge (or a face) to measure, before it is saved by name
/// ([`Document::edge_reference`], [`Document::face_reference`]).
#[derive(Clone, Debug, PartialEq)]
pub enum EdgePick {
    /// A point on it, in the design's frame.
    Point(Vec3),
    /// Its index among its body's edges (or faces) as the model lists them: a [`Candidate::Edge`]'s
    /// (or a [`Candidate::Face`]'s).
    Index { body: String, index: usize },
}

impl EdgePick {
    /// The point picked, in the design's frame.
    fn point(&self) -> Option<Vec3> {
        match self {
            EdgePick::Point(p) => Some(*p),
            EdgePick::Index { .. } => None,
        }
    }
}

/// How a command names a line for a virtual sharp intersection: a straight edge (or round edge
/// seen edge-on) or the axis of a cylinder or cone face, each with its own occurrence path.
#[derive(Clone, Debug, PartialEq)]
pub enum LinePick {
    /// A straight edge (or a round edge seen edge-on).
    Edge { pick: EdgePick, path: Vec<u64> },
    /// The axis of a cylinder or cone face.
    Axis { pick: EdgePick, path: Vec<u64> },
}

/// How a command names a point to measure ([`Document::corner_reference`]).
#[derive(Clone, Debug, PartialEq)]
pub enum CornerPick {
    /// The corner, in the design's frame.
    Point(Vec3),
    /// Edges that meet there.
    Edges(Vec<EdgePick>),
    /// The centre of a circle or an arc: the edge.
    Centre(EdgePick),
    /// The virtual sharp where two named lines intersect.
    Intersection { a: LinePick, b: LinePick },
    /// The middle of a straight edge: the edge (#32542).
    Midpoint(EdgePick),
    /// The centre of a slot, halfway between its two round ends: either of those ends (#38838).
    SlotCentre(EdgePick),
    /// The outermost point of a circle or an arc along the dimension's direction, or against it:
    /// the edge and the side (#35223). A point there may also be another body's corner, or lie on
    /// two arcs; this keeps the one picked. Named by [`Document::corner_reference_along`] only,
    /// which has the direction.
    Extreme { edge: EdgePick, side: Extreme },
}

/// Why an outermost point can't be named where the pick is.
const EXTREME_NEEDS_DIRECTION: &str = "a circle's or an arc's outermost point is named only by drawing.dimension.add or a set's new \
                                       targets, on a dimension measured horizontally, vertically or along a direction";

impl Document {
    /// The edge `pick` names on `model` (this design's), on a body placed through the occurrences
    /// `path`, as a dimension saves it: its body, the feature that made the body, and its
    /// persistent name. A point must be on exactly one edge.
    pub fn edge_reference(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Result<ModelEdge> {
        let mut picker = Picker::new(self, model, path);
        let (body, edge) = picker.edge(pick)?;
        let (body, origin_feature, mut names) = picker.names(body, &[(edge, pick.point())])?;
        Ok(ModelEdge { body, origin_feature, name: names.remove(0), path: path.to_vec() })
    }

    /// How a command picks edge `edge` on `model` (this design's) now, by its body and index, the
    /// way back from [`Document::edge_reference`]: what a tool that holds an edge only by its name
    /// sends, such as the rim of an automatic centre mark (#32487). None while it isn't found as one
    /// edge.
    pub fn edge_pick(&self, model: &Model, edge: &ModelEdge) -> Option<EdgePick> {
        let mut lookup = Lookup::new(self, model);
        let found = lookup.edges(edge).ok().filter(|found| found.whole)?;
        let (index, _) = found.pieces.first()?;
        let body = lookup.state.bodies.get(found.body)?.name.clone();
        Some(EdgePick::Index { body, index: *index })
    }

    /// How far along `edge` (found on `model`, this design's) the point nearest `at` lies, as a
    /// part of its length from its start: where a balloon's arrow or a note's leader picked on it
    /// ends (#22195). `None` when the edge isn't found as one edge, or has no length.
    pub fn along_edge(&self, model: &Model, edge: &ModelEdge, at: Vec3) -> Option<f64> {
        let found = Lookup::new(self, model).edges(edge).ok().filter(|found| found.whole)?;
        found.pieces.first().and_then(|(_, line)| cad_geom::polyline::polyline_fraction_at(line, at))
    }

    /// The face `pick` names, by its persistent name, as [`Document::edge_reference`] names an edge:
    /// a point must be on one face of one body (to the body's pick tolerance).
    pub fn face_reference(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Result<ModelFace> {
        let mut picker = Picker::new(self, model, path);
        let (body, face) = picker.face(pick)?;
        let b = picker.state.bodies.get(body).ok_or_else(|| DocError::Invalid("the body picked no longer exists".into()))?;
        let name = picker.face_name(b, face, pick);
        let name = name.ok_or_else(|| DocError::Invalid(format!("{} of `{}` has no name", crate::face_numbers::face(face), b.name)))?;
        Ok(ModelFace { body: b.name.clone(), origin_feature: b.feature, name, path: path.to_vec() })
    }

    /// The straight edge `pick` names, found as [`Document::edge_reference`] finds it: its two ends in
    /// the design's frame, exactly, from the body's record (a line's two vertices), never from its
    /// mesh, for a decision about the model (which way an auxiliary view looks). An edge that isn't
    /// straight, whatever curve the body keeps it as, is refused.
    pub fn edge_line(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Result<[Vec3; 2]> {
        let mut picker = Picker::new(self, model, path);
        let (body, edge) = picker.edge(pick)?;
        let b = picker.state.bodies.get(body).ok_or_else(|| DocError::Invalid("the body picked no longer exists".into()))?;
        let not_straight = || DocError::Invalid(format!("edge {edge} of `{}` isn't straight: give a straight edge", b.name));
        // The model's edges are listed in the record's order, so the pick's index is the record's.
        if !is_straight(b, edge) {
            return Err(not_straight());
        }
        self.placed_ends(b, edge, path)?.ok_or_else(not_straight)
    }

    /// The two ends of the edge `pick` names, straight or curved, exactly and in the design's frame,
    /// in the order [`Document::edge_corner_edges`] counts them. A closed edge's are one point.
    pub fn edge_ends(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Result<[Vec3; 2]> {
        let mut picker = Picker::new(self, model, path);
        let (body, edge) = picker.edge(pick)?;
        let b = picker.state.bodies.get(body).ok_or_else(|| DocError::Invalid("the body picked no longer exists".into()))?;
        self.placed_ends(b, edge, path)?.ok_or_else(|| DocError::Invalid(format!("edge {edge} of `{}` has no ends", b.name)))
    }

    /// The points of the two vertices of edge `edge` of `b`, placed through `path`; `None` without them.
    fn placed_ends(&self, b: &ModelBody, edge: usize, path: &[u64]) -> Result<Option<[Vec3; 2]>> {
        let Some(ends) = own_ends(b, edge) else { return Ok(None) };
        let frame = self.body_frame_at(b, path)?;
        Ok(Some(ends.map(|p| apply_point(&frame, p))))
    }

    /// The ends and the middle of the one edge `edge` finds on `model`, found by its name wherever it
    /// went, exactly and in its body's own place, unplaced, where the kernel reads the body. `None`
    /// when it isn't found as one edge.
    pub fn exact_edge_points(&self, model: &Model, edge: &ModelEdge) -> Option<EdgePoints> {
        let (part, _) = self.reference_shape(model, Reference::Edge(edge))?;
        let state = model.state();
        let b = state.bodies.get(part.body)?;
        Some(EdgePoints { ends: own_ends(b, part.index), middle: solidcraft_kernel::edge_middle(&b.body, part.index).ok().flatten() })
    }

    /// The axis that the one face or edge `reference` finds on `model` is round about, read off its
    /// exact surface or curve: a point on it and its direction, in the design's frame. The face of a
    /// cylinder, a cone or a torus has one, and so has a circle or an arc. `None` for any other, a
    /// sphere's face among them, which is as round about every line through its centre, and when it
    /// isn't found as one face or edge.
    pub fn exact_axis(&self, model: &Model, reference: Reference<'_>) -> Option<(Vec3, Vec3)> {
        let (part, _) = self.reference_shape(model, reference)?;
        let state = model.state();
        let b = state.bodies.get(part.body)?;
        let (at, axis) = if part.edge {
            let EdgeCurveKind::Circle { center, axis, .. } = b.body.edge_curve_kind(part.index) else { return None };
            (center, axis)
        } else {
            match face_surface(&b.body, part.index)? {
                FaceSurface::Cylinder { origin, axis, .. } => (origin, axis),
                FaceSurface::Cone { apex, axis, .. } => (apex, axis),
                FaceSurface::Torus { center, axis, .. } => (center, axis),
                FaceSurface::Plane { .. } | FaceSurface::Sphere { .. } => return None,
            }
        };
        let frame = self.body_frame_at(b, reference.path()).ok()?;
        Some((apply_point(&frame, at), apply_vector(&frame, axis.vec())))
    }

    /// What a round size of `radius` measures that is on `reference`, a face or an edge of `model`: the
    /// same one for either rim of a hole and for its wall. A cylinder's face is it for itself and for a
    /// round edge that bounds no other cylinder. Any other round edge is it by itself, as a cone has
    /// another size at each. Read off the exact faces and edges, and never off where they lie: two holes
    /// on one axis are two. `None` where the model has no such radius, for a face that isn't a
    /// cylinder's, and when `reference` isn't found as one face or edge.
    pub fn round_part(&self, model: &Model, reference: Reference<'_>, radius: f64) -> Option<ReferencePart> {
        let (part, _) = self.reference_shape(model, reference)?;
        let state = model.state();
        let b = state.bodies.get(part.body)?;
        let wall = |face: usize| match face_surface(&b.body, face) {
            Some(FaceSurface::Cylinder { radius, .. }) => Some(radius),
            _ => None,
        };
        let (edge, index, exact) = if part.edge {
            let EdgeCurveKind::Circle { radius: exact, .. } = b.body.edge_curve_kind(part.index) else { return None };
            let walls: Vec<usize> = b.body.topology().edge_faces(part.index).into_iter().filter(|face| wall(*face).is_some()).collect();
            match *walls.as_slice() {
                [face] => (false, face, exact),
                _ => (true, part.index, exact),
            }
        } else {
            (false, part.index, wall(part.index)?)
        };
        ((exact - radius).abs() <= surface_tolerance(b)).then_some(ReferencePart { edge, index, ..part })
    }

    /// Edges of the picked edge's body that meet uniquely at one of its ends, naming that corner
    /// on that body even when another body touches the same point (#25108). `ends` are the ends
    /// (0 its start, 1 its end) to try, in order.
    pub fn edge_corner_edges(&self, model: &Model, pick: &EdgePick, path: &[u64], ends: &[usize]) -> Result<Vec<usize>> {
        let mut picker = Picker::new(self, model, path);
        let (body, edge) = picker.edge(pick)?;
        let (body_name, candidates) = {
            let b = picker.state.bodies.get(body).ok_or_else(|| DocError::Invalid("the body picked no longer exists".into()))?;
            let topology = b.body.topology();
            let vertices = topology.edge_vertices(edge).ok_or_else(|| DocError::Invalid(format!("edge {edge} of `{}` no longer exists", b.name)))?;
            if vertices[0] == vertices[1] {
                return Err(DocError::Invalid(format!("edge {edge} of `{}` is closed and has no ends", b.name)));
            }
            let named = BodyEdges::new(b);
            let candidates: Vec<Vec<usize>> = ends
                .iter()
                .filter_map(|&end| vertices.get(end))
                .map(|v| {
                    (0..topology.edge_count())
                        .filter(|&i| topology.edge_vertices(i).is_some_and(|e| e.contains(v)) && named.name(i).is_some())
                        .collect()
                })
                .collect();
            (b.name.clone(), candidates)
        };
        let mut last_err = DocError::Invalid(format!("edge {edge} of `{body_name}` has no corner uniquely named by its edges"));
        for incident in candidates {
            if incident.len() < 2 {
                continue;
            }
            if incident.len() <= MAX_VERTEX_EDGES {
                match picker.meeting(body, &incident) {
                    Ok(()) => return Ok(incident),
                    Err(e) => last_err = e,
                }
            } else {
                for &other in &incident {
                    if other == edge {
                        continue;
                    }
                    let pair = [edge, other];
                    match picker.meeting(body, &pair) {
                        Ok(()) => return Ok(pair.to_vec()),
                        Err(e) => last_err = e,
                    }
                }
            }
        }
        Err(last_err)
    }

    /// Whether the edge `pick` names is a circle or an arc, so its centre can stand in as a
    /// [`CornerPick::Centre`] (for example, a round edge seen edge-on in a view, #25581).
    pub fn edge_is_round(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> bool {
        let mut picker = Picker::new(self, model, path);
        picker.edge(pick).and_then(|(body, edge)| picker.round(body, edge)).is_ok()
    }

    /// For a round end of a slot (#38838), the end's own centre and the slot's, in the design's frame:
    /// `None` for any other edge.
    pub fn slot_centre(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Option<[Vec3; 2]> {
        let mut picker = Picker::new(self, model, path);
        let (body, edge) = picker.edge(pick).ok()?;
        let b = picker.state.bodies.get(body)?;
        let (_, centre) = slot_of(b, edge)?;
        let frame = self.body_frame_at(b, path).ok()?;
        Some([edge_circle(&b.body, edge)?.center, centre].map(|p| apply_point(&frame, p)))
    }

    /// Whether the edge `pick` names has a centre a `{centre}` pick can name on a view drawn on
    /// `basis`: it is a circle or an arc in the model ([`Document::edge_is_round`]), or the view
    /// draws it as one, as [`Document::corner_reference_on`] accepts it (#35510). With no basis,
    /// only the model's circles and arcs.
    pub fn edge_has_centre(&self, model: &Model, pick: &EdgePick, path: &[u64], basis: Option<&Plane>) -> bool {
        let mut picker = Picker::new(self, model, path);
        let Ok((body, edge)) = picker.edge(pick) else { return false };
        picker.round(body, edge).is_ok() || basis.is_some_and(|basis| self.round_in_view(model, &picker, body, edge, path, basis))
    }

    /// Whether edge `edge` of body `body`, found by `picker`, is a circle or an arc as a view on `basis`
    /// draws it: the test `radial` reads it by ([`Lookup::whole_arc`]), one for the engine and the
    /// drawing UI alike.
    fn round_in_view(&self, model: &Model, picker: &Picker<'_>, body: usize, edge: usize, path: &[u64], basis: &Plane) -> bool {
        let Ok((name, feature, names)) = picker.names(body, &[(edge, None)]) else { return false };
        names.into_iter().next().is_some_and(|name_of_edge| {
            let edge = ModelEdge { body: name, origin_feature: feature, name: name_of_edge, path: path.to_vec() };
            Lookup::new(self, model).whole_arc(&edge, basis).is_ok()
        })
    }

    /// The outermost point, on `side` along the unit direction `along` of the design's frame, of the
    /// circle or arc edge `pick` names on a body placed through `path`: the point a dimension
    /// measured that way ends at (#35223), found as the dimension finds it again. `None` when the
    /// edge is no circle or arc, or neither it nor an edge that runs on from it round the same
    /// circle reaches that point.
    pub fn edge_extreme_point(&self, model: &Model, pick: &EdgePick, path: &[u64], along: Vec3, side: Extreme) -> Option<Vec3> {
        let point = self.extreme_of(model, pick, path, along, side).ok()?;
        Lookup::new(self, model).extreme(&point, side, Some(along)).ok().map(|(at, _)| at)
    }

    /// The record of the outermost point, on `side` along `along`, of the edge `pick` names.
    fn extreme_of(&self, model: &Model, pick: &EdgePick, path: &[u64], along: Vec3, side: Extreme) -> Result<BodyPoint> {
        let mut picker = Picker::new(self, model, path);
        let (body, edge) = picker.edge(pick)?;
        let (body, origin_feature, edges) = picker.names(body, &[(edge, pick.point())])?;
        Ok(BodyPoint {
            body,
            origin_feature,
            edges,
            centre: false,
            end_of_first: None,
            extreme: Some(side),
            extreme_along: Some([along.x, along.y, along.z]),
            path: path.to_vec(),
        })
    }

    /// The flat face beside edge `pick` (on a body placed through `path`) that is square to the unit
    /// direction `along` of the design's frame, by its index among the body's faces: what a
    /// dimension from that edge to a round face's tangent measures from (#35223).
    pub fn edge_face_square_to(&self, model: &Model, pick: &EdgePick, path: &[u64], along: Vec3) -> Option<usize> {
        let mut picker = Picker::new(self, model, path);
        let (body, edge) = picker.edge(pick).ok()?;
        let b = picker.state.bodies.get(body)?;
        let frame = self.body_frame_at(b, path).ok()?;
        b.body.topology().edge_faces(edge).into_iter().find(|&face| {
            b.body.planar_face(face).is_some_and(|plane| {
                let normal = apply_vector(&frame, plane.normal());
                solidcraft_kernel::direction_cosine(normal.into(), along.into()).is_some_and(|c| c.abs() > SAME_WAY)
            })
        })
    }

    /// Whether an edge whose stroke is a chord or an ellipse is an open model arc a centre
    /// tool can mark. Read the placed curve directly: a hover need not name or mesh any edges.
    pub fn can_mark_open_arc(&self, model: &Model, body: &str, index: usize, path: &[u64], basis: &Plane) -> bool {
        let state = model.state();
        let mut placed = state
            .bodies
            .iter()
            .filter(|b| b.name == body && !b.body.is_mesh())
            .filter_map(|b| self.body_frame_at(b, path).ok().map(|frame| (&b.body, frame)));
        let Some((body, frame)) = placed.next() else { return false };
        placed.next().is_none() && edge_circle(body, index).is_some_and(|arc| open_arc_for_mark(&arc, &frame, basis).is_some())
    }

    /// The two round edges (circles or arcs, as [`Document::edge_is_round`] reads them) that bound
    /// the face `pick` names, by their index among its body's edges: a whole cylinder's two rims, or
    /// a rounded corner's two end arcs. The length that face's outline shows runs between their
    /// centres. None unless the face has exactly two.
    pub fn face_round_ends(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Option<[usize; 2]> {
        match self.face_round_edges(model, pick, path).as_slice() {
            [a, b] => Some([*a, *b]),
            _ => None,
        }
    }

    /// Every round edge (circle or arc, as [`Document::edge_is_round`] reads them) that bounds the
    /// face `pick` names, by their index among its body's edges, in order: all of them, where
    /// [`Document::face_round_ends`] wants exactly two (a fillet's torus has more than two).
    pub fn face_round_edges(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Vec<usize> {
        let mut picker = Picker::new(self, model, path);
        let Ok((body, face)) = picker.face(pick) else { return Vec::new() };
        let Some(state) = picker.state.bodies.get(body) else { return Vec::new() };
        let edges = solidcraft_kernel::face_edge_indices(&state.body, face);
        let mut round: Vec<usize> = edges.into_iter().filter(|&edge| picker.round(body, edge).is_ok()).collect();
        round.sort_unstable();
        round.dedup();
        round
    }

    /// The edges between the face `pick` names and another face of its body, by their index among
    /// the body's edges: the lines a view may draw where it draws the face's outline instead, such
    /// as where a fillet runs into the face beside it. A seam, with this face on both sides, is none.
    pub fn face_border_edges(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Vec<usize> {
        let mut picker = Picker::new(self, model, path);
        let Ok((body, face)) = picker.face(pick) else { return Vec::new() };
        let Some(state) = picker.state.bodies.get(body) else { return Vec::new() };
        let beside: BTreeSet<usize> = solidcraft_kernel::face_neighbours(&state.body, face)
            .into_iter()
            .flat_map(|other| solidcraft_kernel::face_edge_indices(&state.body, other))
            .collect();
        let edges = solidcraft_kernel::face_edge_indices(&state.body, face);
        edges.into_iter().filter(|edge| beside.contains(edge)).collect()
    }

    /// Each edge of face `face` (its index among body `body`'s faces, placed through `path`) that lies
    /// on a torus: the edge's index among the body's edges and points along it in the design's frame,
    /// for display. None for a face of another surface, or one that can't be read.
    pub fn torus_face_edges(&self, model: &Model, body: &str, face: usize, path: &[u64]) -> Vec<(usize, Vec<Vec3>)> {
        let mut picker = Picker::new(self, model, path);
        let pick = EdgePick::Index { body: body.to_owned(), index: face };
        let Ok((body, face)) = picker.face(&pick) else { return Vec::new() };
        let Some(b) = picker.state.bodies.get(body) else { return Vec::new() };
        if !matches!(face_surface(&b.body, face), Some(FaceSurface::Torus { .. })) {
            return Vec::new();
        }
        let Ok(frame) = self.body_frame_at(b, path) else { return Vec::new() };
        let query = solidcraft_kernel::query::Query::of(&b.body);
        let points = |edge| {
            let along = query.edge_points(edge, OUTLINE_EDGE_SAG_MM)?;
            Some((edge, along.into_iter().map(|(_, p)| apply_point(&frame, p)).collect()))
        };
        solidcraft_kernel::face_edge_indices(&b.body, face).into_iter().filter_map(points).collect()
    }

    /// The surface the named `face` lies on, found on `model` as a dimension finds it and read
    /// exactly off the body's face (never its mesh): a cylinder, a cone or a sphere, which a
    /// dimension measures off its outline, or another surface (a torus, a spline, a flat face).
    /// None when the face isn't found on one surface (a lost or mesh body, a name that finds faces
    /// on different surfaces).
    pub fn face_round(&self, model: &Model, face: &ModelFace) -> Option<RoundFace> {
        let lookup = Lookup::new(self, model);
        let (i, _) = lookup.body(&face.body, face.origin_feature, &face.path).ok()?;
        let b = lookup.state.bodies.get(i)?;
        let (found, _) = faces_named(b, &face.name);
        let kinds: Vec<RoundFace> = found
            .iter()
            .map(|&f| match face_surface(&b.body, f) {
                Some(FaceSurface::Cylinder { .. }) => RoundFace::Cylinder,
                Some(FaceSurface::Cone { .. }) => RoundFace::Cone,
                Some(FaceSurface::Sphere { .. }) => RoundFace::Sphere,
                Some(FaceSurface::Torus { .. }) => RoundFace::Torus,
                _ => RoundFace::Other,
            })
            .collect();
        let first = *kinds.first()?;
        kinds.iter().all(|k| *k == first).then_some(first)
    }

    /// The one face or edge `reference` finds on `model`, and what the exact model makes it
    /// ([`ReferenceShape`]): what decides which tolerances fit it (#36558). Read off the body's
    /// surfaces and curves, never its mesh. `None` when it isn't found as one face or edge, and for
    /// a point.
    pub fn reference_shape(&self, model: &Model, reference: Reference<'_>) -> Option<(ReferencePart, ReferenceShape)> {
        let mut lookup = Lookup::new(self, model);
        match reference {
            Reference::Face(face) => {
                let (body, frame) = lookup.body(&face.body, face.origin_feature, &face.path).ok()?;
                let b = lookup.state.bodies.get(body)?;
                let [index] = *faces_named(b, &face.name).0.as_slice() else { return None };
                let shape = match face_surface_kind(&b.body, index) {
                    FaceSurfaceKind::Analytic(FaceSurface::Plane { normal, .. }) => ReferenceShape::FlatFace(apply_vector(&frame, normal.vec())),
                    FaceSurfaceKind::Analytic(FaceSurface::Cylinder { axis, .. }) => ReferenceShape::CylinderFace(apply_vector(&frame, axis.vec())),
                    FaceSurfaceKind::Analytic(FaceSurface::Cone { axis, .. }) => ReferenceShape::ConeFace(apply_vector(&frame, axis.vec())),
                    FaceSurfaceKind::Analytic(FaceSurface::Sphere { .. }) => ReferenceShape::SphereFace,
                    FaceSurfaceKind::Analytic(FaceSurface::Torus { axis, .. }) => ReferenceShape::TorusFace(apply_vector(&frame, axis.vec())),
                    // A spline surface may be flat: the kernel says, at the face's own tolerance.
                    FaceSurfaceKind::Spline => match b.body.planar_face(index) {
                        Some(plane) => ReferenceShape::FlatFace(apply_vector(&frame, plane.normal())),
                        None => ReferenceShape::FreeformFace,
                    },
                    FaceSurfaceKind::Other => ReferenceShape::Unknown,
                };
                Some((ReferencePart { body, path: self.own_path(b, &face.path), edge: false, index }, shape))
            }
            Reference::Edge(edge) => {
                let (body, frame) = lookup.body(&edge.body, edge.origin_feature, &edge.path).ok()?;
                let index = match lookup.names(body).ok()?.matching(&edge.name)? {
                    EdgeMatch::Edge(index) => index,
                    EdgeMatch::Pieces(pieces) => match *pieces.as_slice() {
                        [index] => index,
                        _ => return None,
                    },
                };
                let b = lookup.state.bodies.get(body)?;
                let shape = match b.body.edge_curve_kind(index) {
                    EdgeCurveKind::Line => b
                        .body
                        .edge_line(index)
                        .map_or(ReferenceShape::Unknown, |line| ReferenceShape::StraightEdge(apply_vector(&frame, line.direction))),
                    EdgeCurveKind::Circle { axis, .. } => ReferenceShape::RoundEdge(apply_vector(&frame, axis.vec())),
                    _ => ReferenceShape::Unknown,
                };
                Some((ReferencePart { body, path: self.own_path(b, &edge.path), edge: true, index }, shape))
            }
            Reference::Point(_) => None,
        }
    }

    /// `path`, or empty when it is the placement body `b` has without one (its component's first
    /// occurrence, through its parents' first ones), so that both ways to name it are one.
    fn own_path(&self, b: &ModelBody, path: &[u64]) -> Vec<u64> {
        if self.in_own_place(self.model_body_component(b), path, 0) { Vec::new() } else { path.to_vec() }
    }

    /// Whether the placement `path` has the bodies of `component` where they are in component `within`
    /// without a path: through `component`'s first occurrence and its parents' first ones, up to
    /// `within`, wherever that is placed itself.
    fn in_own_place(&self, mut component: u64, path: &[u64], within: u64) -> bool {
        for id in path.iter().rev() {
            if component == within {
                return true;
            }
            match self.occurrence_of(component) {
                Some(first) if first.id == *id => component = first.parent,
                _ => return false,
            }
        }
        component == within
    }

    /// Whether `part`, found for a reference that component `saved_in` saved without a placement, is
    /// the face or edge `asked` (#36555). What is saved in a part is on each placement of it. What an
    /// assembly saves for a part it places is on that place alone, wherever the assembly is placed.
    pub fn is_part_at(&self, model: &Model, part: &ReferencePart, saved_in: u64, asked: &ReferencePart) -> bool {
        let state = model.state();
        (part.body, part.edge, part.index) == (asked.body, asked.edge, asked.index)
            && (asked.path.is_empty()
                || state.bodies.get(asked.body).is_some_and(|b| self.in_own_place(self.model_body_component(b), &asked.path, saved_in)))
    }

    /// Whether what component `saved_in` saved without a placement, on a body of component `owner`, is
    /// at the placement `path` (#36555): [`Document::is_part_at`]'s rule, for a face or an edge the model
    /// doesn't have any more. With the feature that made the body deleted no `owner` is known, and the
    /// component that `path` places is taken for it. False for a path that is no placement now.
    pub fn is_saved_at(&self, owner: Option<u64>, saved_in: u64, path: &[u64]) -> bool {
        let Some(last) = path.last() else { return true };
        let placed = self.occurrences.iter().find(|o| o.id == *last).map(|o| o.component);
        self.placement_frame(path).is_ok()
            && placed.is_some_and(|component| owner.is_none_or(|owner| owner == component) && self.in_own_place(component, path, saved_in))
    }

    /// Every face or edge `reference` finds on `model` (#36555): the one [`Document::reference_shape`]
    /// gives, or each piece of a face or an edge that later features cut. Only a name without a number
    /// has pieces, since a numbered one is one piece of several. Empty when nothing is found, and for a
    /// point.
    pub fn reference_parts(&self, model: &Model, reference: Reference<'_>) -> Vec<ReferencePart> {
        if let Some((part, _)) = self.reference_shape(model, reference) {
            return vec![part];
        }
        let (name, origin_feature, path) = match reference {
            Reference::Face(face) => (&face.name, face.origin_feature, &face.path),
            Reference::Edge(edge) => (&edge.name, edge.origin_feature, &edge.path),
            Reference::Point(_) => return Vec::new(),
        };
        let lookup = Lookup::new(self, model);
        let Ok((body, _)) = lookup.body(reference.body(), origin_feature, path) else { return Vec::new() };
        let Some(b) = lookup.state.bodies.get(body) else { return Vec::new() };
        let edge = matches!(reference, Reference::Edge(_));
        let pieces = match edge {
            true => edges_between_named_faces(b, name),
            false if strip_piece(name) == name => faces_named(b, name).0,
            false => Vec::new(),
        };
        pieces.into_iter().map(|index| ReferencePart { body, path: self.own_path(b, path), edge, index }).collect()
    }

    /// The faces and edges that stand for the same thing as the one `reference` finds on `model`, that
    /// one with them, or each piece of it (#36555). Someone who asks about a hole's wall also means
    /// what is saved on its rim, such as its diameter. Read off the body's exact surfaces, curves and
    /// topology:
    ///
    /// - a cylinder or cone face, with the circles and arcs that bound it (a keyed bore's too);
    /// - a circle or an arc, with the cylinder and cone faces it bounds and their other circles;
    /// - a wall or a rim of one whole round hole or boss, with all its walls and rims
    ///   ([`solidcraft_kernel::like_features`]);
    /// - any other face or edge, alone: a hole's rim on a flat face is the hole's, not the face's.
    ///
    /// Empty when `reference` isn't found, and for a point.
    pub fn feature_parts(&self, model: &Model, reference: Reference<'_>) -> Vec<ReferencePart> {
        let pieces = self.reference_parts(model, reference);
        let Some(asked) = pieces.first().cloned() else { return Vec::new() };
        let state = model.state();
        let Some(b) = state.bodies.get(asked.body) else { return pieces };
        let picked: BTreeSet<usize> = pieces.iter().map(|piece| piece.index).collect();
        let topology = b.body.topology();
        let circle = |e: &usize| matches!(b.body.edge_curve_kind(*e), EdgeCurveKind::Circle { .. });
        let round =
            |f: &usize| matches!(face_surface_kind(&b.body, *f), FaceSurfaceKind::Analytic(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }));
        let mut faces: BTreeSet<usize> = match asked.edge {
            true => picked.iter().copied().filter(circle).flat_map(|e| topology.edge_faces(e)).filter(round).collect(),
            false => picked.iter().copied().filter(round).collect(),
        };
        let bounds = |f: &usize| topology.face_edge_loops(*f).into_iter().flatten().flatten().map(|(e, _)| e as usize).filter(circle);
        let mut edges: BTreeSet<usize> = faces.iter().flat_map(bounds).collect();
        // A body the kernel can't group keeps what its own faces and edges say.
        for whole in solidcraft_kernel::like_features(&b.body).into_iter().flatten().flatten() {
            let held = if asked.edge { &whole.rims } else { &whole.faces };
            if held.iter().any(|index| picked.contains(index)) {
                faces.extend(whole.faces);
                edges.extend(whole.rims);
            }
        }
        if asked.edge { &mut edges } else { &mut faces }.extend(picked);
        let part = |edge: bool, index: usize| ReferencePart { body: asked.body, path: asked.path.clone(), edge, index };
        faces.iter().map(|f| part(false, *f)).chain(edges.iter().map(|e| part(true, *e))).collect()
    }

    /// The flat face `pick` names, found as [`Document::face_reference`] finds it: a point of its
    /// plane and its normal, in the design's frame, exactly (the body's planar face, never its mesh).
    /// A face that isn't flat is refused.
    pub fn face_plane(&self, model: &Model, pick: &EdgePick, path: &[u64]) -> Result<(Vec3, Vec3)> {
        let mut picker = Picker::new(self, model, path);
        let (body, face) = picker.face(pick)?;
        let b = picker.state.bodies.get(body).ok_or_else(|| DocError::Invalid("the body picked no longer exists".into()))?;
        let plane = b
            .body
            .planar_face(face)
            .ok_or_else(|| DocError::Invalid(format!("{} of `{}` isn't flat: give a flat face", crate::face_numbers::face(face), b.name)))?;
        let frame = self.body_frame_at(b, path)?;
        Ok((apply_point(&frame, plane.origin), apply_vector(&frame, plane.normal())))
    }

    /// Why no exact body called `body` is among `bodies` (#30345): a mesh body of that name has no
    /// exact faces; otherwise there is no body of that name, and the message names the bodies there
    /// are, and says so when `body` is the name of a feature rather than of a body.
    fn no_exact_body(&self, bodies: &crate::BodySlice, body: &str) -> DocError {
        if bodies.iter().any(|b| b.name == body) {
            return DocError::Invalid(format!(
                "body `{body}` is a mesh body, which has no exact faces to measure; use Convert Mesh to make it a solid first"
            ));
        }
        const SHOWN: usize = 8;
        let mut names: Vec<String> = bodies.iter().filter(|b| !b.body.is_mesh()).map(|b| format!("`{}`", b.name)).collect();
        names.dedup();
        let more = names.len().saturating_sub(SHOWN);
        names.truncate(SHOWN);
        let mut there = match names.len() {
            0 => "the design has no exact body".to_string(),
            _ => format!("the bodies are {}", names.join(", ")),
        };
        if more > 0 {
            there.push_str(&format!(" and {more} more"));
        }
        let feature = if self.features.iter().any(|f| crate::same_feature_name(&f.name, body)) {
            format!("`{body}` is a feature, not a body; ")
        } else {
            String::new()
        };
        DocError::Invalid(format!("no body `{body}`: {feature}{there}"))
    }

    /// The dimension for the overall width (`vertical` false: along the view's horizontal) or height
    /// of body `body`, placed through `path`, on the view through `basis`, rounded corners included:
    /// a dimension between the two flat faces that bound it, each found by name, so it is the
    /// `faces` kind. Exact: the faces are the body's planar faces square to the view's axis, and the
    /// body's exact box must reach no farther than the two. The dimension can also go to the
    /// tangent of an outside sphere or of a cylinder whose axis is square to the view's axis.
    /// A body bounded on both sides by one whole cylinder or circle takes that round's diameter
    /// ([`Document::overall_round`], #25951). Where a corner is the body's extreme on each side, as
    /// a mitred end's is, it is a `linear` dimension between those corners, and where a curved edge
    /// turns back there, as a mitred round pipe's does, between those points
    /// ([`Document::overall_to_corners`], #28319).
    pub fn overall_kind(&self, model: &Model, body: &str, path: &[u64], basis: &Plane, vertical: bool) -> Result<DimensionKind> {
        let state = model.state();
        let b = state.bodies.iter().find(|b| b.name == body && !b.body.is_mesh()).ok_or_else(|| self.no_exact_body(&state.bodies, body))?;
        let frame = self.body_frame_at(b, path)?;
        let axis: [f64; 3] = (if vertical { basis.y } else { basis.x }).into();
        let tol = surface_tolerance(b);
        // The flat faces square to the axis, by where they cut it.
        let mut square: Vec<(usize, f64)> = Vec::new();
        for f in 0..b.body.face_count() {
            let Some(plane) = b.body.planar_face(f) else { continue };
            match solidcraft_kernel::affine::square_plane_offset(&frame, plane.origin.into(), plane.normal().into(), axis) {
                Ok(Some(offset)) => square.push((f, offset)),
                Ok(None) => {}
                Err(why) => return Err(axis_refusal(why)),
            }
        }
        let way = if vertical { "height" } else { "width" };
        let by_offset = |p: &&(usize, f64), q: &&(usize, f64)| p.1.total_cmp(&q.1);
        let flat = || -> Result<(usize, usize)> {
            let extent = body_extent_in_view(b, &frame, basis, vertical)?;
            // Said only when no round bounds it either (the fallbacks below), so it says so.
            let (Some(low), Some(high)) = (square.iter().min_by(by_offset), square.iter().max_by(by_offset)) else {
                return Err(DocError::Invalid(format!(
                    "body `{body}` has no flat face square to the view's {way}, and no supported round bounds its overall {way} ({extent:.3} mm): dimension what bounds it there (silhouettes)"
                )));
            };
            require(square.len() > 1, || {
                format!(
                    "body `{body}` has only one flat face square to the view's {way}, and no supported round bounds its overall {way} ({extent:.3} mm) on the other side: dimension what bounds it there (silhouettes)"
                )
            })?;
            let gap = high.1 - low.1;
            require(gap > tol, || {
                format!(
                    "body `{body}`'s flat faces square to the view's {way} lie on one side only, and no supported round bounds its overall {way} ({extent:.3} mm) on the other: dimension what bounds it there (silhouettes)"
                )
            })?;
            require((extent - gap).abs() <= tol * 10.0, || {
                format!(
                    "body `{body}` reaches {:.3} mm past its two flat faces along the view's {way}: dimension what bounds it there (silhouettes), or turn the view square to the part",
                    (extent - gap).abs()
                )
            })?;
            Ok((low.0, high.0))
        };
        let face = |f: usize| self.face_reference(model, &EdgePick::Index { body: body.to_string(), index: f }, path);
        match flat() {
            Ok((low, high)) => Ok(DimensionKind::Faces { a: face(low)?, b: face(high)?, direction: LinearDirection::Aligned }),
            // A round can bound a `faces` dimension at its tangent along the view's width or height.
            // A whole cylinder or circle bounding both sides takes its diameter (#25951).
            Err(refusal) => self
                .overall_to_rounds(model, b, path, &frame, &square, basis, vertical, tol)?
                .or_else(|| {
                    let extent = body_extent_in_view(b, &frame, basis, vertical).ok()?;
                    self.overall_round(model, b, &frame, path, basis, vertical, extent)
                        .or_else(|| self.overall_to_corners(model, b, &frame, path, basis, vertical, extent, tol))
                })
                .ok_or(refusal),
        }
    }

    /// The two faces of body `b` (placed by `frame`) that bound it along the view's height (when
    /// `vertical`) or width. At least one end is at the tangent of an outside sphere or of a
    /// cylinder whose axis is square to that way. `square` is the flat faces square to the way,
    /// by where they cut it, and a flat face wins a tie. The faces must measure the body's exact
    /// extent (to `tol` times ten). A single round bounding both ends has its own size dimension.
    #[allow(clippy::too_many_arguments)]
    fn overall_to_rounds(
        &self,
        model: &Model,
        b: &ModelBody,
        path: &[u64],
        frame: &Mat,
        square: &[(usize, f64)],
        basis: &Plane,
        vertical: bool,
        tol: f64,
    ) -> Result<Option<DimensionKind>> {
        let along = if vertical { basis.y } else { basis.x };
        let extent = body_extent_in_view(b, frame, basis, vertical)?;
        // Each end: the face, its offset along the way, and its round surface if it has one.
        let mut low: Option<(usize, f64, Option<usize>)> = square.iter().min_by(|p, q| p.1.total_cmp(&q.1)).map(|&(f, at)| (f, at, None));
        let mut high: Option<(usize, f64, Option<usize>)> = square.iter().max_by(|p, q| p.1.total_cmp(&q.1)).map(|&(f, at)| (f, at, None));
        // One round surface may be split across several faces.
        let mut rounds: Vec<(Curved, Vec<usize>)> = Vec::new();
        for (f, curved) in curved_of(b).into_iter().enumerate() {
            let Some(surface @ (Curved::Cylinder(_) | Curved::Sphere(_) | Curved::Torus(_) | Curved::Cone(_))) = curved else { continue };
            if b.body.face_sense(f) != Some(true) {
                continue;
            }
            match rounds.iter_mut().find(|(round, _)| round.same(&surface, tol)) {
                Some((_, faces)) => faces.push(f),
                None => rounds.push((surface, vec![f])),
            }
        }
        // Tori last, so a torus only bounds the body where it reaches past every other face: a
        // rounded rim meets the cylinder below it at that cylinder's tangent, and the cylinder keeps it.
        let torus_last = |(_, (surface, _)): &(usize, &(Curved, Vec<usize>))| matches!(surface, Curved::Torus(_));
        let ordered = rounds.iter().enumerate().filter(|r| !torus_last(r)).chain(rounds.iter().enumerate().filter(torus_last));
        for (i, (surface, faces)) in ordered {
            if let Curved::Sphere(sphere) = surface {
                let offset = |point: Vec3| solidcraft_kernel::affine::distance_along([0.0; 3], along.into(), point.into());
                if let Some(from) = sphere_tangent(b, frame, *sphere, faces, -along, tol).map(offset)
                    && low.is_none_or(|(_, at, _)| from < at - tol)
                {
                    low = Some((faces[0], from, Some(i)));
                }
                if let Some(to) = sphere_tangent(b, frame, *sphere, faces, along, tol).map(offset)
                    && high.is_none_or(|(_, at, _)| to > at + tol)
                {
                    high = Some((faces[0], to, Some(i)));
                }
                continue;
            }
            if let Curved::Torus(torus) = surface {
                // A torus's tangents are read only along a way square to its axis.
                let offset = |point: Vec3| solidcraft_kernel::affine::distance_along([0.0; 3], along.into(), point.into());
                let tangent = |way: Vec3| torus_tangent(b, frame, *torus, faces, way, tol).ok().flatten().map(offset);
                if let Some(from) = tangent(-along)
                    && low.is_none_or(|(_, at, _)| from < at - tol)
                {
                    low = Some((faces[0], from, Some(i)));
                }
                if let Some(to) = tangent(along)
                    && high.is_none_or(|(_, at, _)| to > at + tol)
                {
                    high = Some((faces[0], to, Some(i)));
                }
                continue;
            }
            if let Curved::Cone(cone) = surface {
                let offset = |point: Vec3| solidcraft_kernel::affine::distance_along([0.0; 3], along.into(), point.into());
                if let Ok(Some(from)) = cone_tangent(b, frame, *cone, faces, -along, tol)
                    && low.is_none_or(|(_, at, _)| offset(from) < at - tol)
                {
                    low = Some((faces[0], offset(from), Some(i)));
                }
                if let Ok(Some(to)) = cone_tangent(b, frame, *cone, faces, along, tol)
                    && high.is_none_or(|(_, at, _)| offset(to) > at + tol)
                {
                    high = Some((faces[0], offset(to), Some(i)));
                }
                continue;
            }
            let Curved::Cylinder(c) = surface else { continue };
            let round = solidcraft_feature_drawing::round_reach::Round {
                origin: apply_point(frame, c.origin),
                axis: apply_vector(frame, c.axis),
                radius: c.radius,
            };
            let Ok(([from, to], axis)) = round.reach_along(along) else { continue };
            let on = OnCylinder {
                cylinder: Cylinder { origin: round.origin, axis, radius: c.radius },
                local_cylinder: *c,
                body: 0,
                frame: *frame,
                faces: faces.clone(),
                tol,
                exact: true,
            };
            if low.is_none_or(|(_, at, _)| from < at - tol) && on.covers(b, -along)? {
                low = Some((faces[0], from, Some(i)));
            }
            if high.is_none_or(|(_, at, _)| to > at + tol) && on.covers(b, along)? {
                high = Some((faces[0], to, Some(i)));
            }
        }
        let (Some((low, _, low_round)), Some((high, _, high_round))) = (low, high) else { return Ok(None) };
        // A cylinder or sphere bounding both ends has its own size dimension; a torus has none for
        // its widest size (a turned barrel's side, #34092), so its two tangents bound it.
        let sized = |round: usize| rounds.get(round).is_some_and(|(surface, _)| !matches!(surface, Curved::Torus(_)));
        if low_round.is_none() && high_round.is_none() || low_round.is_some_and(sized) && low_round == high_round {
            return Ok(None);
        }
        let face = |f: usize| self.face_reference(model, &EdgePick::Index { body: b.name.clone(), index: f }, path).ok();
        let (Some(a), Some(b)) = (face(low), face(high)) else { return Ok(None) };
        let direction = if vertical { LinearDirection::Vertical } else { LinearDirection::Horizontal };
        // Read as the dimension will read it, so what it saves measures the body's extent.
        let Ok(found) = Lookup::new(self, model).faces(&a, &b, direction, basis) else { return Ok(None) };
        Ok(((found.measured.value - extent).abs() <= tol * 10.0).then_some(DimensionKind::Faces { a, b, direction }))
    }

    /// The overall width or height of body `b` (placed by `frame`, through `path`) on the view
    /// through `basis`, between two of its corners, when a corner is the body's extreme that way on
    /// both sides: a mitred or slanted end, whose face isn't square to the way, reaches furthest at
    /// a corner (#28319). A round pipe's mitred end has no corner there: it reaches furthest where
    /// its rim turns back along the way, so where the corners alone don't bound the body, those
    /// points of its curved edges count too, each named by its edge. The points' distance along the
    /// way must be the body's `extent`, from its exact box, so no round or curved face bulges past
    /// them. Of the points at each extreme, the first that names one point is taken. None when no
    /// corner and no such point is an extreme on either side.
    #[allow(clippy::too_many_arguments)]
    fn overall_to_corners(
        &self,
        model: &Model,
        b: &ModelBody,
        frame: &Mat,
        path: &[u64],
        basis: &Plane,
        vertical: bool,
        extent: f64,
        tol: f64,
    ) -> Option<DimensionKind> {
        let along = if vertical { basis.y } else { basis.x };
        let offset = |point: Vec3| solidcraft_kernel::affine::distance_along([0.0; 3], along.into(), point.into());
        // A mitre's long point is shared with the member it meets, so the corner is this body's.
        let name = b.name.as_str();
        let corner = |p: Vec3| self.corner_reference_drawn(model, &CornerPick::Point(p), path, |body| body == name).ok();
        let turn = |edge: usize, side: Extreme| {
            let pick = EdgePick::Index { body: b.name.clone(), index: edge };
            self.extreme_of(model, &pick, path, along, side).ok().map(ModelPoint::Body)
        };
        let mut points: Vec<(Vec3, f64, Option<(usize, Extreme)>)> =
            (0..b.body.vertex_count()).filter_map(|v| b.body.vertex_point(v)).map(|p| apply_point(frame, p)).map(|p| (p, offset(p), None)).collect();
        let bounds = |points: &[(Vec3, f64, Option<(usize, Extreme)>)]| {
            let low = points.iter().map(|c| c.1).min_by(f64::total_cmp)?;
            let high = points.iter().map(|c| c.1).max_by(f64::total_cmp)?;
            ((high - low - extent).abs() <= tol * 10.0).then_some((low, high))
        };
        let (low, high) = match bounds(&points) {
            Some(corners) => corners,
            None => {
                let back = mat_inverse(frame)?;
                for (e, side) in (0..b.body.edge_count()).flat_map(|e| [(e, Extreme::Low), (e, Extreme::High)]) {
                    let way = apply_vector(&back, if side == Extreme::High { along } else { -along });
                    if let Some(p) = b.body.edge_curve(e).and_then(|c| c.farthest_turn(way)).map(|p| apply_point(frame, p)) {
                        points.push((p, offset(p), Some((e, side))));
                    }
                }
                bounds(&points)?
            }
        };
        let named = |at: f64, end: Extreme| -> Vec<(ModelPoint, Vec3)> {
            points
                .iter()
                .filter(|c| (c.1 - at).abs() <= tol)
                .filter_map(|c| {
                    match c.2 {
                        Some((edge, side)) => (side == end).then(|| turn(edge, side)).flatten(),
                        None => corner(c.0),
                    }
                    .map(|r| (r, c.0))
                })
                .collect()
        };
        // Of the points at each extreme, the pair nearest one depth: a line in the view's plane
        // isn't foreshortened, so its reading can't be switched to a longer true length.
        let depth = |p: Vec3| solidcraft_kernel::affine::distance_along([0.0; 3], basis.normal().into(), p.into());
        let (lows, highs) = (named(low, Extreme::Low), named(high, Extreme::High));
        let (a, b) = lows
            .iter()
            .flat_map(|l| highs.iter().map(move |h| (l, h)))
            .min_by(|x, y| (depth(x.0.1) - depth(x.1.1)).abs().total_cmp(&(depth(y.0.1) - depth(y.1.1)).abs()))
            .map(|(l, h)| (l.0.clone(), h.0.clone()))?;
        let direction = if vertical { LinearDirection::Vertical } else { LinearDirection::Horizontal };
        // Read where the dimension will find them, so what it saves measures the body's extent.
        let mut lookup = Lookup::new(self, model);
        let mut at = |p: &ModelPoint| match p {
            ModelPoint::Body(point) => match point.extreme {
                Some(side) => lookup.extreme(point, side, Some(along)),
                None => lookup.corner(point),
            }
            .ok()
            .map(|(q, _)| q),
            ModelPoint::Intersection(_) | ModelPoint::Crossing(_) | ModelPoint::Centre(_) => None,
        };
        let (from, to) = (at(&a)?, at(&b)?);
        let measured = measure::linear(basis, from, to, direction, Reading::Projected).ok()?;
        ((measured.value - extent).abs() <= tol * 10.0).then_some(DimensionKind::Linear { a, b, direction, reading: Reading::Projected })
    }

    /// The overall width or height of body `b` (placed by `frame`, through `path`) on the view
    /// through `basis`, as [`Document::overall_kind`] measures it, when a round bounds the body
    /// there on both sides: the diameter of a whole cylinder whose axis runs square to that way, on
    /// a view that doesn't look along it (its two silhouettes are then the body's extremes), or the
    /// diameter of a circle the view sees face on, whose arcs on the body reach both extremes. The
    /// diameter must be the body's `extent` that way, from its exact box. None when no round
    /// bounds it.
    #[allow(clippy::too_many_arguments)]
    fn overall_round(
        &self,
        model: &Model,
        b: &ModelBody,
        frame: &Mat,
        path: &[u64],
        basis: &Plane,
        vertical: bool,
        extent: f64,
    ) -> Option<DimensionKind> {
        let tol = surface_tolerance(b);
        let fits = |radius: f64| (2.0 * radius - extent).abs() <= tol * 10.0;
        // Worked in the body's own frame, which the occurrence carries rigidly to the design's.
        let local = |d: Vec3| solidcraft_kernel::affine::line_in_frame(frame, [0.0; 3], d.into()).ok().map(|(_, d)| d);
        let way = local(if vertical { basis.y } else { basis.x })?;
        let view = local(basis.normal())?;
        // How nearly `a` runs along `b`, either way (the kernel's cosine).
        let along = |a: Vec3, b: [f64; 3]| cad_geom::affine::direction_cosine(a.into(), b).map(f64::abs);
        let pick = |index: usize| EdgePick::Index { body: b.name.clone(), index };
        let mut lookup = Lookup::new(self, model);
        for f in 0..b.body.face_count() {
            let Some(FaceSurface::Cylinder { axis, radius, .. }) = face_surface(&b.body, f) else { continue };
            let axis = Vec3::from(axis);
            let square = along(axis, way).is_some_and(|c| c <= EDGE_ON) && along(axis, view).is_some_and(|c| c <= SAME_WAY);
            if !fits(radius) || !square {
                continue;
            }
            // Read as the dimension will be: both silhouettes on the body's faces on that cylinder.
            let Ok(face) = self.face_reference(model, &pick(f), path) else { continue };
            if lookup.cylinder(&face, basis).is_ok() {
                return Some(DimensionKind::Cylinder { face });
            }
        }
        let circles: Vec<(usize, EdgeCircle)> = (0..b.body.edge_count())
            .filter_map(|e| edge_circle(&b.body, e).map(|c| (e, c)))
            .filter(|(_, c)| fits(c.radius) && along(Vec3::from(c.axis), view).is_some_and(|c| c > SAME_WAY))
            .collect();
        let arcs: Vec<CircleArc> = circles
            .iter()
            .map(|(_, c)| CircleArc { center: c.center, axis: Vec3::from(c.axis), radius: c.radius, start: c.start, angle: c.angle })
            .collect();
        for (i, (e, _)) in circles.iter().enumerate() {
            // Both extremes of the circle that way lie on the body's arcs of it.
            if !arcs_span_across(&arcs, i, Vec3::from(way), tol) {
                continue;
            }
            let Ok(edge) = self.edge_reference(model, &pick(*e), path) else { continue };
            if lookup.whole_arc(&edge, basis).is_ok() {
                return Some(DimensionKind::Radial { edge, diameter: true, linear: None });
            }
        }
        None
    }

    /// How far body `body` (placed through `path`) reaches along the unit vector `axis` of the design's
    /// frame, from its exact box, when `axis` runs along one of the body's own axes (so the box is
    /// tight there); none otherwise, or when the body has no exact box. Used to tell a straight
    /// edge shorter than the body it belongs to.
    pub fn body_extent_along(&self, model: &Model, body: &str, path: &[u64], axis: Vec3) -> Option<f64> {
        let state = model.state();
        let b = state.bodies.iter().find(|b| b.name == body && !b.body.is_mesh())?;
        let frame = self.body_frame_at(b, path).ok()?;
        let along_one = solidcraft_kernel::affine::along_own_axes(&frame, axis.into()).ok()?;
        if along_one { body_extent(b, &frame, axis.into()).ok() } else { None }
    }

    /// What a dimension between silhouettes `a` and `b` is on `model` (this design's): when both
    /// faces lie on one cylinder of one body placed once, that cylinder's diameter, which takes no
    /// direction; else the distance between them along `direction`, aligned if none.
    pub fn silhouettes_kind(&self, model: &Model, a: Silhouette, b: Silhouette, direction: Option<LinearDirection>) -> Result<DimensionKind> {
        let mut lookup = Lookup::new(self, model);
        let one = match (lookup.on_cylinder(&a.face), lookup.on_cylinder(&b.face)) {
            (Ok(x), Ok(y)) => x.body == y.body && a.face.path == b.face.path && same_cylinder(&x.cylinder, &y.cylinder, x.tol),
            _ => false,
        };
        match (one, direction) {
            (true, Some(_)) => Err(DocError::Invalid("both silhouettes are on one cylinder: its diameter takes no direction".into())),
            (true, None) => Ok(DimensionKind::Cylinder { face: a.face }),
            (false, direction) => Ok(DimensionKind::Silhouettes { a, b, direction: direction.unwrap_or(LinearDirection::Aligned) }),
        }
    }

    /// The cylinder `face` lies on, as the view through `basis` shows it: its two silhouettes, and
    /// which of them lie on the body's faces on that cylinder, as a `cylinder` or `silhouettes`
    /// dimension reads them. A whole cylinder has both; a fillet's quarter round only one.
    pub fn seen_cylinder(&self, model: &Model, face: &ModelFace, basis: &Plane) -> std::result::Result<SeenCylinder, Status> {
        let mut lookup = Lookup::new(self, model);
        let on = lookup.on_cylinder(face)?;
        let way = measure::silhouette_side(basis, on.cylinder.axis).map_err(|e| Status::Unmeasurable(e.0.to_string()))?;
        let b = lookup.state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        Ok(SeenCylinder { cylinder: on.cylinder, way, on: [on.sees(b, way)?, on.sees(b, -way)?] })
    }

    /// The one flat face `face` names, in the design's frame and exactly: the plane is the one the
    /// kernel finds the face in, out of the material, and the middle its area's centroid, never its
    /// mesh. What a tolerance zone is described on (#36626). A blend or a revolution the kernel finds
    /// flat is flat too. `None` for a face that isn't; an error says why it isn't found as one face.
    /// [`FlatFace::exact`] says whether it is surely the face the name was given to.
    pub fn flat_face(&self, model: &Model, face: &ModelFace) -> std::result::Result<Option<FlatFace>, Status> {
        let mut lookup = Lookup::new(self, model);
        let (body, own_place) = lookup.body(&face.body, face.origin_feature, &face.path)?;
        let state = Arc::clone(&lookup.state);
        let b = state.bodies.get(body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let (found, exact) = faces_named(b, &face.name);
        let index = match *found.as_slice() {
            [index] => index,
            [] => return Err(lookup.lost_face(body, &face.name)),
            _ => return Err(Status::Ambiguous(face_candidates(b, &found))),
        };
        let plane = match b.body.sketch_plane_of_face(index) {
            SketchPlane::Flat(plane) => plane,
            SketchPlane::NotFlat => return Ok(None),
            SketchPlane::Undecided => {
                return Err(Status::Unmeasurable(format!("the kernel stopped before it told whether face `{}` is flat", face.name)));
            }
        };
        let unmeasured = |why: &str| Status::Unmeasurable(format!("the middle of face `{}` can't be worked out: {why}", face.name));
        let (_, centroid) = b.body.face_centroid(index).map_err(|e| unmeasured(&e.to_string()))?.ok_or_else(|| unmeasured("it has no area"))?;
        // Where the world shows this copy: inside a flexible occurrence of a linked subassembly a
        // part has a place of its own, which `body_frame_at` doesn't follow.
        let frame = if face.path.is_empty() {
            own_place
        } else {
            let placed = self.path_transform(self.model_body_component(b), &face.path);
            let placed = placed.ok_or_else(|| Status::lost("the occurrence its body is placed through no longer exists"))?;
            self.model_body_offset(b).map_or(placed, |offset| crate::mat_mul(&placed, offset))
        };
        Ok(Some(FlatFace {
            middle: apply_point(&frame, plane.to_world(plane.to_local(centroid))),
            normal: apply_vector(&frame, plane.normal()),
            exact,
            part: (body, face.path.clone(), index),
            own: (plane, frame),
        }))
    }

    /// The cylinder `face` lies on (the pieces it was cut into, all on one), in the design's frame
    /// with a unit axis: what a bend note finds its bend by.
    pub fn face_cylinder(&self, model: &Model, face: &ModelFace) -> std::result::Result<Cylinder, Status> {
        Ok(Lookup::new(self, model).on_cylinder(face)?.cylinder)
    }

    /// Whether `reference` still finds on `model` (this design's) the one edge, corner or face it
    /// names, neither lost nor cut into pieces: a repair keeps such a reference, whatever else its
    /// dimension lost.
    pub fn finds_one(&self, model: &Model, reference: Reference<'_>) -> bool {
        Lookup::new(self, model).finds_one(reference)
    }

    /// The one face each of `asked` names on `model` (this design's), at the point of it nearest the
    /// point beside it: where a leader that ended there ends now. None when the name finds no face, or
    /// several.
    pub fn points_on_faces(&self, model: &Model, asked: &[(&ModelFace, Vec3)]) -> Vec<Option<LeaderEnd>> {
        Lookup::new(self, model).points_on_faces(asked)
    }

    /// Whether `reference` names, on `model`, the wall or a rim of one whole round hole or boss:
    /// the faces a face's name finds are all walls of one, or the edges an edge's name finds are all
    /// pieces of its rims ([`Lookup::whole_round`]). Its axis is then a derived feature of size a
    /// frame can control (#35507). Else the status that says why not.
    pub fn whole_round(&self, model: &Model, reference: Reference<'_>) -> std::result::Result<(), Status> {
        Lookup::new(self, model).whole_round(reference)
    }

    /// Whether every reference `point` depends on still finds the one thing it names on `model`.
    pub fn finds_one_point(&self, model: &Model, point: &ModelPoint) -> bool {
        let mut lookup = Lookup::new(self, model);
        point.references().into_iter().all(|r| lookup.finds_one(r))
    }

    /// As [`Document::finds_one_point`], read on `view`: a crossing finds its point only where its
    /// edge still crosses the view's cut, which its edge alone doesn't say, and a centre may be that
    /// of an edge only the view draws as a circle (#35510).
    pub fn finds_one_point_on(&self, model: &Model, point: &ModelPoint, view: Option<&ResolvedView>) -> bool {
        match point {
            ModelPoint::Crossing(point) => Lookup::new(self, model).crossing(&point.crossing, view.and_then(section_plane).as_ref()).is_ok(),
            ModelPoint::Body(body) if body.centre => Lookup::new(self, model).point(point, view.map(|v| &v.basis), None, None).is_ok(),
            _ => self.finds_one_point(model, point),
        }
    }

    /// The line `pick` names on `model` (this design's), as a virtual sharp intersection saves it:
    /// a straight edge (or a round edge that a view may see edge-on) or the axis of a cylinder or
    /// cone face.
    pub fn line_reference(&self, model: &Model, pick: &LinePick) -> Result<ModelLine> {
        match pick {
            LinePick::Edge { pick, path } => {
                let mut picker = Picker::new(self, model, path);
                let (body, edge) = picker.edge(pick)?;
                let straight = picker.state.bodies.get(body).is_some_and(|b| is_straight(b, edge));
                if !straight && picker.round(body, edge).is_err() {
                    let body_name = picker.state.bodies.get(body).map_or("", |b| b.name.as_str());
                    return Err(DocError::Invalid(format!(
                        "edge {edge} of `{body_name}` isn't straight or circular: give a straight edge or a cylinder or cone axis"
                    )));
                }
                let (body, origin_feature, mut names) = picker.names(body, &[(edge, pick.point())])?;
                let name = names.drain(..).next().ok_or_else(|| DocError::Invalid(format!("edge {edge} has no name")))?;
                Ok(ModelLine::Edge(ModelEdge { body, origin_feature, name, path: path.clone() }))
            }
            LinePick::Axis { pick, path } => {
                let mut picker = Picker::new(self, model, path);
                let (body, face) = picker.face(pick)?;
                let b = picker.state.bodies.get(body).ok_or_else(|| DocError::Invalid("the body picked no longer exists".into()))?;
                if !matches!(face_surface(&b.body, face), Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. })) {
                    return Err(DocError::Invalid(format!(
                        "{} of `{}` has no axis: give a cylinder or cone face",
                        crate::face_numbers::face(face),
                        b.name
                    )));
                }
                let name = picker.face_name(b, face, pick);
                let name = name.ok_or_else(|| DocError::Invalid(format!("{} of `{}` has no name", crate::face_numbers::face(face), b.name)))?;
                Ok(ModelLine::Axis(ModelFace { body: b.name.clone(), origin_feature: b.feature, name, path: path.clone() }))
            }
        }
    }

    /// The point `pick` names, as [`Document::edge_reference`] names an edge: a corner by the edges
    /// that meet there, a centre by its circle or arc, a midpoint by its straight edge, or the
    /// virtual sharp where two lines meet. A point must be the end of 2 to [`MAX_VERTEX_EDGES`]
    /// edges of one body, or the end of one open edge that no other edge reaches (and not its other
    /// end too), edges given must meet at one point, a centre's edge must be a circle or an arc, and
    /// a midpoint's one whole straight edge. Every placed body counts.
    /// A view that hides one of them uses [`Document::corner_reference_drawn`].
    pub fn corner_reference(&self, model: &Model, pick: &CornerPick, path: &[u64]) -> Result<ModelPoint> {
        self.corner_reference_drawn(model, pick, path, |_| true)
    }

    /// As [`Document::corner_reference`], except a point is taken from the bodies `drawn` keeps
    /// when any body meeting there is one of them. A body the view hides then doesn't make a
    /// shared corner ambiguous (#25952). When none of the bodies there are drawn, they all stay,
    /// so a corner only a hidden body has is still named and the view can say it doesn't draw
    /// that part. Edges, a centre and an intersection are named as they are given: the caller
    /// already chose each body.
    pub fn corner_reference_drawn(&self, model: &Model, pick: &CornerPick, path: &[u64], drawn: impl Fn(&str) -> bool) -> Result<ModelPoint> {
        self.corner_reference_on(model, pick, path, None, drawn)
    }

    /// As [`Document::corner_reference_drawn`], for a point picked on `view`. On a section view,
    /// or a detail of one, a point that is no corner of the model may be where an edge crosses the
    /// section's cutting plane: a corner the section draws, saved as that crossing
    /// ([`ModelPoint::Crossing`]).
    pub fn corner_reference_on(
        &self,
        model: &Model,
        pick: &CornerPick,
        path: &[u64],
        view: Option<&ResolvedView>,
        drawn: impl Fn(&str) -> bool,
    ) -> Result<ModelPoint> {
        if let CornerPick::Intersection { a, b } = pick {
            let line_a = self.line_reference(model, a)?;
            let line_b = self.line_reference(model, b)?;
            require(line_a != line_b, || "an intersection needs two distinct lines".into())?;
            let mut lookup = Lookup::new(self, model);
            if let (Ok((la, tol_a, _)), Ok((lb, tol_b, _))) = (lookup.model_line(&line_a, None), lookup.model_line(&line_b, None))
                && let Err(why) = line_intersection::intersect(la, lb, None, tol_a.max(tol_b))
                && why.reason.contains("parallel")
            {
                return Err(DocError::Invalid(why.reason.into()));
            }
            return Ok(ModelPoint::intersection(line_a, line_b));
        }
        let mut picker = Picker::new(self, model, path);
        let (body, edges) = match pick {
            CornerPick::Point(p) => {
                let found = picker.corners_at(*p, &drawn);
                // Corners only bodies the view leaves out have, one or several: on a section,
                // where the cut crosses an edge the view draws at the same point is the corner it
                // shows. Otherwise the corner, a hidden one included, as without the cut.
                let hidden = found.first().is_some_and(|(i, _)| !picker.state.bodies.get(*i).is_some_and(|b| drawn(&b.name)));
                if hidden
                    && let Some(Ok(plane)) = view.and_then(section_plane)
                    && let Ok(Some(crossing)) = self.crossing_at(model, &mut picker, *p, path, plane, &drawn)
                    && matches!(&crossing, ModelPoint::Crossing(c) if drawn(&c.crossing.edge.body))
                {
                    return Ok(crossing);
                }
                match picker.corner_among(*p, found)? {
                    Some((body, edges)) => (body, edges.into_iter().map(|e| (e, Some(*p))).collect()),
                    // No corner of the model: on a section, where an edge crosses its cut.
                    None => {
                        let no_corner = format!("no corner at {}", at(&EdgePick::Point(*p)));
                        let Some(section) = view.and_then(section_plane) else { return Err(DocError::Invalid(no_corner)) };
                        let plane = section.map_err(|cause| DocError::Invalid(format!("{no_corner}: {cause}")))?;
                        return self.crossing_at(model, &mut picker, *p, path, plane, &drawn)?.ok_or(DocError::Invalid(no_corner));
                    }
                }
            }
            CornerPick::Edges(picks) => {
                // One past the most a corner names, so the record's rule refuses the rest.
                let picked = picks.iter().take(MAX_VERTEX_EDGES + 1).map(|e| picker.edge(e)).collect::<Result<Vec<_>>>()?;
                let body = picked.first().map_or(0, |(b, _)| *b);
                require(picked.iter().all(|(b, _)| *b == body), || "a corner's edges are on one body".into())?;
                let edges: Vec<usize> = picked.iter().map(|(_, e)| *e).collect();
                // One edge names the end of it no other edge reaches, checked below.
                if edges.len() != 1 {
                    picker.meeting(body, &edges)?;
                }
                (body, edges.into_iter().zip(picks.iter().map(EdgePick::point)).collect())
            }
            CornerPick::Centre(pick) => {
                let (body, edge) = picker.edge(pick)?;
                if let Err(refused) = picker.round(body, edge) {
                    // Not a circle in the model, but the view may draw it as one, as `radial` reads
                    // it: where a cross hole meets a cylinder, seen along the hole (#35510).
                    if !view.is_some_and(|view| self.round_in_view(model, &picker, body, edge, path, &view.basis)) {
                        return Err(refused);
                    }
                }
                (body, vec![(edge, pick.point())])
            }
            // Its edge is checked below, as the midpoint will be read.
            CornerPick::Midpoint(pick) => {
                let (body, edge) = picker.edge(pick)?;
                (body, vec![(edge, pick.point())])
            }
            CornerPick::SlotCentre(pick) => {
                let (body, edge) = picker.edge(pick)?;
                let other = picker.state.bodies.get(body).and_then(|b| slot_of(b, edge)).map(|(other, _)| other);
                let other = other.ok_or_else(|| {
                    DocError::Invalid(format!("edge {edge} isn't a round end of a slot: two equal arcs joined by two straight edges on one face"))
                })?;
                (body, vec![(edge, pick.point()), (other, None)])
            }
            CornerPick::Intersection { .. } => return Err(DocError::Invalid("unexpected intersection pick".into())),
            CornerPick::Extreme { .. } => return Err(DocError::Invalid(EXTREME_NEEDS_DIRECTION.into())),
        };
        let centre = matches!(pick, CornerPick::Centre(_));
        let midpoint = matches!(pick, CornerPick::Midpoint(_));
        let (body, origin_feature, edges) = picker.names(body, &edges)?;
        // A corner of one edge is the end of it no other edge reaches (#30320), saved as such.
        let alone = !centre && !midpoint && edges.len() == 1;
        let end_of_first = match pick {
            CornerPick::Midpoint(_) => Some(EdgeEnd::Midpoint),
            CornerPick::SlotCentre(_) => Some(EdgeEnd::SlotCentre),
            _ => alone.then_some(EdgeEnd::Alone),
        };
        let point = BodyPoint { body, origin_feature, edges, centre, end_of_first, extreme: None, extreme_along: None, path: path.to_vec() };
        // A midpoint is found as it will be read: the middle of one whole straight edge.
        if midpoint && let Err(status) = Lookup::new(self, model).corner(&point) {
            let why = match status {
                Status::Lost(why, _) | Status::Unmeasurable(why) | Status::Failed(why) => why,
                _ => "its edge isn't found as one edge".to_string(),
            };
            return Err(DocError::Invalid(format!("a midpoint is the middle of one straight edge: {why}")));
        }
        // It must find one point, and a point picked must be that one.
        if alone {
            let found = Lookup::new(self, model).corner(&point);
            let why = match (&found, pick) {
                (Err(Status::Lost(why, _)), _) => Some(why.clone()),
                (Err(_), _) => Some("its end isn't found".to_string()),
                (Ok((q, _)), CornerPick::Point(p)) if q.dist(*p) > point_tolerance(*p) => {
                    Some(format!("its lone end isn't {}", at(&EdgePick::Point(*p))))
                }
                _ => None,
            };
            if let Some(why) = why {
                return Err(DocError::Invalid(format!("one edge names a corner only where it ends and no other edge does: {why}")));
            }
        }
        Ok(ModelPoint::Body(match pick {
            CornerPick::Point(at) => self.which_end(model, point, *at),
            _ => point,
        }))
    }

    /// As [`Document::corner_reference_on`], for a dimension measured along the unit direction
    /// `along` in the design's frame (`None` for one measured aligned). A point picked where no
    /// corner is can be the outermost point of a circle or an arc along that direction, or
    /// against it: it is saved as that edge with `extreme` (#28247), never as the point. A corner
    /// at the point comes first, and otherwise the corner's refusal stands. A section's view, or a
    /// detail of one, names where its cut crosses an edge instead, so it finds no outermost point.
    /// A pick that names the edge and the side ([`CornerPick::Extreme`]) is that edge's outermost
    /// point, whatever else is there.
    pub fn corner_reference_along(
        &self,
        model: &Model,
        pick: &CornerPick,
        path: &[u64],
        view: Option<&ResolvedView>,
        drawn: impl Fn(&str) -> bool,
        along: Option<Vec3>,
    ) -> Result<ModelPoint> {
        if let CornerPick::Extreme { edge, side } = pick {
            require(view.is_none_or(|v| v.cut.is_none()), || {
                "a section view, or a detail of one, takes no outermost point: pick it on another view".into()
            })?;
            let along = along.ok_or_else(|| DocError::Invalid(EXTREME_NEEDS_DIRECTION.into()))?;
            let point = self.extreme_of(model, edge, path, along, *side)?;
            // It is found as it will be read, so an arc that stops short of that side is refused.
            if let Err(status) = Lookup::new(self, model).extreme(&point, *side, Some(along)) {
                return Err(DocError::Invalid(match status {
                    Status::Lost(why, _) | Status::Unmeasurable(why) | Status::Failed(why) => why,
                    _ => "its edge isn't found as one circle or arc".into(),
                }));
            }
            return Ok(ModelPoint::Body(point));
        }
        match (self.corner_reference_on(model, pick, path, view, &drawn), pick, along) {
            (Err(why), CornerPick::Point(at), Some(along)) if view.is_none_or(|v| v.cut.is_none()) => {
                self.extreme_at(model, *at, path, &drawn, along)?.ok_or(why)
            }
            (found, _, _) => found,
        }
    }

    /// The outermost point of the one circle or arc edge `at` lies on, least far or farthest along
    /// `along`, when `at` is that point: as a dimension saves it. Edges of bodies `drawn` turns
    /// away are set aside when an edge of a drawn body is there too, as a corner's are (#25952).
    /// Another edge as near to `at`, such as a cylinder's seam where its rim starts, is passed over
    /// unless its own outermost point is there too (#36399).
    fn extreme_at(&self, model: &Model, at: Vec3, path: &[u64], drawn: impl Fn(&str) -> bool, along: Vec3) -> Result<Option<ModelPoint>> {
        let mut picker = Picker::new(self, model, path);
        let near = picker.edges_drawn(&EdgePick::Point(at), drawn)?;
        let mut lookup = Lookup::new(self, model);
        let mut outermost = near.into_iter().filter_map(|(body, edge)| {
            let (body, origin_feature, edges) = picker.names(body, &[(edge, Some(at))]).ok()?;
            [Extreme::Low, Extreme::High].into_iter().find_map(|side| {
                let point = BodyPoint {
                    body: body.clone(),
                    origin_feature,
                    edges: edges.clone(),
                    centre: false,
                    end_of_first: None,
                    extreme: Some(side),
                    extreme_along: Some([along.x, along.y, along.z]),
                    path: path.to_vec(),
                };
                let found = lookup.extreme(&point, side, Some(along));
                found.is_ok_and(|(q, _)| q.dist(at) <= point_tolerance(at)).then_some(ModelPoint::Body(point))
            })
        });
        let one = outermost.next();
        Ok(one.filter(|_| outermost.next().is_none()))
    }

    /// Where an edge crosses the cutting plane `plane` at `p`, saved as that crossing: `None` when
    /// no edge crosses it there. Every edge of the bodies placed here is crossed with the plane by
    /// the kernel, from its exact curve, and one must cross at `p` itself. As for a corner
    /// ([`Picker::corners_at`]), bodies `drawn` turns away are set aside when a body the view
    /// draws crosses there too.
    fn crossing_at(
        &self,
        model: &Model,
        picker: &mut Picker,
        p: Vec3,
        path: &[u64],
        plane: Plane,
        drawn: &dyn Fn(&str) -> bool,
    ) -> Result<Option<ModelPoint>> {
        let tol = point_tolerance(p);
        let state = Arc::clone(&picker.state);
        let mut hits: Vec<(usize, usize)> = Vec::new();
        for (i, b) in state.bodies.iter().enumerate() {
            if picker.placed(i).is_none() {
                continue;
            }
            let Ok(frame) = self.body_frame_at(b, path) else { continue };
            for e in 0..b.body.edge_count() {
                if edge_plane_crossings(b, &frame, e, &plane).is_ok_and(|qs| qs.iter().any(|q| q.dist(p) <= tol)) {
                    hits.push((i, e));
                }
            }
        }
        let shown: Vec<(usize, usize)> = hits.iter().filter(|(i, _)| state.bodies.get(*i).is_some_and(|b| drawn(&b.name))).copied().collect();
        if !shown.is_empty() {
            hits = shown;
        }
        let (body, e) = match hits.as_slice() {
            [] => return Ok(None),
            [one] => *one,
            several => {
                return Err(DocError::Invalid(format!("{} is where {} edges cross the section's cut", at(&EdgePick::Point(p)), several.len())));
            }
        };
        let (name, origin_feature, mut names) = picker.names(body, &[(e, Some(p))])?;
        let edge = ModelEdge { body: name, origin_feature, name: names.remove(0), path: path.to_vec() };
        // It must be found again from its name, as the dimension will read it.
        let point = EdgeCrossing { edge, near: p };
        match Lookup::new(self, model).crossing(&point, Some(&Ok(plane))) {
            Ok((q, _)) if q.dist(p) <= tol => Ok(Some(ModelPoint::Crossing(CrossingPoint { crossing: point }))),
            _ => Err(DocError::Invalid(format!(
                "{} is where an edge crosses the section's cut, but its name doesn't find it again",
                at(&EdgePick::Point(p))
            ))),
        }
    }

    /// `point` as it names the corner at `at` (in the design's frame) when its two edges meet at
    /// more than one end: with the end of its first edge that is `at`. Unchanged when it finds one
    /// corner already, or when neither end of its first edge is `at`.
    fn which_end(&self, model: &Model, point: BodyPoint, at: Vec3) -> BodyPoint {
        let mut lookup = Lookup::new(self, model);
        if point.edges.len() != 2 || !matches!(lookup.corner(&point), Err(Status::Ambiguous(_))) {
            return point;
        }
        [EdgeEnd::Start, EdgeEnd::End]
            .into_iter()
            .map(|end| BodyPoint { end_of_first: Some(end), ..point.clone() })
            .find(|p| lookup.corner(p).is_ok_and(|(q, _)| q.dist(at) <= point_tolerance(at)))
            .unwrap_or(point)
    }

    /// Keeps what each dimension last read, by drawing and dimension id, in its record, as a
    /// design's file does. A dimension no longer there is passed over, and so is a value its record
    /// would refuse (a model can read past what a drawing saves), so the file still opens. A drawing
    /// with no new value stays shared.
    pub fn keep_last_good(&mut self, values: &BTreeMap<(u64, u64), f64>) {
        for drawing in &mut self.drawings {
            let id = drawing.id;
            for (&(_, dimension), &value) in values.range((id, 0)..=(id, u64::MAX)) {
                let Some(at) = drawing.dimension_index(dimension) else { continue };
                let new = is_last_good(value) && drawing.dimensions.get(at).is_some_and(|d| d.last_good != Some(value));
                if new && let Some(record) = Arc::make_mut(drawing).dimensions.get_mut(at) {
                    Arc::make_mut(record).last_good = Some(value);
                }
            }
        }
    }

    /// The radius of the circle or arc `edge` names, on `model` (this design's), as the view through
    /// `basis` sees it face on, and whether it was found exactly.
    pub fn radius_on_view(&self, model: &Model, edge: &ModelEdge, basis: &Plane) -> std::result::Result<(f64, bool), Status> {
        let (radius, _, exact) = Lookup::new(self, model).whole_arc(edge, basis)?;
        Ok((radius, exact))
    }

    /// The units `drawing` (one of this design's drawings) shows its numbers in.
    pub fn drawing_units<'a>(&'a self, drawing: &'a Drawing) -> &'a str {
        match &drawing.units {
            Units::Fixed { unit } => unit.as_str(),
            Units::FollowModel => self.units.as_str(),
        }
    }

    /// What the model's own dimension `of` says beside its value, as the design has it now: `None`
    /// when the design no longer has it. A feature's parameter says nothing yet.
    pub fn annotated(&self, of: &ModelDimension) -> Option<Annotated> {
        match of {
            ModelDimension::Sketch { sketch, constraint } => {
                let dimension = self.sketch(*sketch).ok()?.constraints.iter().find(|c| c.id == *constraint)?;
                Some(Annotated { tolerance: dimension.tolerance.clone(), role: dimension.role })
            }
            ModelDimension::Feature { feature, .. } => self.feature(*feature).map(|_| Annotated::default()),
        }
    }

    /// The dimensions `wanted` of `drawing` (one of this design's drawings) as `model` (this
    /// design's) has them now: what each measures found again by name, measured on its view, and
    /// the text it shows. A body is looked up and its edge names worked out once for the call,
    /// however many dimensions name it; a body none names isn't touched. `Err` only for an id the
    /// drawing doesn't have, or a damaged record.
    pub fn resolve_dimensions(&self, model: &Model, drawing: &Drawing, wanted: &[u64]) -> Result<Vec<Resolved>> {
        let units = self.drawing_units(drawing);
        let number = drawing.dimension_number_format(units);
        let mut lookup = Lookup::new(self, model);
        wanted
            .iter()
            .map(|id| {
                let d = drawing.dimension(*id).ok_or_else(|| DocError::Unknown(format!("dimension {}", ids::encode(*id))))?;
                let view = drawing.resolve_view(d.view)?;
                Ok(lookup.resolve(drawing, d, &view, units, d.length_format.unwrap_or(drawing.length_format), number))
            })
            .collect()
    }
}

/// One call's lookups: the model's bodies, and the edge names of each body named, worked out once.
/// Balloons find their edges through it too ([`super::balloon`]).
pub(super) struct Lookup<'a> {
    doc: &'a Document,
    model: &'a Model,
    state: Arc<ModelState>,
    /// Each named body's edge names, by its index in `state`.
    named: BTreeMap<usize, BodyEdges>,
    /// Each body a cylinder or a sphere dimension names: the curved surface each face lies on, in
    /// the body's own frame, by face.
    curved: BTreeMap<usize, Vec<Option<Curved>>>,
    /// Each body a lost reference names: its leads, read on its first miss.
    leads: BTreeMap<usize, Leads>,
    /// Each sheet metal body a flat pattern dimension names: its flat's places, by body name.
    flats: BTreeMap<String, std::result::Result<Arc<FlatFeatures>, Status>>,
}

/// The plane a section view cuts with, for the points where an edge crosses it, or why the view
/// gives none ([`section_plane`]).
pub(super) type SectionPlane = std::result::Result<Plane, String>;

/// Where body `b`'s edge `index`, placed by `frame`, crosses `plane` (both in the design's frame),
/// from the edge's exact curve, by the kernel: none for an edge the kernel holds no exact curve of.
fn edge_plane_crossings(b: &ModelBody, frame: &Mat, index: usize, plane: &Plane) -> std::result::Result<Vec<Vec3>, String> {
    let Some(exact) = b.body.edge_exact(index) else { return Ok(Vec::new()) };
    let local = mat_inverse(frame).and_then(|back| map_plane(&back, plane)).ok_or("its body isn't placed")?;
    // The interval is in the parameter of the form the kernel holds the edge as, when it has one.
    let curve = exact.form.as_ref().unwrap_or(&exact.curve);
    let hits = solidcraft_kernel::curves::piece_plane_crossings(&[(curve, exact.interval)], &local).map_err(|e| e.to_string())?;
    Ok(hits.into_iter().map(|q| apply_point(frame, local.to_world(q))).collect())
}

/// The one plane a section view (or a detail of one) cuts with, for the points where an edge
/// crosses it: none for a view that isn't a section, and why not for a section that cuts with
/// more than one plane, where a crossing would also have to lie on the part of the plane it keeps.
pub(super) fn section_plane(view: &ResolvedView) -> Option<SectionPlane> {
    use super::cutting_line::SectionKind;
    let cut = view.cut.as_ref()?;
    // As the command names each kind.
    let kind = match cut.line.kind() {
        SectionKind::Full => None,
        SectionKind::Half => Some("half"),
        SectionKind::Offset => Some("offset"),
        SectionKind::Aligned => Some("aligned"),
    };
    if let Some(kind) = kind {
        return Some(Err(format!("a {kind} section cuts with more than one plane: only a full section's cut gives where an edge crosses it")));
    }
    Some(match cut.line.planes(&cut.parent) {
        Ok(planes) => planes.first().copied().ok_or_else(|| "the section's cutting line has no plane".to_string()),
        Err(why) => Err(why.to_string()),
    })
}

/// A curved surface a face lies on, in its body's own frame: the kinds a dimension reads by a face
/// ([`curved_of`]).
#[derive(Clone, Copy, Debug)]
enum Curved {
    /// Its axis a unit vector.
    Cylinder(Cylinder),
    Sphere(Sphere),
    /// Its axis a unit vector, from the apex into the cone.
    Cone(Cone),
    /// Its axis a unit vector.
    Torus(Torus),
}

impl Curved {
    /// Whether `self` and `other` are one surface, to `tol`: the kernel's own condition for faces on
    /// a common one. The kernel has none for a cone, so a cone takes the cylinder's margins
    /// ([`same_cylinder`]): `tol` for its apex and [`SAME_WAY`] for its axis's way and its
    /// half-angle. Its axis keeps its sense, as a double cone's two halves are two surfaces.
    fn same(&self, other: &Curved, tol: f64) -> bool {
        match (self, other) {
            (Curved::Cylinder(a), Curved::Cylinder(b)) => same_cylinder(a, b, tol),
            (Curved::Sphere(a), Curved::Sphere(b)) => a.center.dist(b.center) < tol && (a.radius - b.radius).abs() < tol,
            (Curved::Cone(a), Curved::Cone(b)) => {
                a.apex.dist(b.apex) < tol && a.axis.dot(b.axis) > SAME_WAY && (a.half_angle - b.half_angle).det_cos() > SAME_WAY
            }
            // A torus is the same turned over, so its axis reads either way.
            (Curved::Torus(a), Curved::Torus(b)) => {
                cad_geom::torus_view::same_torus((a.center, a.axis, a.major, a.minor), (b.center, b.axis, b.major, b.minor), tol, SAME_WAY)
            }
            _ => false,
        }
    }
}

/// The faces of a body that lie on the surface a face lies on, as the model has it now
/// ([`Lookup::on_surface`]).
struct OnSurface {
    /// The body's index, and the frame its geometry is in.
    body: usize,
    frame: Mat,
    /// Every face of the body on the surface.
    faces: Vec<usize>,
    /// The kernel's tolerance for faces on one surface of the body.
    tol: f64,
    exact: bool,
}

/// The surface a face lies on, as a dimension reads its outline in a view: a cylinder's Ø, a cone's
/// included angle, a sphere's SØ or SR, or none of them ([`Document::face_round`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundFace {
    Cylinder,
    Cone,
    Sphere,
    /// A torus: the round of a round part's edge, whose tube radius reads on a view square to its axis.
    Torus,
    /// Any other surface: a spline, a flat face. No dimension reads a size off its outline.
    Other,
}

/// What a face or an edge is made of on the exact model ([`Document::reference_shape`]), with the
/// direction it has in the design's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReferenceShape {
    /// A flat face, with its normal; a spline surface the kernel finds flat is one.
    FlatFace(Vec3),
    /// A cylinder's face, whole or part, with its axis.
    CylinderFace(Vec3),
    /// A cone's face, with its axis.
    ConeFace(Vec3),
    SphereFace,
    /// A torus's face, with its axis.
    TorusFace(Vec3),
    /// A face held as a spline surface that isn't flat. It can still be a cylinder's or a cone's
    /// exact spline form.
    FreeformFace,
    /// A straight edge, with the way it runs.
    StraightEdge(Vec3),
    /// A circle, or an arc of one, with its axis.
    RoundEdge(Vec3),
    /// Another surface or curve, or one the kernel gives no kind of.
    Unknown,
}

/// Which face or edge of which body a reference finds ([`Document::reference_shape`]): two
/// references that find the same one are equal, whatever names they were saved with.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReferencePart {
    body: usize,
    path: Vec<u64>,
    edge: bool,
    index: usize,
}

impl ReferencePart {
    /// Its index among its body's edges, or faces.
    pub fn index(&self) -> usize {
        self.index
    }

    /// The occurrences its body is placed through: none for the placement its component has first.
    pub fn path(&self) -> &[u64] {
        &self.path
    }
}

/// Points of an edge on its own curve ([`Document::exact_edge_points`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgePoints {
    /// Its two vertices, one point twice for a closed edge; `None` without them.
    pub ends: Option<[Vec3; 2]>,
    /// The point halfway along its parameter; `None` where its curve doesn't evaluate.
    pub middle: Option<Vec3>,
}

/// A cylinder as a view shows it ([`Document::seen_cylinder`]), in the design's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeenCylinder {
    pub cylinder: Cylinder,
    /// The way from the axis to one of its two silhouettes on the view, a unit vector square to the
    /// axis and to the view's normal; the other silhouette is the opposite way.
    pub way: Vec3,
    /// Whether the silhouette `way`, then the one opposite, lies on the body's faces on the cylinder.
    pub on: [bool; 2],
}

/// A flat face as the model has it now ([`Document::flat_face`]), in the design's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatFace {
    /// The middle (centroid) of its area, a point of its plane.
    pub middle: Vec3,
    /// Its unit normal, out of the material.
    pub normal: Vec3,
    /// Its name was found by exact history. Otherwise it may be another face: one named from
    /// geometry, or the piece that is left of a split face when the one named is gone.
    pub exact: bool,
    /// Which face it is: its body, the occurrences that place it, and its index.
    pub(crate) part: (usize, Vec<u64>, usize),
    /// Its plane in the body's own frame, and where that frame is in the design's.
    pub(crate) own: (Plane, Mat),
}

impl FlatFace {
    /// Whether `other` is the same face of the same placed body, whatever names found the two.
    pub fn is(&self, other: &FlatFace) -> bool {
        self.part == other.part
    }
}

/// The cylinder a face lies on as the model has it now ([`Lookup::on_cylinder`]).
struct OnCylinder {
    /// In the design's frame, its axis a unit vector.
    cylinder: Cylinder,
    /// The same surface in the body's frame, before the occurrence translation is applied.
    local_cylinder: Cylinder,
    /// The body's index and the frame its geometry is in.
    body: usize,
    frame: Mat,
    /// Every face of the body on the cylinder.
    faces: Vec<usize>,
    /// The kernel's tolerance for faces on one cylinder of the body.
    tol: f64,
    exact: bool,
}

impl OnCylinder {
    /// Whether the silhouette `way` from the axis reaches the trimmed faces.
    fn covers(&self, b: &ModelBody, way: Vec3) -> solidcraft_kernel::Result<bool> {
        let Cylinder { origin, axis, radius } = self.local_cylinder;
        let local = mat_inverse(&self.frame).ok_or_else(|| solidcraft_kernel::KernelError::Invalid("its occurrence flattens it".into()))?;
        let radial = apply_vector(&local, way);
        let [through, normal] = cad_geom::cylinder::generator(origin.into(), axis.into(), radius, radial.into()).map(Vec3::from);
        b.body.cylinder_generator_meets_faces(&self.faces, through, axis, normal, self.tol)
    }

    fn sees(&self, b: &ModelBody, way: Vec3) -> std::result::Result<bool, Status> {
        self.covers(b, way).map_err(|e| Status::Unmeasurable(e.to_string()))
    }

    /// The full span of the trimmed faces along the cylinder axis, for the extension lines.
    fn axial_span(&self, b: &ModelBody) -> std::result::Result<[f64; 2], Status> {
        let Cylinder { origin, axis, .. } = self.local_cylinder;
        let ends = b
            .body
            .face_boundary_ends(&self.faces, axis)
            .map_err(|e| Status::Unmeasurable(e.to_string()))?
            .ok_or_else(|| Status::Unmeasurable("the cylinder's faces have no boundary curves".into()))?;
        Ok(ends.map(|p| solidcraft_kernel::affine::distance_along(origin.into(), axis.into(), p.into())))
    }

    /// Put the extension points at the full axial span, on this side of the cylinder.
    fn ends(&self, way: Vec3, span: [f64; 2]) -> [Vec3; 2] {
        let Cylinder { origin, axis, radius } = self.cylinder;
        span.map(|at| origin + axis * at + way * radius)
    }
}

/// A flat face as the model has it now ([`Lookup::on_plane`]), in the design's frame: a point on it,
/// and its normal. Its boundary is read on the body.
struct OnPlane {
    origin: Vec3,
    normal: Vec3,
    body: usize,
    frame: Mat,
    faces: Vec<usize>,
    exact: bool,
}

impl OnPlane {
    /// The face's two ends as the view through `basis` sees it, edge-on: a line on paper.
    fn ends(&self, b: &ModelBody, basis: &Plane) -> std::result::Result<Option<[Vec3; 2]>, Status> {
        let across = basis.normal().cross(self.normal);
        let across = solidcraft_kernel::affine::directed_unit(across.into())
            .map(Vec3::from)
            .ok_or_else(|| Status::Unmeasurable("a face isn't edge-on in this view".into()))?;
        let local = mat_inverse(&self.frame).ok_or_else(|| Status::lost("its occurrence flattens it"))?;
        b.body
            .face_boundary_ends(&self.faces, apply_vector(&local, across))
            .map(|ends| ends.map(|ends| ends.map(|p| apply_point(&self.frame, p))))
            .map_err(|e| Status::Unmeasurable(e.to_string()))
    }
}

/// The tangent point of a sphere in the unit direction `way` of the view. It must lie on
/// one of the trimmed faces on the sphere. The occurrence frame is rigid.
fn sphere_tangent(b: &ModelBody, frame: &Mat, sphere: Sphere, faces: &[usize], way: Vec3, tol: f64) -> Option<Vec3> {
    let local_way = apply_vector(&mat_inverse(frame)?, way);
    let local_way = Vec3::from(solidcraft_kernel::affine::directed_unit(local_way.into())?);
    let point = sphere.center + local_way * sphere.radius;
    faces.iter().any(|&f| b.body.point_lies_on_face(f, point, tol).is_ok_and(|p| p.is_some())).then(|| apply_point(frame, point))
}

/// The point where the faces `faces` of `b` on torus `torus` (placed by `frame`, which is rigid)
/// reach farthest along the unit `way` of the design's frame, at a tangent square to it
/// ([`cad_geom::torus_view::tangents_along`]): the farthest of the torus's four such tangents that
/// lies on one of them. None when none does. `way` must be square to the torus's axis.
fn torus_tangent(b: &ModelBody, frame: &Mat, torus: Torus, faces: &[usize], way: Vec3, tol: f64) -> std::result::Result<Option<Vec3>, Status> {
    let local_way = apply_vector(&mat_inverse(frame).ok_or_else(|| Status::lost("its occurrence flattens it"))?, way);
    let tangents =
        cad_geom::torus_view::tangents_along(torus.center, torus.axis, torus.major, torus.minor, local_way, 1e-6).map_err(|why| match why {
            cad_geom::torus_view::NoTubeCircle::Leans => {
                Status::Unmeasurable("a rounded edge of a round part is measured to only along a direction square to its axis".into())
            }
            cad_geom::torus_view::NoTubeCircle::NoDirection => Status::Unmeasurable("the rounded edge's axis has no direction".into()),
        })?;
    let on = |point: Vec3| faces.iter().any(|&f| b.body.point_lies_on_face(f, point, tol).is_ok_and(|p| p.is_some()));
    Ok(tangents.into_iter().map(|(_, point)| point).find(|&point| on(point)).map(|point| apply_point(frame, point)))
}

/// The furthest point on the outside cone `cone` (its `faces` on body `b`, placed by `frame`)
/// along the unit direction `way` of the design's frame, when the cone's axis is square to `way`:
/// the far end of the meridian in direction `way` that lies on `faces` (#34767).
fn cone_tangent(b: &ModelBody, frame: &Mat, cone: Cone, faces: &[usize], way: Vec3, tol: f64) -> std::result::Result<Option<Vec3>, Status> {
    let Some(to_body) = mat_inverse(frame) else { return Ok(None) };
    let local_way = apply_vector(&to_body, way);
    let Some((meridian, normal)) =
        cad_geom::affine::cone_meridian(cone.axis.into(), cone.half_angle, local_way.into(), solidcraft_feature_drawing::round_reach::SQUARE)
    else {
        return Ok(None);
    };
    let bounds = b.body.exact_bounds().map_err(|e| Status::Unmeasurable(e.to_string()))?;
    let Some(reach) = cad_geom::affine::bounds_reach(cone.apex.into(), bounds.min.into(), bounds.max.into()) else {
        return Ok(None);
    };
    let rim = rim(b, faces);
    let meridian = Vec3::from(meridian);
    let Some((_near, far)) = ray_span_on_faces(b, cone.apex, meridian, Vec3::from(normal), reach, faces, &rim, tol)? else {
        return Ok(None);
    };
    Ok(Some(apply_point(frame, cone.apex + meridian * far)))
}

/// A face a `faces` dimension measures to ([`Lookup::bound`]).
enum Bound {
    Flat(OnPlane),
    Round(OnCylinder),
    Sphere(OnSurface, Sphere),
    /// The outside of a torus, such as a turned barrel's curved side (#34092).
    Torus(OnSurface, Torus),
    Cone(OnSurface, Cone),
}

impl Bound {
    fn exact(&self) -> bool {
        match self {
            Bound::Flat(flat) => flat.exact,
            Bound::Round(round) => round.exact,
            Bound::Sphere(on, _) | Bound::Torus(on, _) | Bound::Cone(on, _) => on.exact,
        }
    }

    /// A reference point for choosing the opposite face's tangent: on a plane, on a cylinder's or
    /// cone's axis, or at a sphere's or torus's centre.
    fn origin(&self) -> Vec3 {
        match self {
            Bound::Flat(flat) => flat.origin,
            Bound::Round(round) => round.cylinder.origin,
            Bound::Sphere(on, sphere) => apply_point(&on.frame, sphere.center),
            Bound::Torus(on, torus) => apply_point(&on.frame, torus.center),
            Bound::Cone(on, cone) => apply_point(&on.frame, cone.apex),
        }
    }

    /// The plane this face bounds a dimension along the unit `along` with, from `other` (a point
    /// on it and its normal), and its ends on the view through `basis`. A round's tangent plane
    /// is square to `along` and its points must lie on the round. A sphere or torus with a
    /// tangent on both sides takes the one away from `other`; when `other` is level with its
    /// centre (the same face picked twice, for its widest size), `first` (the dimension's first
    /// face) takes the one back along `along` and the second the one ahead.
    fn side(
        &self,
        other: &Bound,
        along: Vec3,
        first: bool,
        face: &ModelFace,
        basis: &Plane,
        state: &ModelState,
    ) -> std::result::Result<((Vec3, Vec3), [Vec3; 2]), Status> {
        match self {
            Bound::Flat(flat) => {
                let b = state.bodies.get(flat.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
                let ends = flat.ends(b, basis)?.ok_or_else(|| Status::Unmeasurable(format!("face `{}` has no boundary curves", face.name)))?;
                Ok(((flat.origin, flat.normal), ends))
            }
            Bound::Round(on) => {
                let Cylinder { origin, axis, radius } = on.cylinder;
                let round = solidcraft_feature_drawing::round_reach::Round { origin, axis, radius };
                let (way, point) = round.tangent_away(along, other.origin(), on.tol).map_err(|e| Status::Unmeasurable(e.reason.to_string()))?;
                let b = state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
                if !on.sees(b, way)? {
                    return Err(Status::Unmeasurable(format!("face `{}`'s tangent square to the direction in this view isn't on it", face.name)));
                }
                Ok(((point, way), on.ends(way, on.axial_span(b)?)))
            }
            Bound::Sphere(on, sphere) => {
                let b = state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
                let tangent = |way| sphere_tangent(b, &on.frame, *sphere, &on.faces, way, on.tol).map(|point| (point, way));
                let side = self.away_from(other, along, first, on, tangent(-along), tangent(along)).ok_or_else(|| {
                    Status::Unmeasurable(format!("face `{}` has no unique spherical tangent square to the direction in this view", face.name))
                })?;
                Ok((side, [side.0; 2]))
            }
            Bound::Torus(on, torus) => {
                let b = state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
                let tangent = |way| torus_tangent(b, &on.frame, *torus, &on.faces, way, on.tol).map(|point| point.map(|point| (point, way)));
                let side = self
                    .away_from(other, along, first, on, tangent(-along)?, tangent(along)?)
                    .ok_or_else(|| Status::Unmeasurable(format!("face `{}` has no tangent square to the direction in this view on it", face.name)))?;
                Ok((side, [side.0; 2]))
            }
            Bound::Cone(on, cone) => {
                let b = state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
                let tangent = |way| cone_tangent(b, &on.frame, *cone, &on.faces, way, on.tol).map(|point| point.map(|point| (point, way)));
                let side = self.away_from(other, along, first, on, tangent(-along)?, tangent(along)?).ok_or_else(|| {
                    Status::Unmeasurable(format!("face `{}` has no unique conical extreme square to the direction in this view", face.name))
                })?;
                Ok((side, [side.0; 2]))
            }
        }
    }

    /// Of a round's tangents `low` (back along `along`) and `high` (ahead), the one this face
    /// bounds a dimension with from `other`: the one away from it, or the only one a trim leaves,
    /// even when `other` is level with the centre or lies between that centre and the surviving
    /// tangent. With both and `other` level with the centre, `first` takes `low`, the other `high`.
    fn away_from(
        &self,
        other: &Bound,
        along: Vec3,
        first: bool,
        on: &OnSurface,
        low: Option<(Vec3, Vec3)>,
        high: Option<(Vec3, Vec3)>,
    ) -> Option<(Vec3, Vec3)> {
        let gap = solidcraft_kernel::affine::distance_along(self.origin().into(), along.into(), other.origin().into());
        let same = gap.abs() <= on.tol && self.origin().dist(other.origin()) <= on.tol;
        match (low, high) {
            (Some(low), Some(_)) if gap > on.tol || (same && first) => Some(low),
            (Some(_), Some(high)) if gap < -on.tol || same => Some(high),
            (Some(side), None) | (None, Some(side)) => Some(side),
            _ => None,
        }
    }
}

/// What a dimension measures, found and measured: a chain's overall, and its members.
struct Found {
    measured: Measured,
    members: Vec<Measured>,
    points: Vec<Vec3>,
    reach: [Vec<[Vec3; 2]>; 2],
    exact: bool,
    /// What its number is, where the kind alone doesn't say: a sphere's SØ or SR.
    label: Option<LabelKind>,
}

impl Found {
    /// One measurement, no chain, whose kind says what its number is.
    fn new(measured: Measured, points: Vec<Vec3>, exact: bool) -> Found {
        Found { measured, members: Vec::new(), points, reach: [Vec::new(), Vec::new()], exact, label: None }
    }
}

/// A point resolved from a [`ModelPoint`], in the design's frame.
pub(super) struct ResolvedPoint {
    pub(super) at: Vec3,
    pub(super) exact: bool,
    /// True for a 3D corner, circle centre or coplanar line intersection; false when two skew
    /// lines only meet in the view's 2D projection.
    pub(super) in_3d: bool,
}

/// The edges a name finds on a body: their indices and polylines in the design's frame, whether
/// they are the one edge it names, whether exact history found it, and the body's index and the
/// frame it is placed in.
pub(super) struct Edges {
    pub(super) pieces: Vec<(usize, Vec<Vec3>)>,
    pub(super) whole: bool,
    pub(super) exact: bool,
    body: usize,
    frame: Mat,
}

/// One body's face names, read once for the leads a lost reference lists: the edge each blend face
/// rounds (without its `~k`), by face, and the feature that made each face.
struct Leads {
    body: String,
    blends: Vec<(usize, EdgeName)>,
    makers: Vec<Option<FeatureId>>,
}

impl Leads {
    fn new(body: &str, faces: &[String]) -> Leads {
        let mut leads = Leads { body: body.to_string(), blends: Vec::new(), makers: Vec::with_capacity(faces.len()) };
        for (f, name) in faces.iter().enumerate() {
            let parsed = FaceName::parse(name).ok();
            if let Some(FaceName { base: Base::Blend { rounds: Rounds::Edge(edge), .. }, .. }) = &parsed {
                leads.blends.push((f, untied(edge)));
            }
            leads.makers.push(parsed.as_ref().and_then(FaceName::feature));
        }
        leads
    }

    /// What lost edge `name` leads to, on a body whose edges separate `edge_faces`: the blend faces
    /// that round it (a piece of one too), then their edges, then the other faces the features
    /// that made it made; each in index order, at most [`MAX_CANDIDATES`].
    fn for_edge(&self, name: &str, edge_faces: &[Vec<u32>]) -> Vec<Candidate> {
        let lost = EdgeName::parse(name).ok().map(|e| untied(&e));
        let rounds: Vec<usize> = self.blends.iter().filter(|(_, e)| lost.as_ref() == Some(e)).map(|(f, _)| *f).collect();
        // Only a blend's own edges are leads: with no blend, the body's edges aren't walked.
        let walked = if rounds.is_empty() { &[][..] } else { edge_faces };
        let bounding = walked.iter().enumerate().filter(|(_, fs)| fs.iter().any(|f| rounds.contains(&(*f as usize))));
        let edges = bounding.map(|(e, _)| Candidate::Edge { body: self.body.clone(), index: e });
        let makers = edge_makers(name);
        let made = self.made_by(&makers).filter(|f| !rounds.contains(f)).map(|f| self.face(f));
        rounds.iter().map(|f| self.face(*f)).chain(edges).chain(made).take(MAX_CANDIDATES).collect()
    }

    /// What lost face `name` leads to: the faces the feature that made it made, in index order, at
    /// most [`MAX_CANDIDATES`].
    fn for_face(&self, name: &str) -> Vec<Candidate> {
        let makers: Vec<FeatureId> = face_maker(name).into_iter().collect();
        self.made_by(&makers).map(|f| self.face(f)).take(MAX_CANDIDATES).collect()
    }

    /// The faces one of `makers` made.
    fn made_by<'s>(&'s self, makers: &'s [FeatureId]) -> impl Iterator<Item = usize> + 's {
        self.makers.iter().enumerate().filter(move |(_, m)| m.is_some_and(|m| makers.contains(&m))).map(|(f, _)| f)
    }

    fn face(&self, f: usize) -> Candidate {
        Candidate::Face { body: self.body.clone(), index: f }
    }
}

/// `edge` without its `~k`: a blend names the edge it rounds as it was, whichever of several it was.
fn untied(edge: &EdgeName) -> EdgeName {
    EdgeName { faces: edge.faces.clone(), tie: None }
}

/// The points of the two vertices of edge `edge` of `b`, in the body's own place; `None` without them.
fn own_ends(b: &ModelBody, edge: usize) -> Option<[Vec3; 2]> {
    let vertex = |v: u32| usize::try_from(v).ok().and_then(|v| b.body.vertex_point(v));
    let [start, end] = b.body.topology().edge_vertices(edge)?.map(vertex);
    Some([start?, end?])
}

/// How a reference stands when what it names isn't found, by the features that made it: suppressed
/// or rolled back, failed, or else lost, and why.
pub(crate) fn gone(model: &Model, makers: &[FeatureId], lost: String) -> Status {
    let results = || model.results.iter().filter(|r| makers.iter().any(|m| m.0 == r.id));
    if results().any(|r| r.skipped) {
        return Status::Suppressed;
    }
    results().find_map(|r| r.error.clone()).map_or(Status::lost(lost), Status::Failed)
}

/// One end of a dimension between centres as the model has it now ([`Lookup::centre_end`]).
enum Ended {
    /// A point, whether it is the model's own (not met only on paper), and whether exact history
    /// found it.
    At { at: Vec3, in_3d: bool, exact: bool },
    /// A line through two points, and whether exact history found it.
    Along { line: [Vec3; 2], exact: bool },
}

impl Ended {
    fn exact(&self) -> bool {
        match self {
            Ended::At { exact, .. } | Ended::Along { exact, .. } => *exact,
        }
    }
}

/// A dimension's status while the centre annotation `named` `id` it names is deleted: lost, until
/// an undo brings it back.
fn no_longer(named: &str, id: u64) -> Status {
    Status::lost(format!("{named} `{}` no longer exists", ids::encode(id)))
}

/// Why a distance square to a line can't be read, as a dimension's status.
fn no_foot(why: NoFoot) -> Status {
    Status::Unmeasurable(
        match why {
            NoFoot::NotFinite => "the ends lie too far out to measure between",
            NoFoot::EndOn(_) => "a line is seen end on",
            NoFoot::NotParallel => "the lines aren't parallel: dimension the angle between them",
        }
        .into(),
    )
}

/// Finds what notes are linked to (#34414), one [`Lookup`] for all of a design's notes. Places on a
/// body are in the frame it was made in ([`Document::body_made_at`]); the points found are in the
/// design's.
pub(crate) struct NoteFinder<'a> {
    lookup: Lookup<'a>,
    /// The points of faces nearest notes, measured together ([`NoteFinder::measure_faces`]).
    near: BTreeMap<FaceProbe, Near>,
}

/// A body by its index, a face of it, and a point in the frame its geometry is in, by its bits.
type FaceProbe = (usize, usize, [u64; 3]);

/// How far the nearest point of a face is, and that point.
type Near = Option<(f64, Vec3)>;

fn face_probe(body: usize, face: usize, at: [f64; 3]) -> FaceProbe {
    (body, face, at.map(f64::to_bits))
}

impl<'a> NoteFinder<'a> {
    pub(crate) fn new(doc: &'a Document, model: &'a Model) -> NoteFinder<'a> {
        NoteFinder { lookup: Lookup::new(doc, model), near: BTreeMap::new() }
    }

    /// Measure all of `faces` with their notes' places on the body, one call for each body: the
    /// kernel makes its search ready once a call, which costs far more than a point does. A body
    /// whose call fails is left for [`NoteFinder::on_face`] to measure face by face.
    pub(crate) fn measure_faces<'n>(&mut self, faces: impl Iterator<Item = (&'n ModelFace, Vec3)>) {
        let state = Arc::clone(&self.lookup.state);
        let mut asked: BTreeMap<usize, Vec<(usize, [f64; 3])>> = BTreeMap::new();
        for (face, at) in faces {
            let on = |b: &&ModelBody| b.name == face.body && b.feature == face.origin_feature && !b.body.is_mesh();
            let Some((i, b)) = state.bodies.iter().enumerate().find(|(_, b)| on(b)) else { continue };
            let at = apply_point(&b.made_frame(), at);
            asked.entry(i).or_default().extend(faces_named(b, &face.name).0.into_iter().map(|f| (f, [at.x, at.y, at.z])));
        }
        for (i, pairs) in asked {
            let Some(Ok(found)) = state.bodies.get(i).map(|b| b.body.closest_on_faces(&pairs)) else { continue };
            let found = found.into_iter().map(|near| near.map(|near| (near.distance, Vec3::from(near.to))));
            self.near.extend(pairs.iter().map(|(face, at)| face_probe(i, *face, *at)).zip(found));
        }
    }

    /// The point `at` on the body, in the design's frame.
    fn placed(&self, body: &str, feature: u64, path: &[u64], at: Vec3) -> Option<Vec3> {
        let b = self.lookup.state.bodies.iter().find(|b| b.name == body && b.feature == feature)?;
        Some(apply_point(&self.lookup.doc.body_made_at(b, path).ok()?, at))
    }

    /// The point of `face` nearest `at`, and how the face stands. A face cut into separate faces
    /// takes the nearest piece, [`Status::Ambiguous`]; pieces still on one surface are that face, as
    /// a dimension reads them.
    pub(crate) fn on_face(&mut self, face: &ModelFace, at: Vec3) -> (Status, Option<Vec3>) {
        let (i, frame) = match self.lookup.body(&face.body, face.origin_feature, &face.path) {
            Ok(found) => found,
            Err(status) => return (status, None),
        };
        let state = Arc::clone(&self.lookup.state);
        let Some(b) = state.bodies.get(i) else { return (Status::lost("its body no longer exists"), None) };
        let (found, _) = faces_named(b, &face.name);
        if found.is_empty() {
            return (self.lookup.lost_face(i, &face.name), None);
        }
        let at = apply_point(&b.made_frame(), at);
        let pairs: Vec<(usize, [f64; 3])> = found.iter().map(|f| (*f, [at.x, at.y, at.z])).collect();
        let known: Option<Vec<Near>> = pairs.iter().map(|(face, at)| self.near.get(&face_probe(i, *face, *at)).copied()).collect();
        let near = match known.map_or_else(
            || b.body.closest_on_faces(&pairs).map(|near| near.into_iter().map(|n| n.map(|n| (n.distance, Vec3::from(n.to)))).collect()),
            Ok,
        ) {
            Ok(near) => near,
            Err(why) => return (Status::Unmeasurable(why.to_string()), None),
        };
        let nearest = near.into_iter().flatten().min_by(|a, b| a.0.total_cmp(&b.0));
        let status = if found.len() == 1 || self.lookup.on_one_surface(face) { Status::Ok } else { Status::Ambiguous(face_candidates(b, &found)) };
        (status, nearest.map(|(_, on)| apply_point(&frame, on)))
    }

    /// The point `along` `edge`, and how the edge stands. A split edge takes the point of its pieces
    /// nearest `last`, the note's last place on the body, [`Status::Ambiguous`].
    pub(crate) fn on_edge(&mut self, edge: &ModelEdge, along: f64, last: Vec3) -> (Status, Option<Vec3>) {
        let (status, at, _) = self.lookup.along(edge, Some(along));
        if !matches!(status, Status::Ambiguous(_)) {
            return (status, at);
        }
        let Some(last) = self.placed(&edge.body, edge.origin_feature, &edge.path, last) else { return (status, None) };
        let Ok(found) = self.lookup.edges(edge) else { return (status, None) };
        let on = |line: &Vec<Vec3>| cad_geom::polyline::polyline_point_at(line, cad_geom::polyline::polyline_fraction_at(line, last)?);
        let nearest = found.pieces.iter().filter_map(|(_, line)| on(line)).min_by(|a, b| a.dist(last).total_cmp(&b.dist(last)));
        (status, nearest)
    }

    /// The corner `point` names, and how it stands. When its edges meet at several points now, the
    /// one nearest `last`, the note's last place on the body, is taken, [`Status::Ambiguous`].
    pub(crate) fn on_corner(&mut self, point: &BodyPoint, last: Vec3) -> (Status, Option<Vec3>) {
        match self.lookup.corner(point) {
            Ok((at, _)) => (Status::Ok, Some(at)),
            Err(status) => {
                let corners = if let Status::Ambiguous(found) = &status { found.as_slice() } else { &[] };
                let points = corners.iter().filter_map(|c| if let Candidate::Corner(p) = c { Some(*p) } else { None });
                let nearest = self
                    .placed(&point.body, point.origin_feature, &point.path, last)
                    .and_then(|last| points.min_by(|a, b| a.dist(last).total_cmp(&b.dist(last))));
                (status, nearest)
            }
        }
    }

    /// The point `offset` on a body, a mesh body too.
    pub(crate) fn on_body(&self, body: &str, feature: u64, path: &[u64], offset: Vec3) -> (Status, Option<Vec3>) {
        if !self.lookup.state.bodies.iter().any(|b| b.name == body && b.feature == feature) {
            return (gone(self.lookup.model, &[FeatureId(feature)], format!("body `{body}` no longer exists")), None);
        }
        match self.placed(body, feature, path, offset) {
            Some(at) => (Status::Ok, Some(at)),
            None => (Status::lost("the occurrence its body is placed through no longer exists"), None),
        }
    }
}

/// How feature `id` stands on `model`: there, suppressed or rolled back, failed, or gone.
pub(crate) fn feature_status(doc: &Document, model: &Model, id: u64) -> Status {
    match doc.feature(id) {
        None => Status::lost(format!("feature {id} no longer exists")),
        Some(f) if f.suppressed => Status::Suppressed,
        Some(_) => match gone(model, &[FeatureId(id)], String::new()) {
            Status::Lost(..) => Status::Ok,
            status => status,
        },
    }
}

impl<'a> Lookup<'a> {
    /// Whether the pieces `face` was cut into all still lie on the one surface.
    fn on_one_surface(&mut self, face: &ModelFace) -> bool {
        match self.on_plane(face) {
            Err(Status::Unmeasurable(_)) => self.on_surface(face, "curved face", |c| Some(*c)).is_ok(),
            found => found.is_ok(),
        }
    }

    pub(super) fn new(doc: &'a Document, model: &'a Model) -> Lookup<'a> {
        Lookup { doc, model, state: model.state(), named: BTreeMap::new(), curved: BTreeMap::new(), leads: BTreeMap::new(), flats: BTreeMap::new() }
    }

    fn resolve(&mut self, drawing: &Drawing, d: &Dimension, view: &ResolvedView, units: &str, format: LengthFormat, rules: NumberFormat) -> Resolved {
        let alternate = d.second_unit(drawing);
        // A text that shows the measured number follows the model, as a plain dimension does: only
        // one that hides the number is typed over it.
        let hides_number = d.override_text.as_deref().is_some_and(|text| !text_shows_value(text));
        let (status, found) = match self.measure(drawing, d, view) {
            Ok(found) => (if hides_number { Status::Overridden } else { Status::Ok }, Some(found)),
            Err(status) => (status, None),
        };
        let measured = found.as_ref().map(|f| f.measured);
        let label = found.as_ref().and_then(|f| f.label.or_else(|| label_of(&d.kind)));
        let second = |mm: f64| alternate.and_then(|alternate| second_value(mm, units, alternate, &rules));
        let unit = unit_after(drawing, units, format);
        let length = |m: Measured| {
            let mut text = profiled_label(LabelKind::Length, m.value, units, d.decimals, format, rules) + &unit;
            if let Some(second) = second(m.value) {
                second.push_to(&mut text);
            }
            text
        };
        let origin = format!("0{unit}");
        let bare = measured.zip(label).map(|(m, kind)| profiled_label(kind, m.value, units, d.decimals, format, rules));
        let unit = if label == Some(LabelKind::Angle) { "" } else { unit.as_str() };
        let number = bare.as_ref().map(|bare| format!("{bare}{unit}"));
        let (members, points, reach, exact) = found.map_or_else(Default::default, |f| (f.members, f.points, f.reach, f.exact));
        let own = d.own();
        let (followed, unfollowed) = match self.followed(d, measured) {
            Ok(followed) => (followed, None),
            Err(why) => (None, Some(why)),
        };
        let shows = if own.is_plain() { followed.clone().unwrap_or_default() } else { own };
        let tolerance_number = drawing.tolerance_number_format();
        let (mut text, mut tolerance, mut warnings) =
            resolve_display(d, shows.tolerance.as_ref(), measured, label, bare.as_deref(), unit, units, format, tolerance_number);
        warnings.extend(unfollowed);
        if let (Some(theirs), Some(from)) = (&followed, &d.tolerance_from)
            && *theirs != shows
        {
            warnings.push(format!("it shows a tolerance or role of its own, not the one of {}", from.in_words(self.doc)));
        }
        // The second unit goes on a length the text shows: never an angle or a text that hides
        // the number. With a tolerance it shows the limits it allows, after or under the whole text.
        let mut second_line = None;
        if let (Some(m), Some(kind), Some(shown), Some(alternate)) = (measured, label, number.as_deref(), alternate)
            && kind != LabelKind::Angle
            && !hides_number
            && let Some(nominal) = second(m.value)
        {
            let second = match limits_shown_mm(d, shows.tolerance.as_ref(), m.value, units, format, &rules) {
                None => Some(nominal),
                Some((lower, upper)) => second_limits(lower, upper, units, alternate, &rules),
            };
            match (second, &mut tolerance) {
                (None, _) => warnings.push("the second unit's decimals can't show this tolerance inside the first unit's".into()),
                (Some(second), _) if shows.tolerance.is_none() => text = with_second_value(text, shown, d.override_text.as_deref(), &second),
                (Some(second), Some(ResolvedTolerance::Stacked { after, .. } | ResolvedTolerance::Limits { after, .. })) => {
                    // A stacked tolerance is laid out from its parts: the second value goes after
                    // them, or on a line of its own under them.
                    if second.place == AlternatePlacement::Brackets {
                        second.push_to(after);
                    } else {
                        let mut line = String::new();
                        second.push_to(&mut line);
                        second_line = Some(line.trim_start().to_owned());
                    }
                    text = text.map(|mut text| {
                        second.push_to(&mut text);
                        text
                    });
                }
                (Some(second), _) => {
                    text = text.map(|mut text| {
                        second.push_to(&mut text);
                        text
                    })
                }
            }
        }
        Resolved {
            status,
            text: text.map(|text| in_role(shows.role, text)),
            number,
            label,
            tolerance,
            shows,
            followed,
            second_line,
            warnings,
            members: members.into_iter().map(|m| Member { measured: m, text: length(m) }).collect(),
            origin,
            exact,
            points,
            reach,
            measured,
        }
    }

    /// What the sketch dimension `d` follows says beside its value ([`Dimension::tolerance_from`]),
    /// `None` when it says nothing or `d` follows none: read from the design's sketch, as it is
    /// now, and told beside the value as `d` reads it ([`DimensionTolerance::beside`]). A tolerance
    /// is only that dimension's, so it isn't shown, and why is said, when the sketch has lost the
    /// dimension or isn't in the model (suppressed), or `d`, reading `measured`, no longer reads its
    /// value (its diameter shown where the sketch has a radius) or measures what wasn't made from the
    /// sketch ([`measures_sketched`]).
    fn followed(&self, d: &Dimension, measured: Option<Measured>) -> std::result::Result<Option<Annotated>, String> {
        let Some(from @ ModelDimension::Sketch { sketch, constraint }) = &d.tolerance_from else { return Ok(None) };
        let says =
            self.doc.annotated(from).ok_or_else(|| format!("{}, whose tolerance it follows, is no longer in the design", from.in_words(self.doc)))?;
        if says.is_plain() {
            return Ok(None);
        }
        // The value as the model solved it: none where the sketch isn't in the model now.
        let solved = self.state.sketch(*sketch).and_then(|s| s.sketch.constraints.iter().find(|c| c.id == *constraint));
        let value = solved
            .and_then(|c| c.kind.value())
            .ok_or_else(|| format!("{} isn't in the model now, so that one's tolerance or role isn't shown", from.in_words(self.doc)))?;
        // The sheet reads a size without the sign a sketch may give it, and between two lines the
        // angle of the lines, which a sketch's may be half a turn more than.
        let expected = if d.kind.is_angle() { value.abs().rem_euclid(PI) } else { value.abs() };
        if measured.is_some_and(|m| (m.value - expected).abs() > FOLLOWS * expected.max(1.0)) {
            return Err(format!("it no longer reads the value of {}, so that one's tolerance or role isn't shown", from.in_words(self.doc)));
        }
        // Another feature's hole of the size, on the same axis, reads that value too.
        if measured.is_some() && !measures_sketched(self.doc, &d.kind, *sketch, constraint) {
            let from = from.in_words(self.doc);
            return Err(format!("it doesn't measure what {from} defines, so that one's tolerance or role isn't shown"));
        }
        Ok(Some(Annotated { tolerance: says.tolerance.map(|t| t.beside(value, expected)), role: says.role }))
    }

    /// `d` of `drawing` found and measured on `view`, a flat pattern view when it draws a body's flat, else the
    /// status that says why not.
    fn measure(&mut self, drawing: &Drawing, d: &Dimension, view: &ResolvedView) -> std::result::Result<Found, Status> {
        let basis = &view.basis;
        let flat = view.flat.as_ref().map(|of| of.body.as_str());
        let section = section_plane(view);
        let section = section.as_ref();
        let unmeasurable = |e: Invalid| Status::Unmeasurable(e.0.to_string());
        if let Some(body) = d.kind.flat_body()
            && flat != Some(body)
        {
            return Err(Status::Unmeasurable(format!("it measures the flat of `{body}`, and its view doesn't draw that flat")));
        }
        // A detail shows only its region of the parent's plane. Check the named points before scaling
        // them onto paper, on every read in case the region or model moved.
        let in_detail = |points: [Vec3; 2]| match view.detail {
            Some(region) if points.into_iter().any(|point| !region.contains(basis.to_local(point))) => Err(Status::Unmeasurable(
                "a linear dimension point lies outside the detail view. Enlarge the detail or dimension the parent view".into(),
            )),
            _ => Ok(()),
        };
        match &d.kind {
            DimensionKind::Linear { a, b, direction, reading } => {
                let (a_ref, b_ref) = (a, b);
                let along = along_view(basis, *direction);
                let a = self.point(a_ref, Some(basis), section, along)?;
                let b = self.point(b_ref, Some(basis), section, along)?;
                in_detail([a.at, b.at])?;
                if *reading == Reading::True && (!a.in_3d || !b.in_3d) {
                    return Err(Status::Unmeasurable(
                        "a true length needs 3D points: an intersection of skew lines, or the centre of an edge only this view reads as a circle, has a place only in this view's projection".into(),
                    ));
                }
                let mut measured = measure::linear(basis, a.at, b.at, *direction, *reading).map_err(unmeasurable)?;
                if !a.in_3d || !b.in_3d {
                    measured.foreshortened = true;
                }
                let reach = [self.point_reach(a_ref, basis), self.point_reach(b_ref, basis)];
                Ok(Found { reach, ..Found::new(measured, vec![a.at, b.at], a.exact && b.exact) })
            }
            DimensionKind::Length { edge, direction, reading } => {
                let found = self.edges(edge)?;
                // A split edge's length is no longer one number.
                if !found.whole {
                    return Err(Status::Ambiguous(edge_candidates(&edge.body, &found)));
                }
                let ends = found.pieces.first().and_then(|(_, line)| straight(line)).or_else(|| self.edge_on(&found, basis));
                let [a, b] = ends.ok_or_else(|| Status::Unmeasurable(format!("edge `{}` isn't straight", edge.name)))?;
                let measured = measure::linear(basis, a, b, *direction, *reading).map_err(unmeasurable)?;
                Ok(Found::new(measured, vec![a, b], found.exact))
            }
            DimensionKind::Angle { a, b, reading, other_side } => {
                let (a, exact_a) = self.arm(a, basis)?;
                let (b, exact_b) = self.arm(b, basis)?;
                let between = measure::angle(basis, (a[0], a[1]), AngleFrom::Edge(b[0], b[1]), *reading).map_err(unmeasurable)?;
                let value = between_lines(between.value, *other_side);
                let points = vec![a[0], a[1], b[0], b[1]];
                Ok(Found::new(Measured { value, ..between }, points, exact_a && exact_b))
            }
            DimensionKind::Radial { edge, diameter, .. } => {
                let (radius, points, exact) = self.whole_arc(edge, basis)?;
                let value = if *diameter { 2.0 * radius } else { radius };
                let measured = Measured { value, foreshortened: false };
                Ok(Found::new(measured, points.to_vec(), exact))
            }
            DimensionKind::Pitch { circle, diameter } => {
                let named = drawing.centre_circle(*circle);
                let circle = named.ok_or_else(|| no_longer("pitch circle", *circle))?;
                let (radius, points, exact) = super::centre_circle::whole_circle(self, circle, basis)?;
                let value = if *diameter { 2.0 * radius } else { radius };
                Ok(Found::new(Measured { value, foreshortened: false }, points.to_vec(), exact))
            }
            DimensionKind::Centres { a: end_a, b: end_b, direction, reading } => {
                let (a, b) = (self.centre_end(drawing, end_a, basis)?, self.centre_end(drawing, end_b, basis)?);
                let exact = a.exact() && b.exact();
                let flat = |line: [Vec3; 2]| line.map(|p| basis.to_local(p));
                // To a line: its point square to the other end, kept at the line's depth.
                let on = |line: [Vec3; 2], t: f64| line[0] + (line[1] - line[0]) * t;
                let tol = solidcraft_geom::LINEAR_TOL;
                let square = |at: Vec3, line: [Vec3; 2]| foot(basis.to_local(at), flat(line), tol).map(|t| on(line, t)).map_err(no_foot);
                // Two points, and whether both are the model's own, not met only on paper.
                let ([from, to], in_3d) = match (a, b) {
                    (Ended::At { at: p, in_3d: p_3d, .. }, Ended::At { at: q, in_3d: q_3d, .. }) => ([p, q], Some(p_3d && q_3d)),
                    (Ended::At { at, .. }, Ended::Along { line, .. }) => ([at, square(at, line)?], None),
                    (Ended::Along { line, .. }, Ended::At { at, .. }) => ([square(at, line)?, at], None),
                    (Ended::Along { line: first, .. }, Ended::Along { line: second, .. }) => {
                        let t = parallel_foot(flat(first), flat(second), tol).map_err(no_foot)?;
                        ([on(first, 0.5), on(second, t)], None)
                    }
                };
                if *reading == Reading::True && in_3d != Some(true) {
                    return Err(Status::Unmeasurable("a true length needs two 3D points".into()));
                }
                let mut measured = measure::linear(basis, from, to, *direction, *reading).map_err(unmeasurable)?;
                // Square to a line is read as the view shows it, never as a longer true length.
                let out_of_plane = measured.foreshortened;
                measured.foreshortened = in_3d.is_some_and(|in_3d| out_of_plane || !in_3d);
                // An annotation's own stroke along an extension line serves as it (ISO 129-1): the
                // extension line starts past it, as past a hole's rim.
                let across = LineCoords::forward(*direction, basis.to_local(to) - basis.to_local(from)).map(|coords| coords.unit.perp());
                let reach =
                    [(end_a, from), (end_b, to)].map(|(end, at)| self.centre_reach(drawing, d.view, end, at, across, basis).into_iter().collect());
                Ok(Found { reach, ..Found::new(measured, vec![from, to], exact) })
            }
            DimensionKind::CentreAngle { a, b, reading, other_side } => {
                let rays = at_pitch_centre(a, b);
                let (a, exact_a) = self.angle_line(drawing, a, basis)?;
                let (b, exact_b) = self.angle_line(drawing, b, basis)?;
                let between = measure::angle(basis, (a[0], a[1]), AngleFrom::Edge(b[0], b[1]), *reading).map_err(unmeasurable)?;
                // Two radii run out from the centre: the angle from one hole to the other, unfolded,
                // or round the other side of the centre, the rest of the turn.
                let value = match (rays, *other_side) {
                    (true, false) => between.value,
                    (true, true) => std::f64::consts::TAU - between.value,
                    (false, _) => between_lines(between.value, *other_side),
                };
                Ok(Found::new(Measured { value, ..between }, vec![a[0], a[1], b[0], b[1]], exact_a && exact_b))
            }
            DimensionKind::Chain { points, direction } => {
                let along = along_view(basis, *direction);
                let found = points.iter().map(|p| self.set_point(drawing, p, basis, section, along)).collect::<std::result::Result<Vec<_>, _>>()?;
                let exact = found.iter().all(|p| p.exact);
                let in_3d: Vec<bool> = found.iter().map(|p| p.in_3d).collect();
                let points: Vec<Vec3> = found.into_iter().map(|p| p.at).collect();
                let mut chain = measure::chain(basis, &points, *direction).map_err(unmeasurable)?;
                for (member, pair) in chain.members.iter_mut().zip(in_3d.windows(2)) {
                    if !pair[0] || !pair[1] {
                        member.foreshortened = true;
                    }
                }
                if in_3d.iter().any(|ok| !*ok) {
                    chain.overall.foreshortened = true;
                }
                Ok(Found { members: chain.members, ..Found::new(chain.overall, points, exact) })
            }
            DimensionKind::Baseline { origin, targets, direction } | DimensionKind::Ordinate { origin, targets, direction } => {
                let along = along_view(basis, *direction);
                let found = std::iter::once(origin)
                    .chain(targets)
                    .map(|p| self.set_point(drawing, p, basis, section, along))
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let exact = found.iter().all(|p| p.exact);
                let in_3d: Vec<bool> = found.iter().map(|p| p.in_3d).collect();
                let points: Vec<Vec3> = found.into_iter().map(|p| p.at).collect();
                let (origin, targets) = points.split_first().ok_or_else(|| Status::Unmeasurable("a set has no origin".into()))?;
                let baseline = matches!(d.kind, DimensionKind::Baseline { .. });
                // An ordinate set reads a target before its origin as negative, a baseline set refuses it.
                let kind = if baseline { SetKind::Baseline } else { SetKind::Ordinate };
                let mut set = measure::from_origin(basis, *origin, targets, *direction, kind).map_err(unmeasurable)?;
                let origin_3d = in_3d.first().copied().unwrap_or(true);
                for (member, target_3d) in set.members.iter_mut().zip(in_3d.iter().skip(1)) {
                    if !origin_3d || !*target_3d {
                        member.foreshortened = true;
                    }
                }
                if in_3d.iter().any(|ok| !*ok) {
                    set.farthest.foreshortened = true;
                }
                // A zero-distance ordinate is implied by the origin's 0 on paper. A baseline needs a span for each member.
                if baseline && set.members.iter().any(|m| m.value <= solidcraft_geom::EPS) {
                    return Err(Status::Unmeasurable("a target in line with its origin has no distance to dimension".into()));
                }
                Ok(Found { members: set.members, ..Found::new(set.farthest, points, exact) })
            }
            DimensionKind::Cylinder { face } => self.cylinder(face, basis),
            DimensionKind::Sphere { face } => self.sphere(face, basis),
            DimensionKind::Torus { face } => self.torus(face, basis),
            DimensionKind::Cone { face } => self.cone(face, basis),
            DimensionKind::Silhouettes { a, b, direction } => self.silhouettes(a, b, *direction, basis),
            DimensionKind::Faces { a, b, direction } => self.faces(a, b, *direction, basis),
            DimensionKind::FlatDistance { body, a, b, direction } => {
                let flat = self.flat(body)?;
                let [p, q] = flat_ref::span(flat.find(a)?, flat.find(b)?)?;
                let (p, q) = (p.extend(0.0), q.extend(0.0));
                in_detail([p, q])?;
                let measured = measure::linear(basis, p, q, *direction, Reading::Projected).map_err(unmeasurable)?;
                Ok(Found::new(measured, vec![p, q], true))
            }
            DimensionKind::FlatLength { body, line, direction } => {
                let FlatPlace::Line([p, q]) = self.flat(body)?.find(line)? else {
                    return Err(Status::Unmeasurable("a flat pattern length is a straight edge's or a bend line's".into()));
                };
                let (p, q) = (p.extend(0.0), q.extend(0.0));
                in_detail([p, q])?;
                let measured = measure::linear(basis, p, q, *direction, Reading::Projected).map_err(unmeasurable)?;
                Ok(Found::new(measured, vec![p, q], true))
            }
            DimensionKind::FlatRadial { body, hole, diameter } => {
                let (centre, radius) = self.flat(body)?.hole(hole)?;
                let value = if *diameter { 2.0 * radius } else { radius };
                let points = flat_ref::circle_points(centre, radius).map(|p| p.extend(0.0));
                Ok(Found::new(Measured { value, foreshortened: false }, points.to_vec(), true))
            }
        }
    }

    /// The places of sheet metal body `body`'s flat, worked out once for the call. Lost when no
    /// sheet metal body has that name; unmeasurable when its flat doesn't match the body.
    fn flat(&mut self, body: &str) -> std::result::Result<Arc<FlatFeatures>, Status> {
        if !self.flats.contains_key(body) {
            let read = match self.state.surface_sheets.iter().find(|sheet| sheet.body == body) {
                None => Err(Status::lost(crate::sheet::not_sheet_metal(body))),
                Some(sheet) => match sheet.flat_matches_body() {
                    Ok(()) => Ok(Arc::new(FlatFeatures::of(sheet))),
                    Err(DocError::Invalid(why)) => Err(Status::Unmeasurable(why)),
                    Err(e) => Err(Status::Unmeasurable(e.to_string())),
                },
            };
            self.flats.insert(body.to_string(), read);
        }
        self.flats.get(body).cloned().unwrap_or_else(|| Err(Status::lost(crate::sheet::not_sheet_metal(body))))
    }

    /// End `end` of a dimension of `drawing` on the view through `basis`: a centre annotation read
    /// through its own references, as the sheet draws it, or a model point or edge, as `Linear` and
    /// `Angle` read them. An annotation deleted since is lost, by its id.
    fn centre_end(&mut self, drawing: &Drawing, end: &CentreEnd, basis: &Plane) -> std::result::Result<Ended, Status> {
        Ok(match end {
            CentreEnd::Mark(id) => {
                let mark = drawing.centre_mark(*id).ok_or_else(|| no_longer("centre mark", *id))?;
                let circle = self.mark_circle(&mark.edge, basis)?;
                Ended::At { at: circle.centre, in_3d: true, exact: circle.exact }
            }
            CentreEnd::LineEnd { line: id, end } => {
                let line = drawing.centre_line(*id).ok_or_else(|| no_longer("centre line", *id))?;
                let (ends, in_3d, exact) = super::centre_line::ends_found(self, &line.runs, basis)?;
                let end = usize::from(*end);
                let (at, in_3d) = ends.get(end).zip(in_3d.get(end)).ok_or_else(|| Status::Unmeasurable("a centre line has two ends".into()))?;
                Ended::At { at: *at, in_3d: *in_3d, exact }
            }
            CentreEnd::Line(id) => {
                let line = drawing.centre_line(*id).ok_or_else(|| no_longer("centre line", *id))?;
                let (line, exact) = super::centre_line::ends_in_view(self, &line.runs, basis)?;
                Ended::Along { line, exact }
            }
            CentreEnd::Circle(id) => {
                let circle = drawing.centre_circle(*id).ok_or_else(|| no_longer("pitch circle", *id))?;
                let (at, in_3d, exact) = super::centre_circle::centre_on_part(self, circle, basis)?;
                Ended::At { at, in_3d, exact }
            }
            CentreEnd::Point(point) => {
                let found = self.point(point, Some(basis), None, None)?;
                Ended::At { at: found.at, in_3d: found.in_3d, exact: found.exact }
            }
            CentreEnd::Edge(edge) => {
                let (line, exact) = self.line(edge, basis)?;
                Ended::Along { line, exact }
            }
        })
    }

    /// How far end `end` of a dimension between centres on view `view`, measured at `at`, is drawn along
    /// its extension line, square to the measuring direction (`across`, on the view's axes): a mark's
    /// arm there (to its circle's rim as the view draws it, and the arm's overshoots), a centre line's
    /// overshoot past its own end, or a centre line's whole drawn length. None for a model point or
    /// edge, a pitch circle, and a mark whose arms are off the view's axes (along an edge, or on a
    /// turned view). Overshoots are paper millimetres, read in model millimetres through the view's
    /// scale.
    fn centre_reach(&mut self, drawing: &Drawing, view: u64, end: &CentreEnd, at: Vec3, across: Option<Vec2>, basis: &Plane) -> Option<[Vec3; 2]> {
        let factor = drawing.resolve_view(view).ok()?.scale.value.factor();
        let model = |paper: f64| (factor > 0.0).then(|| paper / factor);
        match end {
            CentreEnd::Mark(id) => {
                let mark = drawing.centre_mark(*id)?;
                let turned = drawing.view(view).is_some_and(|v| v.rotation != 0.0);
                let across = across?;
                if mark.along.is_some() || turned {
                    return None;
                }
                let [plus_x, plus_y, minus_x, minus_y] = mark.ends();
                let [rim_x, rim_y] = self.mark_circle(&mark.edge, basis).ok()?.projected_radii;
                let (axis, radius, plus, minus) = match (across.x.abs() <= 1e-5, across.y.abs() <= 1e-5) {
                    (true, false) => (basis.y, rim_y, plus_y, minus_y),
                    (false, true) => (basis.x, rim_x, plus_x, minus_x),
                    _ => return None,
                };
                Some([at - axis * (radius + model(minus)?), at + axis * (radius + model(plus)?)])
            }
            CentreEnd::LineEnd { line: id, end } => {
                let line = drawing.centre_line(*id)?;
                let (ends, _) = super::centre_line::ends_in_view(self, &line.runs, basis).ok()?;
                let other = ends.get(1 - usize::from(*end).min(1))?;
                let past = model(*line.ends().get(usize::from(*end))?)?;
                Some([at, circle_points::moved_along_3d(*other, at, past)?])
            }
            CentreEnd::Line(id) => {
                let line = drawing.centre_line(*id)?;
                let ([first, last], _) = super::centre_line::ends_in_view(self, &line.runs, basis).ok()?;
                let [past_first, past_last] = line.ends();
                let (before, after) = (model(past_first)?, model(past_last)?);
                Some([circle_points::moved_along_3d(last, first, before)?, circle_points::moved_along_3d(first, last, after)?])
            }
            CentreEnd::Circle(_) | CentreEnd::Point(_) | CentreEnd::Edge(_) => None,
        }
    }

    /// Line `line` of an angle of `drawing` on the view through `basis`, as two points, and whether
    /// exact history found it: a centre line's ends, an edge's (as `Angle` reads it), or a radius
    /// from its pitch circle's centre out to the hole's.
    fn angle_line(&mut self, drawing: &Drawing, line: &AngleLine, basis: &Plane) -> std::result::Result<([Vec3; 2], bool), Status> {
        match line {
            AngleLine::Line(id) => {
                let line = drawing.centre_line(*id).ok_or_else(|| no_longer("centre line", *id))?;
                super::centre_line::ends_in_view(self, &line.runs, basis)
            }
            AngleLine::Edge(edge) => self.line(edge, basis),
            AngleLine::Radius { circle: id, hole } => {
                let circle = drawing.centre_circle(*id).ok_or_else(|| no_longer("pitch circle", *id))?;
                if !circle.holes.contains(hole) {
                    return Err(Status::lost(format!("pitch circle `{}` no longer goes through hole `{}`", ids::encode(*id), hole.name)));
                }
                let (_, [centre, ..], circle_exact) = super::centre_circle::whole_circle(self, circle, basis)?;
                let (_, [at, ..], hole_exact) = self.whole_arc(hole, basis)?;
                // The circle's centre lies in the view's plane and its holes face the view: the
                // radius runs in that plane, so its true direction is the one the view draws.
                Ok(([centre, cad_geom::circle_points::onto_plane(at, centre, basis.normal())], circle_exact && hole_exact))
            }
        }
    }

    /// The body a reference names, as the model has it now: its index, and the frame its geometry
    /// is in through the reference's occurrence path.
    fn body(&self, body: &str, feature: u64, path: &[u64]) -> std::result::Result<(usize, Mat), Status> {
        let found = self.state.bodies.iter().enumerate().find(|(_, b)| b.name == body && b.feature == feature && !b.body.is_mesh());
        let Some((i, b)) = found else {
            let remade = self.state.bodies.iter().any(|b| b.name == body);
            let why = if remade { format!("body `{body}` is made by another feature now") } else { format!("body `{body}` no longer exists") };
            return Err(gone(self.model, &[FeatureId(feature)], why));
        };
        let frame = self.doc.body_frame_at(b, path).map_err(|_| Status::lost("the occurrence its body is placed through no longer exists"))?;
        Ok((i, frame))
    }

    /// How a reference to edge `name` of body `i` stands when it isn't found ([`gone`]): when lost,
    /// with its leads ([`Leads::for_edge`]). A suppressed or failed one comes back by itself.
    fn lost_edge(&mut self, i: usize, name: &str) -> Status {
        match gone(self.model, &edge_makers(name), format!("edge `{name}` no longer exists")) {
            Status::Lost(why, _) => {
                let mesh = self.state.bodies.get(i).map(ModelBody::mesh);
                let leads = self.body_leads(i).zip(mesh).map_or_else(Vec::new, |(leads, mesh)| leads.for_edge(name, &mesh.edge_faces));
                Status::Lost(why, leads)
            }
            status => status,
        }
    }

    /// As [`Lookup::lost_edge`], for face `name` ([`Leads::for_face`]).
    fn lost_face(&mut self, i: usize, name: &str) -> Status {
        let makers: Vec<FeatureId> = face_maker(name).into_iter().collect();
        match gone(self.model, &makers, format!("face `{name}` no longer exists")) {
            Status::Lost(why, _) => Status::Lost(why, self.body_leads(i).map_or_else(Vec::new, |leads| leads.for_face(name))),
            status => status,
        }
    }

    /// Body `i`'s leads, read on its first miss.
    fn body_leads(&mut self, i: usize) -> Option<&Leads> {
        let b = self.state.bodies.get(i)?;
        Some(self.leads.entry(i).or_insert_with(|| Leads::new(&b.name, &face_names(b))))
    }

    /// Body `i`'s edge names, worked out on first use.
    fn names(&mut self, i: usize) -> std::result::Result<&BodyEdges, Status> {
        let b = self.state.bodies.get(i).ok_or_else(|| Status::lost("its body no longer exists"))?;
        Ok(self.named.entry(i).or_insert_with(|| BodyEdges::new(b)))
    }

    /// Where a balloon's arrow or a note's leader ends on the edge `edge` names, in the design's
    /// frame: `along` its length (0 at its start, 1 at its end), else its middle. How it stands, the
    /// point, and whether it was found by exact history. A split edge has no one place along it: the
    /// pieces are listed, and none is chosen.
    pub(super) fn along(&mut self, edge: &ModelEdge, along: Option<f64>) -> (Status, Option<Vec3>, bool) {
        match self.edges(edge) {
            Ok(found) if !found.whole => (Status::Ambiguous(edge_candidates(&edge.body, &found)), None, false),
            Ok(found) => {
                let point = found.pieces.first().and_then(|(_, line)| cad_geom::polyline::polyline_point_at(line, along.unwrap_or(0.5)));
                let status = if point.is_some() { Status::Ok } else { Status::lost(format!("edge `{}` has no length", edge.name)) };
                (status, point, found.exact)
            }
            Err(status) => (status, None, false),
        }
    }

    /// The edges `edge` names: the one edge, or the pieces of it. One piece is that edge, though not
    /// found exactly: a name saved from a split face finds it on a body with the one face.
    pub(super) fn edges(&mut self, edge: &ModelEdge) -> std::result::Result<Edges, Status> {
        let (i, frame) = self.body(&edge.body, edge.origin_feature, &edge.path)?;
        let names = self.names(i)?;
        let (indices, named) = match names.matching(&edge.name) {
            Some(EdgeMatch::Edge(e)) => (vec![e], true),
            Some(EdgeMatch::Pieces(pieces)) => (pieces, false),
            None => return Err(self.lost_edge(i, &edge.name)),
        };
        let whole = named || indices.len() == 1;
        let exact = named && indices.iter().all(|e| names.verified(*e));
        let placed = |e: &usize| names.mesh.edges.get(*e).map(|line| (*e, line.iter().map(|p| apply_point(&frame, *p)).collect()));
        Ok(Edges { pieces: indices.iter().filter_map(placed).collect(), whole, exact, body: i, frame })
    }

    /// [`Document::finds_one`]: the one edge (or the one piece left of it), the corner, the one face.
    fn finds_one(&mut self, reference: Reference<'_>) -> bool {
        match reference {
            Reference::Edge(edge) => self.edges(edge).is_ok_and(|found| found.whole),
            Reference::Point(point) if let Some(side) = point.extreme => self.finds_extreme(point, side),
            Reference::Point(point) => self.corner(point).is_ok(),
            Reference::Face(face) => {
                let body = self.body(&face.body, face.origin_feature, &face.path).ok().and_then(|(i, _)| self.state.bodies.get(i));
                body.is_some_and(|b| faces_named(b, &face.name).0.len() == 1)
            }
        }
    }

    /// [`Document::points_on_faces`]: [`LeaderEnd::on_faces`] of each body, where the faces stand in the
    /// design. The given point itself when the kernel finds no closest one.
    fn points_on_faces(&mut self, asked: &[(&ModelFace, Vec3)]) -> Vec<Option<LeaderEnd>> {
        // Each body's: the place in `asked`, the frame, and the face's index with the point in the body's own.
        let mut on_body: BTreeMap<usize, Vec<(usize, Mat, (usize, Vec3))>> = BTreeMap::new();
        let mut placed = |(place, &(face, near)): (usize, &(&ModelFace, Vec3))| {
            let (body, frame) = self.body(&face.body, face.origin_feature, &face.path).ok()?;
            let (named, _) = faces_named(self.state.bodies.get(body)?, &face.name);
            let &[index] = named.as_slice() else { return None };
            if let Some(back) = mat_inverse(&frame) {
                on_body.entry(body).or_default().push((place, frame, (index, apply_point(&back, near))));
            }
            Some(LeaderEnd { at: near, normal: None, face: Some(index) })
        };
        let mut ends: Vec<_> = asked.iter().enumerate().map(&mut placed).collect();
        for (body, places) in on_body {
            let Some(b) = self.state.bodies.get(body) else { continue };
            let faces: Vec<_> = places.iter().map(|(.., on)| *on).collect();
            for ((place, frame, _), found) in places.iter().zip(LeaderEnd::on_faces(&b.body, &faces)) {
                if let (Some(end), Some(found)) = (ends.get_mut(*place), found) {
                    *end = Some(LeaderEnd { at: apply_point(frame, found.at), normal: found.normal.map(|n| apply_vector(frame, n)), ..found });
                }
            }
        }
        ends
    }

    /// [`Document::whole_round`]: the faces or edges `reference` finds, on its body, are walls of one
    /// whole round hole or boss, or pieces of its rims, as the kernel finds them
    /// ([`solidcraft_kernel::like_features`]: cylinder faces joined along edges and bounded only by
    /// circles square to their axis at two levels, read from the body's exact surfaces and curves).
    /// A half cylinder, a slot's end, a fillet, a cone, a sphere and a circle no such wall ends on
    /// are none; nor is a wall the kernel holds only as a spline, or a mesh body. The edges are the
    /// ones the name finds, never the lines drawn for them. A name that finds walls or rims of more
    /// than one hole or boss is ambiguous, with them as its candidates.
    pub(super) fn whole_round(&mut self, reference: Reference<'_>) -> std::result::Result<(), Status> {
        let (i, picked, what) = match reference {
            Reference::Face(face) => {
                let (i, _) = self.body(&face.body, face.origin_feature, &face.path)?;
                let b = self.state.bodies.get(i).ok_or_else(|| Status::lost("its body no longer exists"))?;
                let (found, _) = faces_named(b, &face.name);
                if found.is_empty() {
                    return Err(self.lost_face(i, &face.name));
                }
                (i, found, format!("face `{}` isn't the wall of a whole round hole or boss", face.name))
            }
            Reference::Edge(edge) => {
                // From the name alone: the body's edges it finds, not the lines drawn for them.
                let (i, _) = self.body(&edge.body, edge.origin_feature, &edge.path)?;
                let pieces = match self.names(i)?.matching(&edge.name) {
                    Some(EdgeMatch::Edge(e)) => vec![e],
                    Some(EdgeMatch::Pieces(pieces)) => pieces,
                    None => return Err(self.lost_edge(i, &edge.name)),
                };
                if pieces.is_empty() {
                    return Err(self.lost_edge(i, &edge.name));
                }
                (i, pieces, format!("edge `{}` isn't a rim of a whole round hole or boss", edge.name))
            }
            Reference::Point(_) => return Err(Status::Unmeasurable("a point is no round hole or boss".into())),
        };
        let b = self.state.bodies.get(i).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let features = solidcraft_kernel::like_features(&b.body).map_err(|e| Status::Unmeasurable(format!("{what}: {e}")))?;
        let face = matches!(reference, Reference::Face(_));
        let of = |f: &solidcraft_kernel::RoundFeature| if face { f.faces.clone() } else { f.rims.clone() };
        let held: Vec<Vec<usize>> = features.iter().flatten().map(of).collect();
        if held.iter().any(|of| picked.iter().all(|p| of.contains(p))) {
            Ok(())
        } else if held.iter().filter(|of| picked.iter().any(|p| of.contains(p))).count() > 1
            && picked.iter().all(|p| held.iter().any(|of| of.contains(p)))
        {
            // A name that finds walls or rims of more than one: which it means is for the pick to say.
            let body = match reference {
                Reference::Face(face) => face.body.clone(),
                Reference::Edge(edge) => edge.body.clone(),
                Reference::Point(_) => String::new(),
            };
            let candidate =
                |index: usize| if face { Candidate::Face { body: body.clone(), index } } else { Candidate::Edge { body: body.clone(), index } };
            Err(Status::Ambiguous(picked.iter().take(MAX_CANDIDATES).map(|p| candidate(*p)).collect()))
        } else {
            Err(Status::Unmeasurable(format!("{what} (a full turn of a cylinder between two circles square to its axis): give its size dimension")))
        }
    }

    /// The circle or arc `edge` names, as [`Lookup::arc`] reads it, and whether it was found exactly.
    /// The pieces of a split edge on one circle are still that circle, as [`Lookup::line`] keeps a
    /// line: read from the longest, so its points lie on what is left of it. Pieces on several
    /// circles are listed, and none is chosen.
    pub(super) fn whole_arc(&mut self, edge: &ModelEdge, basis: &Plane) -> std::result::Result<(f64, [Vec3; 4], bool), Status> {
        let found = self.edges(edge)?;
        self.face_on_arc(edge, basis, &found)
    }

    /// Even a short split arc names its circle. A mark extends from its projected rim, while
    /// radial dimensions and pitch circles still need the face-on reading in [`Lookup::whole_arc`].
    pub(super) fn mark_circle(&mut self, edge: &ModelEdge, basis: &Plane) -> std::result::Result<MarkCircle, Status> {
        let found = self.edges(edge)?;
        // Face-on, use exactly the radial dimension's reading. On a variable
        // fillet the end tangents locate the terminal ball more accurately than a
        // fitted circle through the edge. Only a missing reading needs projection.
        let reason = match self.face_on_arc(edge, basis, &found) {
            Ok((radius, points, exact)) => return Ok(MarkCircle { centre: points[0], radius, projected_radii: [radius; 2], exact }),
            Err(reason) => reason,
        };
        if let Some(arc) = self.exact_circle(&found)
            && let Some((centre, projected_radii)) = open_arc_for_mark(&arc, &found.frame, basis)
        {
            return Ok(MarkCircle { centre, radius: arc.radius, projected_radii, exact: found.exact });
        }
        Err(reason)
    }

    fn face_on_arc(&self, edge: &ModelEdge, basis: &Plane, found: &Edges) -> std::result::Result<(f64, [Vec3; 4], bool), Status> {
        if !found.whole && one_circle(&found.pieces).is_none() {
            return Err(Status::Ambiguous(edge_candidates(&edge.body, found)));
        }
        let length = |line: &[Vec3]| line.windows(2).map(|w| w.first().zip(w.last()).map_or(0.0, |(a, b)| a.dist(*b))).sum::<f64>();
        let longest = found.pieces.iter().max_by(|a, b| length(&a.1).total_cmp(&length(&b.1)));
        let not_found = || Status::lost(format!("edge `{}` no longer exists", edge.name));
        let (radius, points) = self.arc(edge, found, longest.ok_or_else(not_found)?, basis)?;
        Ok((radius, points, found.exact))
    }

    /// How near two points on the body `edge` is on must be to be one ([`surface_tolerance`]).
    pub(super) fn tolerance(&self, edge: &ModelEdge) -> std::result::Result<f64, Status> {
        let (i, _) = self.body(&edge.body, edge.origin_feature, &edge.path)?;
        self.state.bodies.get(i).map(surface_tolerance).ok_or_else(|| Status::lost("its body no longer exists"))
    }

    /// The circle or arc that `piece` of `found` is, as the view through `basis` sees it face on:
    /// its radius, and its centre and its start, middle and end in the design's frame. Read exactly
    /// from the body, in the view's plane through the edge, so the points are the edge's: the arc
    /// the kernel reads the edge as, else the circle of a cylinder it bounds, else the circle its
    /// ends and end directions give, when the kernel certifies that the edge keeps to it.
    fn arc(&self, edge: &ModelEdge, found: &Edges, piece: &(usize, Vec<Vec3>), basis: &Plane) -> std::result::Result<(f64, [Vec3; 4]), Status> {
        let face_on = || Status::Unmeasurable(format!("edge `{}` isn't a circle in this view (it isn't parallel to it)", edge.name));
        let (index, line) = piece;
        let through = Plane { origin: *line.first().ok_or_else(face_on)?, ..*basis };
        let local = mat_inverse(&found.frame).and_then(|back| map_plane(&back, &through)).ok_or_else(face_on)?;
        let body = self.state.bodies.get(found.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let pieces = body.body.planar_edges_within(&local, &[*index], &mut 0).pop().flatten().ok_or_else(face_on)?;
        let not_round = || Status::Unmeasurable(format!("edge `{}` isn't a circle or an arc", edge.name));
        // A spline piece is no arc: only the pieces the kernel gives as segments can be one.
        let segments = |pieces: Vec<crate::kernel::PlanarPiece>| -> Option<Vec<Seg2>> {
            pieces
                .into_iter()
                .map(|piece| match piece {
                    crate::kernel::PlanarPiece::Seg(seg) => Some(seg),
                    crate::kernel::PlanarPiece::Spline(_) => None,
                })
                .collect()
        };
        // An edge held only as a spline, such as where a countersink meets its bore (#22308), is
        // still the circle of a cylinder it bounds when the view looks along that cylinder's axis:
        // the kernel's certified circular reading of it.
        let segs = segments(pieces).or_else(|| body.body.cylinder_edge_projection(&local, *index).and_then(segments));
        // The end of a variable fillet (#26625) bounds no cylinder, and where the fillet's radius
        // changes it is no circle: the fillet is the envelope of its balls, and its end bulges off
        // the ball it ends on by about 0.086 r r'^2. But it ends on that ball, square to the
        // fillet's two faces, so the circle its exact ends and end directions give is the ball's,
        // and its radius the fillet's there, never a circle fitted through the edge's points. The
        // kernel reads that circle and certifies the whole edge keeps to it, within the tolerance
        // an edge's centre is found round with (`edge_circle`). It is tried whenever no arc was
        // read, so also for a spline the kernel gives as one free-form segment.
        let read = |segs: Option<Vec<Seg2>>| segs.as_deref().and_then(one_arc);
        let (radius, points) =
            read(segs).or_else(|| read(body.body.end_tangent_circle_projection(&local, *index).and_then(segments))).ok_or_else(not_round)?;
        Ok((radius, points.map(|p| apply_point(&found.frame, local.to_world(p)))))
    }

    /// The straight line `edge` names, from end to end, in the design's frame: a straight edge
    /// (or the pieces of a split one that lie on one line), or the line the view through `basis`
    /// draws for a round edge it sees edge-on ([`Lookup::edge_on`]).
    pub(super) fn line(&mut self, edge: &ModelEdge, basis: &Plane) -> std::result::Result<([Vec3; 2], bool), Status> {
        let found = self.edges(edge)?;
        let not_straight = || Status::Unmeasurable(format!("edge `{}` isn't straight", edge.name));
        if let Some((_, along)) = found.pieces.first().and_then(|(_, line)| as_line(line)) {
            let mut points: Vec<Vec3> = found.pieces.iter().flat_map(|(_, line)| line.iter().copied()).collect();
            points.sort_by(|p, q| p.dot(along).total_cmp(&q.dot(along)));
            if let Some(ends) = straight(&points) {
                return Ok((ends, found.exact));
            }
        }
        match self.edge_on(&found, basis) {
            Some(ends) => Ok((ends, found.exact)),
            None if found.whole || one_circle(&found.pieces).is_some() => Err(not_straight()),
            None => Err(Status::Ambiguous(edge_candidates(&edge.body, &found))),
        }
    }

    /// The axis of the cylinder or cone `face` lies on, in the design's frame, exactly: a point on
    /// it and its unit direction, with every face of the body on that surface.
    fn axis(&mut self, face: &ModelFace) -> std::result::Result<(OnSurface, Vec3, Vec3), Status> {
        let (on, (local_origin, local_axis)) = self.on_surface(face, "cylinder or cone", |c| match c {
            Curved::Cylinder(c) => Some((c.origin, c.axis)),
            Curved::Cone(c) => Some((c.apex, c.axis)),
            Curved::Sphere(_) | Curved::Torus(_) => None,
        })?;
        let origin = apply_point(&on.frame, local_origin);
        let dir = solidcraft_kernel::affine::directed_unit(apply_vector(&on.frame, local_axis).into())
            .map(Vec3::from)
            .ok_or_else(|| Status::lost("its occurrence flattens it"))?;
        Ok((on, origin, dir))
    }

    /// An angle's line `arm` from end to end, in the design's frame: an edge's as [`Lookup::line`]
    /// reads it, or a cylinder's or cone's axis ([`Lookup::axis`]). An axis the view through `basis`
    /// sees end-on draws no line there, so it is refused. The angle reads the axis's exact
    /// direction; its ends only place the dimension on paper. They are the extremes along the axis
    /// of the exact trim curves of the body's faces on the surface, as a cylinder's axial span is
    /// read ([`OnCylinder::axial_span`]).
    fn arm(&mut self, arm: &AngleArm, basis: &Plane) -> std::result::Result<([Vec3; 2], bool), Status> {
        let face = match arm {
            AngleArm::Edge(edge) => return self.line(edge, basis),
            AngleArm::Axis(line) => &line.axis,
        };
        let (on, origin, axis) = self.axis(face)?;
        // Within EDGE_ON (a sine) of the view's normal: 1 - |cos| is then at most EDGE_ON² / 2.
        let cosine = solidcraft_kernel::direction_cosine(axis.into(), basis.normal().into());
        if cosine.is_none_or(|c| 1.0 - c.abs() <= EDGE_ON * EDGE_ON / 2.0) {
            return Err(Status::Unmeasurable(format!("the view looks along face `{}`'s axis: it draws no line there", face.name)));
        }
        let state = Arc::clone(&self.state);
        let b = state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let along = |p: Vec3| solidcraft_kernel::affine::distance_along(origin.into(), axis.into(), apply_point(&on.frame, p).into());
        let local = mat_inverse(&on.frame).ok_or_else(|| Status::lost("its occurrence flattens it"))?;
        let ends = b.body.face_boundary_ends(&on.faces, apply_vector(&local, axis)).map_err(|e| Status::Unmeasurable(e.to_string()))?;
        let span = ends.map(|ends| ends.map(along)).map(|[p, q]| (p.min(q), p.max(q)));
        // Faces with no boundary curves still have an axis: a unit of it from its point stands in.
        let (low, high) = span.filter(|(low, high)| high > low).unwrap_or((0.0, 1.0));
        Ok(([origin + axis * low, origin + axis * high], on.exact))
    }

    /// The line the view through `basis` draws for the round edge `found` (or the pieces of a
    /// split one that lie on one circle) when it sees the circle edge-on: its two endpoints along
    /// that line in the view's plane, in the design's frame. They are read from the circle the
    /// edge lies on ([`edge_circle`], exact), never from its mesh: a whole circle's line is its
    /// diameter, and an arc's runs between its ends or out to the side of the circle it reaches.
    /// `None` for an edge on no circle, pieces on several circles, or one the view sees at a slant
    /// (an ellipse) or face on.
    fn edge_on(&self, found: &Edges, basis: &Plane) -> Option<[Vec3; 2]> {
        let (first, rest) = found.pieces.split_first()?;
        let body = self.state.bodies.get(found.body)?;
        let circle = edge_circle(&body.body, first.0)?;
        let tol = surface_tolerance(body);
        let axis = Vec3::from(circle.axis);
        let mut circles = vec![circle];
        for &(index, _) in rest {
            let piece = edge_circle(&body.body, index)?;
            let same = piece.center.dist(circle.center) <= tol
                && (piece.radius - circle.radius).abs() <= tol
                && Vec3::from(piece.axis).dot(axis).abs() > SAME_WAY;
            if !same {
                return None;
            }
            circles.push(piece);
        }
        // Worked in the body's own frame, which the occurrence carries rigidly to the design's.
        let back = mat_inverse(&found.frame)?;
        let view = apply_vector(&back, basis.normal()).normalized()?;
        if axis.dot(view).abs() > EDGE_ON {
            return None;
        }
        // The line runs square to both the view and the circle's axis.
        let along = view.cross(axis).normalized()?;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for c in circles {
            let c_axis = Vec3::from(c.axis);
            let from = c.start - c.center;
            let whole = c.angle >= TAU - SAME_ANGLE;
            let on_arc = |u: Vec3| whole || c_axis.dot(from.cross(u)).det_atan2(from.dot(u)).rem_euclid(TAU) <= c.angle + SAME_ANGLE;
            for p in [c.start, c.end]
                .into_iter()
                .chain([along, -along].into_iter().map(|side| side * c.radius).filter(|u| on_arc(*u)).map(|u| c.center + u))
            {
                let t = (p - circle.center).dot(along);
                lo = lo.min(t);
                hi = hi.max(t);
            }
        }
        if !lo.is_finite() || !hi.is_finite() {
            return None;
        }
        let end = |t: f64| apply_point(&found.frame, circle.center + along * t);
        Some([end(lo), end(hi)])
    }

    /// 3D segments `[start, end]` in the design's frame along which a linear dimension's extension
    /// line from `point` can reach before starting its gap:
    /// - For a circle/arc centre (`centre == true`), the rim's edge-on projected segment in `basis`.
    /// - For a corner (`centre == false`), each straight or edge-on incident edge named by the
    ///   corner, so a dimension placed on the far side of an edge starts a gap past the edge's
    ///   nearest end instead of running back over the edge.
    fn point_reach(&mut self, point: &ModelPoint, basis: &Plane) -> Vec<[Vec3; 2]> {
        let ModelPoint::Body(bp) = point else { return Vec::new() };
        if bp.centre {
            let Some(name) = bp.edges.first() else { return Vec::new() };
            let edge = ModelEdge { body: bp.body.clone(), origin_feature: bp.origin_feature, name: name.clone(), path: bp.path.clone() };
            return self.edges(&edge).ok().and_then(|found| self.edge_on(&found, basis)).into_iter().collect();
        }
        let mut out = Vec::new();
        for name in &bp.edges {
            let edge = ModelEdge { body: bp.body.clone(), origin_feature: bp.origin_feature, name: name.clone(), path: bp.path.clone() };
            let Ok(found) = self.edges(&edge) else { continue };
            if !found.whole {
                continue;
            }
            if let Some(ends) = found.pieces.first().and_then(|(_, line)| straight(line)).or_else(|| self.edge_on(&found, basis)) {
                out.push(ends);
            }
        }
        out
    }

    /// The point `point` names, in the design's frame: a body corner/centre, the virtual sharp
    /// where two named lines intersect (in 3D when coplanar, or projected onto `basis` when skew),
    /// or where a named edge crosses the cut of `section`, the view's when it is a section. A round
    /// edge's outermost point is found along the unit direction `along`, its dimension's.
    pub(super) fn point(
        &mut self,
        point: &ModelPoint,
        basis: Option<&Plane>,
        section: Option<&SectionPlane>,
        along: Option<Vec3>,
    ) -> std::result::Result<ResolvedPoint, Status> {
        match point {
            ModelPoint::Body(body_point) => {
                let mut found = match body_point.extreme {
                    Some(side) => self.extreme(body_point, side, along),
                    None => self.corner(body_point),
                };
                let mut in_3d = true;
                // A centre of an edge the view draws as a circle, though the model's curve isn't
                // one: the centre of the circle the view reads (#35510).
                if let (Err(Status::Unmeasurable(_)), true, Some(basis), Some(name)) = (&found, body_point.centre, basis, body_point.edges.first()) {
                    let edge = ModelEdge {
                        body: body_point.body.clone(),
                        origin_feature: body_point.origin_feature,
                        name: name.clone(),
                        path: body_point.path.clone(),
                    };
                    if let Ok((_, [centre, ..], exact)) = self.whole_arc(&edge, basis) {
                        found = Ok((centre, exact));
                        // The circle is read in a plane through where the edge starts: its depth
                        // along the view means nothing, as a skew intersection's.
                        in_3d = false;
                    }
                }
                found.map(|(at, exact)| ResolvedPoint { at, exact, in_3d })
            }
            ModelPoint::Intersection(int) => self.intersection(&int.intersection, basis),
            ModelPoint::Crossing(crossing) => self.crossing(&crossing.crossing, section).map(|(at, exact)| ResolvedPoint { at, exact, in_3d: true }),
            // Read with its drawing, by a chain or a set ([`Lookup::set_point`]).
            ModelPoint::Centre(_) => Err(Status::Unmeasurable("a centre annotation is a point of a chain or a set only".into())),
        }
    }

    /// A chain's point or a set's origin or target of `drawing` on the view through `basis` (a section
    /// with `section`'s cut): a centre annotation's point as a distance between centres reads the same
    /// end, else as [`Lookup::point`].
    fn set_point(
        &mut self,
        drawing: &Drawing,
        point: &ModelPoint,
        basis: &Plane,
        section: Option<&SectionPlane>,
        along: Option<Vec3>,
    ) -> std::result::Result<ResolvedPoint, Status> {
        let ModelPoint::Centre(centre) = point else { return self.point(point, Some(basis), section, along) };
        match self.centre_end(drawing, &CentreEnd::from(centre), basis)? {
            Ended::At { at, in_3d, exact } => Ok(ResolvedPoint { at, exact, in_3d }),
            Ended::Along { .. } => Err(Status::Unmeasurable("a chain's or a set's point is a point, not a line".into())),
        }
    }

    /// Where a leader on centre annotation `end` of `drawing` ends on the view through `basis`, and
    /// whether exact history found it (#32487): a point as a distance between centres reads the same
    /// end, and a centre line on its middle, between its own two ends, as an edge's leader ends on the
    /// edge's middle ([`Lookup::along`]). An annotation deleted since is lost, by its id.
    pub(super) fn centre_tip(&mut self, drawing: &Drawing, end: &CentreEnd, basis: &Plane) -> std::result::Result<(Vec3, bool), Status> {
        match self.centre_end(drawing, end, basis)? {
            Ended::At { at, exact, .. } => Ok((at, exact)),
            Ended::Along { line, exact } => cad_geom::polyline::polyline_point_at(&line, 0.5)
                .map(|middle| (middle, exact))
                .ok_or_else(|| Status::Unmeasurable(super::centre_line::COINCIDE.into())),
        }
    }

    /// Where the edge `crossing` names crosses the cutting plane of `section`, the crossing
    /// nearest the point it was picked at, in the design's frame, from the edge's exact curve; and
    /// whether exact history found the edge.
    pub(super) fn crossing(&mut self, crossing: &EdgeCrossing, section: Option<&SectionPlane>) -> std::result::Result<(Vec3, bool), Status> {
        let plane = match section {
            None => return Err(Status::Unmeasurable("a crossing is read only on a section view or a detail of one".into())),
            Some(Err(why)) => return Err(Status::Unmeasurable(why.clone())),
            Some(Ok(plane)) => *plane,
        };
        let edge = &crossing.edge;
        let found = self.edges(edge)?;
        let body = self.state.bodies.get(found.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let mut hits: Vec<Vec3> = Vec::new();
        for (index, _) in &found.pieces {
            let crossings = edge_plane_crossings(body, &found.frame, *index, &plane)
                .map_err(|e| Status::Unmeasurable(format!("where edge `{}` crosses the cut isn't found: {e}", edge.name)))?;
            hits.extend(crossings);
        }
        hits.into_iter()
            .min_by(|a, b| a.dist(crossing.near).total_cmp(&b.dist(crossing.near)))
            .map(|at| (at, found.exact))
            .ok_or_else(|| Status::lost(format!("edge `{}` no longer crosses the section's cut", edge.name)))
    }

    /// The virtual sharp where the two named lines `int` intersect.
    fn intersection(&mut self, int: &LineIntersection, basis: Option<&Plane>) -> std::result::Result<ResolvedPoint, Status> {
        let (la, tol_a, exact_a) = self.model_line(&int.a, basis)?;
        let (lb, tol_b, exact_b) = self.model_line(&int.b, basis)?;
        let hit = line_intersection::intersect(la, lb, basis, tol_a.max(tol_b)).map_err(|e| Status::Unmeasurable(e.reason.to_string()))?;
        Ok(ResolvedPoint { at: hit.point, exact: exact_a && exact_b, in_3d: hit.in_3d })
    }

    /// The infinite 3D line `line` names, in the design's frame, from exact B-rep geometry, with
    /// its body's surface tolerance and whether exact history found it.
    fn model_line(&mut self, line: &ModelLine, basis: Option<&Plane>) -> std::result::Result<(Line3, f64, bool), Status> {
        match line {
            ModelLine::Axis(face) => {
                let (on, origin, dir) = self.axis(face)?;
                Ok((Line3 { origin, dir }, on.tol, on.exact))
            }
            ModelLine::Edge(edge) => {
                let found = self.edges(edge)?;
                let b = self.state.bodies.get(found.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
                let tol = surface_tolerance(b);
                let mut segments = Vec::with_capacity(found.pieces.len());
                let mut all_lines = !found.pieces.is_empty();
                for &(e_idx, _) in &found.pieces {
                    let Some(segment) = straight_ends(b, e_idx, &found.frame) else {
                        all_lines = false;
                        break;
                    };
                    segments.push(segment);
                }
                if all_lines {
                    return match line_intersection::collinear_line(&segments, tol) {
                        Ok(line) => Ok((line, tol, found.exact)),
                        Err(_) if !found.whole => Err(Status::Ambiguous(edge_candidates(&edge.body, &found))),
                        Err(why) => Err(Status::Unmeasurable(why.reason.to_string())),
                    };
                }
                if let Some(basis) = basis
                    && let Some([a, b_end]) = self.edge_on(&found, basis)
                {
                    return Ok((Line3 { origin: a, dir: b_end - a }, tol, found.exact));
                }
                if found.whole || one_circle(&found.pieces).is_some() {
                    Err(Status::Unmeasurable(format!("edge `{}` isn't straight", edge.name)))
                } else {
                    Err(Status::Ambiguous(edge_candidates(&edge.body, &found)))
                }
            }
        }
    }

    /// The point `point` names, in the design's frame: a corner, the one end all its named edges
    /// (or their pieces) share, a centre, or the middle of a straight edge.
    pub(super) fn corner(&mut self, point: &BodyPoint) -> std::result::Result<(Vec3, bool), Status> {
        if point.extreme.is_some() {
            return Err(Status::Unmeasurable("an outermost point is read along its dimension's direction, not as a corner".into()));
        }
        if point.centre {
            return self.centre(point);
        }
        match point.end_of_first {
            Some(EdgeEnd::Alone) => return self.lone_corner(point),
            Some(EdgeEnd::Midpoint) => return self.midpoint(point),
            Some(EdgeEnd::SlotCentre) => return self.slot_centre(point),
            _ => {}
        }
        let (i, frame) = self.body(&point.body, point.origin_feature, &point.path)?;
        let names = self.names(i)?;
        let mut exact = true;
        let mut ends: Vec<Vec<Vec3>> = Vec::with_capacity(point.edges.len());
        // The end of the first named edge the corner is, when it is one whole edge.
        let mut first_end = None;
        for name in &point.edges {
            let (indices, whole) = match names.matching(name) {
                Some(EdgeMatch::Edge(e)) => (vec![e], true),
                Some(EdgeMatch::Pieces(pieces)) => (pieces, false),
                None => return Err(self.lost_edge(i, name)),
            };
            exact &= whole && indices.iter().all(|e| names.verified(*e));
            if ends.is_empty()
                && let [e] = indices.as_slice()
            {
                first_end = point.end_of_first.and_then(|end| {
                    let line = names.mesh.edges.get(*e)?;
                    match end {
                        EdgeEnd::Start => line.first(),
                        EdgeEnd::End => line.last(),
                        EdgeEnd::Alone | EdgeEnd::Midpoint | EdgeEnd::SlotCentre => None,
                    }
                    .copied()
                });
            }
            let lines = indices.iter().filter_map(|e| names.mesh.edges.get(*e));
            ends.push(lines.flat_map(|line| [line.first(), line.last()]).flatten().copied().collect());
        }
        let shared = shared_ends(&ends);
        let chosen = |p: &&Vec3| first_end.is_some_and(|q: Vec3| q.dist(**p) <= point_tolerance(**p));
        match shared.as_slice() {
            [] => Err(Status::lost(format!("edges `{}` no longer meet", point.edges.join("`, `")))),
            [p] => Ok((apply_point(&frame, *p), exact)),
            several if let Some(p) = several.iter().find(chosen) => Ok((apply_point(&frame, *p), exact)),
            several => Err(Status::Ambiguous(several.iter().take(MAX_CANDIDATES).map(|p| Candidate::Corner(apply_point(&frame, *p))).collect())),
        }
    }

    /// The corner of one named edge (or of its pieces): the end of it that no other edge of the
    /// body reaches, read from the body's topology, as where a revolved face closes on its axis
    /// (#30320). Lost when it has no such end, or two, since then it names no one corner.
    fn lone_corner(&mut self, point: &BodyPoint) -> std::result::Result<(Vec3, bool), Status> {
        let (i, frame) = self.body(&point.body, point.origin_feature, &point.path)?;
        let state = Arc::clone(&self.state);
        let name = point.edges.first().ok_or_else(|| Status::lost("its corner names no edge"))?;
        let names = self.names(i)?;
        let found = match names.matching(name) {
            Some(EdgeMatch::Edge(e)) => Some((vec![e], names.verified(e))),
            Some(EdgeMatch::Pieces(pieces)) => Some((pieces, false)),
            None => None,
        };
        let Some((indices, exact)) = found else { return Err(self.lost_edge(i, name)) };
        let b = state.bodies.get(i).ok_or_else(|| Status::lost("its body no longer exists"))?;
        match lone_vertices(&b.body, &indices).as_slice() {
            [v] => {
                b.body.vertex_point(*v).map(|p| (apply_point(&frame, p), exact)).ok_or_else(|| Status::lost(format!("edge `{name}`'s end is gone")))
            }
            [] => Err(Status::lost(format!("edge `{name}` no longer has an end that no other edge reaches"))),
            _ => Err(Status::lost(format!("no other edge reaches either end of edge `{name}`: it names no one corner"))),
        }
    }

    /// The midpoint `point` names (#32542): halfway between the ends of its one named straight edge,
    /// read exactly from the body, never its mesh, so it moves with the edge. A split edge
    /// has no one middle: its pieces are listed, and none is chosen.
    fn midpoint(&mut self, point: &BodyPoint) -> std::result::Result<(Vec3, bool), Status> {
        let name = point.edges.first().ok_or_else(|| Status::lost("its midpoint names no edge"))?;
        let edge = ModelEdge { body: point.body.clone(), origin_feature: point.origin_feature, name: name.clone(), path: point.path.clone() };
        let found = self.edges(&edge)?;
        if !found.whole {
            return Err(Status::Ambiguous(edge_candidates(&edge.body, &found)));
        }
        let b = self.state.bodies.get(found.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let ends = found.pieces.first().and_then(|&(e, _)| straight_ends(b, e, &found.frame));
        let ends = ends.ok_or_else(|| Status::Unmeasurable(format!("edge `{name}` isn't straight: a midpoint is of a straight edge")))?;
        let at = cad_geom::polyline::polyline_point_at(&ends, 0.5).ok_or_else(|| Status::lost(format!("edge `{name}` has no length")))?;
        Ok((at, found.exact))
    }

    /// The centre of the slot `point` names (#38838): halfway between the centres of its two round
    /// ends, each found as a [`Lookup::centre`], so it follows the slot when that moves or grows. Lost
    /// once the two edges are no longer the ends of one slot ([`slot_of`]).
    fn slot_centre(&mut self, point: &BodyPoint) -> std::result::Result<(Vec3, bool), Status> {
        let [one, other] = point.edges.as_slice() else { return Err(Status::lost("a slot's centre names its two round ends")) };
        let mut found = |name: &String| {
            self.edges(&ModelEdge { body: point.body.clone(), origin_feature: point.origin_feature, name: name.clone(), path: point.path.clone() })
        };
        let (first, second) = (found(one)?, found(other)?);
        if let ([(a, _)], [(b, _)]) = (first.pieces.as_slice(), second.pieces.as_slice()) {
            let body = self.state.bodies.get(first.body).filter(|_| first.body == second.body);
            if body.and_then(|body| slot_of(body, *a)).is_none_or(|(end, _)| end != *b) {
                return Err(Status::lost(format!("edges `{one}` and `{other}` are no longer the two round ends of a slot")));
            }
        }
        let mut end = |name: &String| self.centre(&BodyPoint { edges: vec![name.clone()], end_of_first: None, ..point.clone() });
        let ((a, a_exact), (b, b_exact)) = (end(one)?, end(other)?);
        Ok((a.lerp(b, 0.5), a_exact && b_exact))
    }

    /// The centre `point` names: of the circle or arc its one named edge is, or the one circle its
    /// pieces lie on, read from the exact curve ([`edge_circle`]) when it is one, else as
    /// construction geometry finds a round edge's ([`as_circle`]).
    fn centre(&mut self, point: &BodyPoint) -> std::result::Result<(Vec3, bool), Status> {
        let name = point.edges.first().ok_or_else(|| Status::lost("its centre names no edge"))?;
        let edge = ModelEdge { body: point.body.clone(), origin_feature: point.origin_feature, name: name.clone(), path: point.path.clone() };
        let found = self.edges(&edge)?;
        let exact_centre = self.exact_circle(&found).map(|circle| apply_point(&found.frame, circle.center));
        match exact_centre.or_else(|| one_circle(&found.pieces)) {
            Some(centre) => Ok((centre, found.exact)),
            None if found.whole => Err(Status::Unmeasurable(format!("edge `{name}` isn't a circle or an arc"))),
            None => Err(Status::Ambiguous(edge_candidates(&edge.body, &found))),
        }
    }

    /// The one exact circle `found`'s pieces lie on, in its body's own frame: its first piece's,
    /// when every other piece is on it too ([`edge_circle`]). `None` for an edge that isn't a
    /// circle or an arc, or pieces on different circles.
    fn exact_circle(&self, found: &Edges) -> Option<EdgeCircle> {
        let body = self.state.bodies.get(found.body)?;
        let (first, rest) = found.pieces.split_first()?;
        let circle = edge_circle(&body.body, first.0)?;
        let tol = surface_tolerance(body);
        let same = rest.iter().all(|&(index, _)| edge_circle(&body.body, index).is_some_and(|piece| on_one_circle(&circle, &piece, tol)));
        same.then_some(circle)
    }

    /// The outermost point `point` names (#28247): of the circle or arc its one named edge is (or
    /// the one circle its pieces lie on), the point that lies least far (`Low`) or farthest
    /// (`High`) along the unit direction `along`, taken the way it was picked when the record saves
    /// that (`extreme_along`, #36404), read from the exact curve. Where the body splits the round
    /// into several edges, the point may lie on one that runs on from the named one ([`runs_on`]):
    /// the drawing shows them as one arc. Unmeasurable where there is no direction (a dimension
    /// measured aligned), where the direction runs along the circle's axis (every point of it is as
    /// far), or where none of those edges reaches that point.
    fn extreme(&mut self, point: &BodyPoint, side: Extreme, along: Option<Vec3>) -> std::result::Result<(Vec3, bool), Status> {
        let name = point.edges.first().ok_or_else(|| Status::lost("its outermost point names no edge"))?;
        let along = along.ok_or_else(|| {
            Status::Unmeasurable(format!("edge `{name}`'s outermost point is found along a dimension's direction, and this one has none"))
        })?;
        let edge = ModelEdge { body: point.body.clone(), origin_feature: point.origin_feature, name: name.clone(), path: point.path.clone() };
        let found = self.edges(&edge)?;
        let Some(circle) = self.exact_circle(&found) else {
            let (&[(index, _)], true) = (found.pieces.as_slice(), found.whole) else {
                return Err(Status::Ambiguous(edge_candidates(&edge.body, &found)));
            };
            return self.turn_of(&found, index, name, point, side, along).map(|p| (p, found.exact));
        };
        let b = self.state.bodies.get(found.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let back = mat_inverse(&found.frame).ok_or_else(|| Status::lost("its occurrence flattens it"))?;
        let way = apply_vector(&back, if side == Extreme::High { along } else { -along });
        // Nearly along the axis, the outermost point would be set by rounding: refused as along it.
        let along_axis = solidcraft_kernel::direction_cosine(Vec3::from(circle.axis).into(), way.into()).map(f64::abs);
        if along_axis.is_none_or(|c| c > SAME_WAY) {
            return Err(Status::Unmeasurable(format!(
                "edge `{name}`'s circle is square to the direction measured: every point of it is as far along it"
            )));
        }
        let centre = circle.center;
        let farthest = |way: Vec3| {
            cad_geom::cylinder::circle_extreme(circle.center.into(), Vec3::from(circle.axis).into(), circle.radius, way.into()).map(Vec3::from)
        };
        let square =
            || Status::Unmeasurable(format!("edge `{name}`'s circle is square to the direction measured: every point of it is as far along it"));
        let mut outermost = farthest(way).ok_or_else(square)?;
        // The side is the one it was picked on, however its view is turned since (#36404): the
        // points the two directions lead to are compared, not the directions, whose part along the
        // axis says nothing about the side.
        if let Some(picked) = point.extreme_along.map(Vec3::from) {
            let picked = farthest(apply_vector(&back, if side == Extreme::High { picked } else { -picked }));
            let same_way = picked.and_then(|p| solidcraft_kernel::direction_cosine((outermost - centre).into(), (p - centre).into())).unwrap_or(0.0);
            if same_way.abs() <= 1e-6 {
                return Err(Status::Unmeasurable(format!(
                    "edge `{name}`'s outermost point was picked along a direction square to the one measured now: neither side of its circle is that point"
                )));
            }
            if same_way < 0.0 {
                outermost = farthest(-way).ok_or_else(square)?;
            }
        }
        let tol = surface_tolerance(b);
        let holds = |e: usize| solidcraft_kernel::edge_distance(&b.body, e, outermost).ok().flatten().is_some_and(|d| d <= tol);
        let named: Vec<usize> = found.pieces.iter().map(|&(e, _)| e).collect();
        if !named.iter().any(|&e| holds(e)) && !runs_on(&b.body, &named, &circle, tol).into_iter().any(holds) {
            return Err(Status::Unmeasurable(format!("edge `{name}` doesn't reach its circle's outermost point along the direction measured")));
        }
        Ok((apply_point(&found.frame, outermost), found.exact))
    }

    /// [`Lookup::extreme`] of a curved edge that is no circle, such as the ellipse of a round pipe's
    /// mitred end (#28319): where its exact curve, edge `index` of the body `found` is on, turns back
    /// along the direction, on the side it was picked on. Unmeasurable where the curve is straight or
    /// ends before it turns there, since its end is a corner and not an outermost point: the turn on
    /// its other side never stands in for it.
    fn turn_of(&self, found: &Edges, index: usize, name: &str, point: &BodyPoint, side: Extreme, along: Vec3) -> std::result::Result<Vec3, Status> {
        let b = self.state.bodies.get(found.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let back = mat_inverse(&found.frame).ok_or_else(|| Status::lost("its occurrence flattens it"))?;
        let inward = |way: Vec3| apply_vector(&back, if side == Extreme::High { way } else { -way });
        let none = || {
            Status::Unmeasurable(format!(
                "edge `{name}` isn't a circle or an arc, and has no outermost point along the direction measured, where it turns back"
            ))
        };
        let curve = b.body.edge_curve(index).ok_or_else(none)?;
        let mut way = inward(along);
        // The side is the one it was picked on, however its view is turned since (#36404).
        if let Some(picked) = point.extreme_along.map(Vec3::from) {
            match curve.turn_side(way, inward(picked)).ok_or_else(none)? {
                std::cmp::Ordering::Greater => {}
                std::cmp::Ordering::Less => way = -way,
                std::cmp::Ordering::Equal => {
                    return Err(Status::Unmeasurable(format!(
                        "edge `{name}`'s outermost point was picked along a direction square to the one measured now: neither side of it is that point"
                    )));
                }
            }
        }
        curve.farthest_turn(way).map(|at| apply_point(&found.frame, at)).ok_or_else(none)
    }

    /// Whether the outermost point `point` names is still one of its edge: its one circle's, or, of
    /// another curved edge in one piece, a point it still turns back at along the direction it was
    /// picked along (#28319).
    fn finds_extreme(&mut self, point: &BodyPoint, side: Extreme) -> bool {
        let Some(name) = point.edges.first() else { return false };
        let edge = ModelEdge { body: point.body.clone(), origin_feature: point.origin_feature, name: name.clone(), path: point.path.clone() };
        let Ok(found) = self.edges(&edge) else { return false };
        if self.exact_circle(&found).is_some() {
            return true;
        }
        match (found.pieces.as_slice(), found.whole, point.extreme_along) {
            (&[(index, _)], true, Some(picked)) => self.turn_of(&found, index, name, point, side, picked.into()).is_ok(),
            _ => false,
        }
    }

    /// The cylinder `face` lies on (or the pieces it was cut into, all on one cylinder), with every
    /// face of the body on that cylinder.
    fn on_cylinder(&mut self, face: &ModelFace) -> std::result::Result<OnCylinder, Status> {
        let (on, first) = self.on_surface(face, "cylinder", |c| if let Curved::Cylinder(c) = c { Some(*c) } else { None })?;
        let axis = apply_vector(&on.frame, first.axis).normalized().ok_or_else(|| Status::lost("its occurrence flattens it"))?;
        let cylinder = Cylinder { origin: apply_point(&on.frame, first.origin), axis, radius: first.radius };
        Ok(OnCylinder { cylinder, local_cylinder: first, body: on.body, frame: on.frame, faces: on.faces, tol: on.tol, exact: on.exact })
    }

    /// The curved surface `face` lies on (or the pieces it was cut into, all on one), with every
    /// face of the body on it: `kind` reads the surface wanted off it, and a face on no such
    /// surface isn't a `noun`.
    fn on_surface<T>(&mut self, face: &ModelFace, noun: &str, kind: impl Fn(&Curved) -> Option<T>) -> std::result::Result<(OnSurface, T), Status> {
        let (i, frame) = self.body(&face.body, face.origin_feature, &face.path)?;
        let state = Arc::clone(&self.state);
        let b = state.bodies.get(i).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let (found, exact) = faces_named(b, &face.name);
        let curved = self.curved.entry(i).or_insert_with(|| curved_of(b));
        let on = |f: &usize| curved.get(*f).copied().flatten();
        let isnt = || Status::Unmeasurable(format!("face `{}` isn't a {noun}", face.name));
        let first = match found.first() {
            None => return Err(self.lost_face(i, &face.name)),
            Some(f) => on(f).ok_or_else(isnt)?,
        };
        let wanted = kind(&first).ok_or_else(isnt)?;
        let tol = surface_tolerance(b);
        if !found.iter().all(|f| on(f).is_some_and(|c| first.same(&c, tol))) {
            return Err(Status::Ambiguous(face_candidates(b, &found)));
        }
        let faces = (0..curved.len()).filter(|f| on(f).is_some_and(|c| first.same(&c, tol))).collect();
        Ok((OnSurface { body: i, frame, faces, tol, exact }, wanted))
    }

    /// A sphere's size on the view through `basis`: its diameter when the body's faces on it are
    /// the whole sphere ([`rim`] finds none), else its radius, read on the arc of its contour in
    /// this view that lies on them ([`contour_on`]). Its points are its centre and that arc's start,
    /// middle and end, as a radial dimension's are; a whole sphere's arc is its whole contour.
    fn sphere(&mut self, face: &ModelFace, basis: &Plane) -> std::result::Result<Found, Status> {
        let (on, sphere) = self.on_surface(face, "sphere", |c| if let Curved::Sphere(s) = c { Some(*s) } else { None })?;
        let state = Arc::clone(&self.state);
        let b = state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        // The contour is read in the body's own frame, where its faces and edges are.
        let flattens = || Status::lost("its occurrence flattens it");
        let to_body = mat_inverse(&on.frame).ok_or_else(flattens)?;
        let seen = Plane::new(sphere.center, apply_vector(&to_body, basis.x), apply_vector(&to_body, basis.y)).ok_or_else(flattens)?;
        let rim = rim(b, &on.faces);
        let (label, value, (start, sweep)) = if rim.is_empty() {
            (LabelKind::SphericalDiameter, 2.0 * sphere.radius, (0.0, TAU))
        } else {
            let arc = contour_on(b, &seen, &sphere, &on.faces, &rim)?.ok_or_else(|| {
                Status::Unmeasurable(format!("face `{}`'s contour in this view isn't on it: the view sees its rim, not its radius", face.name))
            })?;
            (LabelKind::SphericalRadius, sphere.radius, arc)
        };
        let at = |angle: f64| apply_point(&on.frame, sphere.contour_point(&seen, angle));
        let points = vec![apply_point(&on.frame, sphere.center), at(start), at(start + sweep / 2.0), at(start + sweep)];
        let measured = Measured { value, foreshortened: false };
        Ok(Found { label: Some(label), ..Found::new(measured, points, on.exact) })
    }

    /// The radius of the tube of the torus `face` lies on, on the view through `basis`, which must
    /// be square to the torus's axis: there the tube shows as a circle on each side of the axis
    /// ([`Torus::tube_centres`]), and the radius is read on the longest arc of either that lies on
    /// the body's faces on the torus ([`circle_on`]); the first side wins a tie. Its points are
    /// that circle's centre and the arc's start, middle and end, as a radial dimension's are.
    fn torus(&mut self, face: &ModelFace, basis: &Plane) -> std::result::Result<Found, Status> {
        let (on, torus) =
            self.on_surface(face, "rounded edge of a round part (a torus)", |c| if let Curved::Torus(t) = c { Some(*t) } else { None })?;
        let state = Arc::clone(&self.state);
        let b = state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        // The outline is read in the body's own frame, where its faces and edges are.
        let flattens = || Status::lost("its occurrence flattens it");
        let to_body = mat_inverse(&on.frame).ok_or_else(flattens)?;
        let seen = Plane::new(torus.center, apply_vector(&to_body, basis.x), apply_vector(&to_body, basis.y)).ok_or_else(flattens)?;
        let centres = torus.tube_centres(&seen).map_err(|e| Status::Unmeasurable(e.0.to_string()))?;
        let rim = rim(b, &on.faces);
        let mut best: Option<(Vec3, (f64, f64))> = None;
        for centre in centres {
            if let Some(arc) = circle_on(b, &seen, centre, torus.minor, &on.faces, &rim, "rounded edge")?
                && best.is_none_or(|(_, (_, most))| arc.1 > most + SAME_ANGLE)
            {
                best = Some((centre, arc));
            }
        }
        let (centre, (start, sweep)) = best.ok_or_else(|| {
            Status::Unmeasurable(format!("face `{}`'s outline in this view isn't on it: the view sees its rim, not its radius", face.name))
        })?;
        let at = |angle: f64| apply_point(&on.frame, torus.tube_point(centre, &seen, angle));
        let points = vec![apply_point(&on.frame, centre), at(start), at(start + sweep / 2.0), at(start + sweep)];
        let measured = Measured { value: torus.minor, foreshortened: false };
        Ok(Found::new(measured, points, on.exact))
    }

    /// The included angle of the cone `face` lies on, between its two silhouettes on the view through
    /// `basis`: both must lie on the body's faces on that cone ([`ray_on`]), so half a cone is
    /// refused. Its points are each silhouette's piece on them, from the end nearer the apex, as an
    /// angle's two edges are.
    fn cone(&mut self, face: &ModelFace, basis: &Plane) -> std::result::Result<Found, Status> {
        let (on, cone) = self.on_surface(face, "cone", |c| if let Curved::Cone(c) = c { Some(*c) } else { None })?;
        let state = Arc::clone(&self.state);
        let b = state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        // The silhouettes are read in the body's own frame, where its faces and edges are.
        let flattens = || Status::lost("its occurrence flattens it");
        let to_body = mat_inverse(&on.frame).ok_or_else(flattens)?;
        let seen = Plane::new(cone.apex, apply_vector(&to_body, basis.x), apply_vector(&to_body, basis.y)).ok_or_else(flattens)?;
        let (sides, foreshortened) = cone.silhouettes(&seen).map_err(|e| Status::Unmeasurable(e.0.to_string()))?;
        let bounds = b.body.exact_bounds().map_err(|e| Status::Unmeasurable(e.to_string()))?;
        // Every point of the body is within this of the apex.
        let reach = cone.apex.dist(bounds.center()) + bounds.size().len() / 2.0;
        let rim = rim(b, &on.faces);
        let mut points = Vec::with_capacity(4);
        for way in sides {
            let (near, far) = ray_on(b, cone.apex, cone.axis, way, reach, &on.faces, &rim)?.ok_or_else(|| {
                Status::Unmeasurable(format!("face `{}` isn't a whole cone in this view: one of its silhouettes isn't on it", face.name))
            })?;
            points.extend([near, far].map(|t| apply_point(&on.frame, cone.apex + way * t)));
        }
        let measured = Measured { value: 2.0 * cone.half_angle, foreshortened };
        Ok(Found::new(measured, points, on.exact))
    }

    /// The diameter of the whole cylinder `face` lies on, between its two silhouettes on the view
    /// through `basis`: both must lie on the body's faces on that cylinder, so a fillet's quarter
    /// round is refused. Its points are the silhouettes' ends.
    fn cylinder(&mut self, face: &ModelFace, basis: &Plane) -> std::result::Result<Found, Status> {
        let on = self.on_cylinder(face)?;
        let side = measure::silhouette_side(basis, on.cylinder.axis).map_err(|e| Status::Unmeasurable(e.0.to_string()))?;
        let b = self.state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        if !(on.sees(b, side)? && on.sees(b, -side)?) {
            return Err(Status::Unmeasurable(format!(
                "face `{}` isn't a whole cylinder in this view: one of its silhouettes isn't on it (give an arc's radius)",
                face.name
            )));
        }
        let measured = Measured { value: 2.0 * on.cylinder.radius, foreshortened: false };
        let span = on.axial_span(b)?;
        Ok(Found::new(measured, [on.ends(side, span), on.ends(-side, span)].concat(), on.exact))
    }

    /// The distance between silhouettes `a` and `b` on the view through `basis`, each on its
    /// cylinder's faces. Its points are the two silhouettes' ends, `a`'s first.
    fn silhouettes(&mut self, a: &Silhouette, b: &Silhouette, direction: LinearDirection, basis: &Plane) -> std::result::Result<Found, Status> {
        let (on_a, on_b) = (self.on_cylinder(&a.face)?, self.on_cylinder(&b.face)?);
        let between = measure::between_silhouettes(basis, &on_a.cylinder, a.side, &on_b.cylinder, b.side, direction);
        let (measured, [way_a, way_b]) = between.map_err(|e| Status::Unmeasurable(e.0.to_string()))?;
        let mut points = Vec::with_capacity(4);
        for (on, way, s) in [(&on_a, way_a, a), (&on_b, way_b, b)] {
            let body = self.state.bodies.get(on.body).ok_or_else(|| Status::lost("its body no longer exists"))?;
            if !on.sees(body, way)? {
                let side = if s.side == SilhouetteSide::Near { "near" } else { "far" };
                return Err(Status::Unmeasurable(format!("face `{}`'s {side} silhouette in this view isn't on it", s.face.name)));
            }
            points.extend(on.ends(way, on.axial_span(body)?));
        }
        Ok(Found::new(measured, points, on_a.exact && on_b.exact))
    }

    /// The flat face `face` names, or the pieces it was cut into, all on one oriented plane. A face
    /// split on purpose (Split Face) is separate faces, so its pieces are listed and none is chosen.
    fn on_plane(&mut self, face: &ModelFace) -> std::result::Result<OnPlane, Status> {
        let (i, frame) = self.body(&face.body, face.origin_feature, &face.path)?;
        let state = Arc::clone(&self.state);
        let b = state.bodies.get(i).ok_or_else(|| Status::lost("its body no longer exists"))?;
        let (found, exact) = faces_named(b, &face.name);
        let Some(first) = found.first() else { return Err(self.lost_face(i, &face.name)) };
        let plane = b.body.planar_face(*first).ok_or_else(|| Status::Unmeasurable(format!("face `{}` isn't flat", face.name)))?;
        if self.doc.coplanar_pieces(b, &found, |_| true).is_err() {
            return Err(Status::Ambiguous(face_candidates(b, &found)));
        }
        let normal = apply_vector(&frame, plane.normal()).normalized().ok_or_else(|| Status::lost("its occurrence flattens it"))?;
        Ok(OnPlane { origin: apply_point(&frame, plane.origin), normal, body: i, frame, faces: found, exact })
    }

    /// The distance between faces `a` and `b` on the view through `basis`. A round bounds it at a
    /// tangent square to the direction measured. Measured aligned, that direction is a flat face's
    /// normal. Its points are each face's ends on the view, `a`'s first. A sphere contributes the
    /// same tangent point twice, as a cylinder's tangent does when projected end-on.
    fn faces(&mut self, a: &ModelFace, b: &ModelFace, direction: LinearDirection, basis: &Plane) -> std::result::Result<Found, Status> {
        let (on_a, on_b) = (self.bound(a)?, self.bound(b)?);
        let along = match (direction, &on_a, &on_b) {
            (LinearDirection::Aligned, Bound::Flat(flat), _) | (LinearDirection::Aligned, _, Bound::Flat(flat)) => flat.normal,
            (LinearDirection::Aligned, _, _) => {
                let both_cylinders = matches!((&on_a, &on_b), (Bound::Round(_), Bound::Round(_)));
                let faces = if both_cylinders { "cylinders" } else { "curved" };
                return Err(Status::Unmeasurable(format!("both faces are {faces}: give the direction to measure their tangents along")));
            }
            (direction, _, _) => {
                let on_view = measure::axis(direction, Vec2::X).map_err(|e| Status::Unmeasurable(e.0.to_string()))?;
                basis.x * on_view.x + basis.y * on_view.y
            }
        };
        let (a_side, a_points) = on_a.side(&on_b, along, true, a, basis, &self.state)?;
        let (b_side, b_points) = on_b.side(&on_a, along, false, b, basis, &self.state)?;
        let measured = measure::between_faces(basis, a_side, b_side, direction).map_err(|e| Status::Unmeasurable(e.0.to_string()))?;
        Ok(Found::new(measured, [a_points, b_points].concat(), on_a.exact() && on_b.exact()))
    }

    /// The flat face `face` names, or its outside round surface. Every face of the body on that
    /// surface must face out, so the tangent cannot come from a cavity.
    fn bound(&mut self, face: &ModelFace) -> std::result::Result<Bound, Status> {
        let isnt = || Status::Unmeasurable(format!("face `{}` isn't flat or on the outside of a cylinder, cone, sphere or torus", face.name));
        match self.on_plane(face) {
            Ok(flat) => return Ok(Bound::Flat(flat)),
            Err(Status::Unmeasurable(_)) => {}
            Err(other) => return Err(other),
        }
        let bound = match self.on_cylinder(face) {
            Ok(round) => Bound::Round(round),
            Err(Status::Unmeasurable(_)) => match self.on_surface(face, "sphere", |c| if let Curved::Sphere(s) = c { Some(*s) } else { None }) {
                Ok((on, sphere)) => Bound::Sphere(on, sphere),
                Err(Status::Unmeasurable(_)) => match self.on_surface(face, "torus", |c| if let Curved::Torus(t) = c { Some(*t) } else { None }) {
                    Ok((on, torus)) => Bound::Torus(on, torus),
                    Err(Status::Unmeasurable(_)) => {
                        let (on, cone) = self
                            .on_surface(face, "cone", |c| if let Curved::Cone(c) = c { Some(*c) } else { None })
                            .map_err(|e| if matches!(e, Status::Unmeasurable(_)) { isnt() } else { e })?;
                        Bound::Cone(on, cone)
                    }
                    Err(other) => return Err(other),
                },
                Err(other) => return Err(other),
            },
            Err(other) => return Err(other),
        };
        let (body, faces) = match &bound {
            Bound::Round(on) => (on.body, &on.faces),
            Bound::Sphere(on, _) | Bound::Torus(on, _) | Bound::Cone(on, _) => (on.body, &on.faces),
            Bound::Flat(_) => return Ok(bound),
        };
        let b = self.state.bodies.get(body).ok_or_else(|| Status::lost("its body no longer exists"))?;
        if faces.is_empty() || !faces.iter().all(|f| b.body.face_sense(*f) == Some(true)) {
            return Err(isnt());
        }
        Ok(bound)
    }
}

/// The direction in the design's frame that a dimension measured along `direction` on the view
/// through `basis` runs: the view's width or height, or the direction given on it, as a unit
/// direction on the view. `None` for one measured aligned, which runs from point to point, or a
/// direction of no length.
pub fn along_view(basis: &Plane, direction: LinearDirection) -> Option<Vec3> {
    if matches!(direction, LinearDirection::Aligned) {
        return None;
    }
    let on_view = measure::axis(direction, Vec2::X).ok()?;
    Some(basis.dir_to_world(on_view))
}

/// How far `b`'s exact box, placed by `frame`, reaches along `axis`, a direction of the design's
/// frame (any length), by solidcore's `extent_along`. Tight when `axis` runs along the body's own axes.
fn body_extent(b: &ModelBody, frame: &Mat, axis: [f64; 3]) -> Result<f64> {
    let bounds = b.body.exact_bounds().map_err(|e| DocError::Invalid(e.to_string()))?;
    solidcraft_kernel::affine::extent_along(bounds.min.into(), bounds.max.into(), frame, axis).map_err(axis_refusal)
}

/// How far body `b`, placed by `frame`, reaches along the view through `basis`: along its height
/// when `vertical`, else its width. Exact: from the body's exact box when the axis runs along one
/// of the body's own axes (the box is tight there), else from the exact box of the body turned so
/// that the view's width runs along X and its height along Y: a plate turned in the model and
/// drawn square to it has a box that is loose along the view's axes.
fn body_extent_in_view(b: &ModelBody, frame: &Mat, basis: &Plane, vertical: bool) -> Result<f64> {
    let axis: [f64; 3] = (if vertical { basis.y } else { basis.x }).into();
    if solidcraft_kernel::affine::along_own_axes(frame, axis).map_err(axis_refusal)? {
        return body_extent(b, frame, axis);
    }
    // Rows: the view's width, height and normal, so the turn takes the design's frame to the view's.
    let rows = [basis.x, basis.y, basis.normal()];
    let column = |c: usize| {
        let at = |v: Vec3| [v.x, v.y, v.z][c];
        [at(rows[0]), at(rows[1]), at(rows[2]), 0.0]
    };
    let turn: Mat = [column(0), column(1), column(2), [0.0, 0.0, 0.0, 1.0]];
    let turned = solidcraft_kernel::transform_matrix(&b.body, crate::mat_mul(&turn, frame)).map_err(|e| DocError::Invalid(e.to_string()))?;
    let bounds = turned.exact_bounds().map_err(|e| DocError::Invalid(e.to_string()))?;
    let extent = if vertical { bounds.max.y - bounds.min.y } else { bounds.max.x - bounds.min.x };
    if extent.is_finite() { Ok(extent) } else { Err(axis_refusal(solidcraft_kernel::affine::AxisRefusal::NotFinite)) }
}

/// The refusal of one of solidcore's axis ops, in the words of a dimension on a view.
fn axis_refusal(why: solidcraft_kernel::affine::AxisRefusal) -> DocError {
    use solidcraft_kernel::affine::AxisRefusal;
    DocError::Invalid(
        match why {
            AxisRefusal::ZeroAxis => "the view's axis is zero",
            AxisRefusal::FlatMap => "the occurrence its body is placed through flattens it",
            AxisRefusal::NotFinite => "the body's box is not finite",
            AxisRefusal::NoKernel => "this build has no geometry kernel",
        }
        .into(),
    )
}

/// The faces of `b` that `name` finds: the ones with that name, else the pieces of it; and whether
/// it found one face by exact history.
pub fn faces_named(b: &ModelBody, name: &str) -> (Vec<usize>, bool) {
    let named: Vec<usize> = (0..b.body.face_count()).filter(|f| face_has_name(b, *f, name)).collect();
    match named.as_slice() {
        [f] => {
            let exact = face_name_exact(b, *f);
            (named, exact)
        }
        [] => (faces_with_stem(b, name), false),
        _ => (named, false),
    }
}

/// `faces` of `b`, as candidates.
fn face_candidates(b: &ModelBody, faces: &[usize]) -> Vec<Candidate> {
    faces.iter().take(MAX_CANDIDATES).map(|f| Candidate::Face { body: b.name.clone(), index: *f }).collect()
}

/// The cylinder, sphere or cone each face of `b` lies on, by face; `None` for a face of another
/// surface.
fn curved_of(b: &ModelBody) -> Vec<Option<Curved>> {
    (0..b.body.face_count())
        .map(|f| match face_surface(&b.body, f) {
            Some(FaceSurface::Cylinder { origin, axis, radius }) => Some(Curved::Cylinder(Cylinder { origin, axis: Vec3::from(axis), radius })),
            Some(FaceSurface::Sphere { center, radius }) => Some(Curved::Sphere(Sphere { center, radius })),
            Some(FaceSurface::Cone { apex, axis, half_angle }) => Some(Curved::Cone(Cone { apex, axis: Vec3::from(axis), half_angle })),
            Some(FaceSurface::Torus { center, axis, major, minor }) => Some(Curved::Torus(Torus { center, axis: Vec3::from(axis), major, minor })),
            _ => None,
        })
        .collect()
}

/// How near two surfaces of `b` must be to be one: the kernel's own tolerance for two faces on a
/// common cylinder, taken for a sphere's centre and radius too.
fn surface_tolerance(b: &ModelBody) -> f64 {
    (b.body.size() * 1e-7).max(1e-9) * 10.0
}

/// Whether edge `e` of `b` runs along one straight line, whatever curve the body keeps it as: the
/// straight side of a loft's section is a spline there (#39050). The kernel's exact answer, from the
/// curve's own control points, never its mesh. Every reference that takes a straight edge asks this.
fn is_straight(b: &ModelBody, e: usize) -> bool {
    // A body another kernel holds says that its edge is a line, but gives no record for the rest.
    b.body.edge_exact(e).is_some_and(|edge| matches!(edge.curve, Curve::Line { .. }) || solidcraft_kernel::datum::edge_line(&b.body, e).is_ok())
}

/// The two ends of edge `e` of `b`, placed by `frame`, when it is straight ([`is_straight`]):
/// exactly, its record's two vertices, never its mesh. A line of a virtual sharp and a midpoint read
/// it alike.
fn straight_ends(b: &ModelBody, e: usize, frame: &Mat) -> Option<[Vec3; 2]> {
    is_straight(b, e).then_some(())?;
    let vertex = |v: u32| usize::try_from(v).ok().and_then(|v| b.body.vertex_point(v)).map(|p| apply_point(frame, p));
    let [Some(start), Some(end)] = b.body.topology().edge_vertices(e)?.map(vertex) else { return None };
    Some([start, end])
}

/// The other round end of the slot that arc edge `edge` of `b` is one end of, and the slot's centre in
/// the body's frame (#38838): a boundary of one face that is two equal arcs joined by two straight
/// edges, the same after half a turn about its centre. Read from the exact edges, never the mesh.
fn slot_of(b: &ModelBody, edge: usize) -> Option<(usize, Vec3)> {
    let (arc, topology, tol) = (edge_circle(&b.body, edge)?, b.body.topology(), surface_tolerance(b));
    let straight = |e: usize| b.body.edge_exact(e).is_some_and(|e| matches!(e.curve, Curve::Line { .. }));
    let middle = |e: usize| solidcraft_kernel::datum::point_along_edge(&b.body, e, 0.5).ok().map(|at| at.0);
    let rings = topology.edge_faces(edge).into_iter().filter_map(|f| topology.face_edge_loops(f)).flatten();
    rings.filter(|ring| ring.len() == 4).find_map(|ring| {
        let at = ring.iter().position(|(e, _)| usize::try_from(*e) == Ok(edge))?;
        let after = |k: usize| ring.get((at + k) % 4).and_then(|(e, _)| usize::try_from(*e).ok());
        let (side, other, back) = (after(1)?, after(2)?, after(3)?);
        let far = edge_circle(&b.body, other).filter(|_| straight(side) && straight(back))?;
        let equal = (far.radius - arc.radius).abs() <= tol && (far.angle - arc.angle).abs() <= 1e-6;
        // Half a turn takes one arc onto the other, not a sideways copy of it (a bent band's ends).
        let centre = arc.center.lerp(far.center, 0.5);
        let turned = middle(edge)?.lerp(middle(other)?, 0.5).dist(centre) <= tol;
        (equal && turned && far.center.dist(arc.center) > tol).then_some((other, centre))
    })
}

/// The edges where `faces` of `b` meet a face that isn't one of them, or meet none (a free edge),
/// each once. None when the faces close up on their own, as a whole sphere's do: its seam's and
/// its poles' uses are all its own. Read off the record's topology, so exact.
fn rim(b: &ModelBody, faces: &[usize]) -> Vec<usize> {
    let topology = b.body.topology();
    let edges = faces.iter().filter_map(|f| topology.face_edge_loops(*f)).flatten().flatten();
    let bounds = |e: &usize| topology.edge_uses(*e).is_some_and(|mut uses| uses.len() < 2 || uses.any(|u| !faces.contains(&(u.face as usize))));
    let mut rim: Vec<usize> = edges.map(|(edge, _)| edge as usize).filter(bounds).collect();
    rim.sort_unstable();
    rim.dedup();
    rim
}

/// The most rim edges [`contour_on`] reads a sphere's contour across: past it, the faces are too
/// broken up to read a radius off.
const MAX_RIM_EDGES: usize = 128;
/// Cuts closer than this round the contour (radians) are one.
const SAME_ANGLE: f64 = 1e-9;

/// The one edge of `on` that `pick` names, or why there isn't one.
fn one_edge(pick: &EdgePick, on: &[(usize, usize)]) -> Result<(usize, usize)> {
    match on {
        [one] => Ok(*one),
        [] => Err(DocError::Invalid(format!("no edge at {}", at(pick)))),
        several => Err(DocError::Invalid(format!("{} is on {} edges: give a point inside one edge, or its body and index", at(pick), several.len()))),
    }
}

/// A circle whose axis is within this (the sine of the angle) of square to the view is seen
/// edge-on: its ellipse is then under a millionth of its diameter wide, which the Dimension tool's
/// pick already reads as a line on the sheet.
const EDGE_ON: f64 = 1e-6;

/// An open arc may be foreshortened but must not collapse to a line. A full rim keeps
/// the existing face-on rule, even if only part of it is visible.
fn open_arc_for_mark(arc: &EdgeCircle, frame: &Mat, basis: &Plane) -> Option<(Vec3, [f64; 2])> {
    let (centre, axis) = solidcraft_kernel::affine::placed_axis(frame, &crate::IDENTITY, arc.center.into(), Vec3::from(arc.axis).into()).ok()?;
    let radii = cad_geom::circle_points::projected_arc_radii(axis.into(), arc.angle, arc.radius, basis, SAME_ANGLE, EDGE_ON)?;
    Some((centre.into(), radii))
}

/// The longest arc of `sphere`'s contour on the view `seen` (both in `b`'s own frame) that lies on
/// `faces` of `b`: its start angle and its sweep, or `None` when none does. The contour is cut where
/// it crosses the faces' rim `rim` (the kernel's `outline_cuts`: one call for every rim edge, each
/// cut exact on the surface across it). Between two cuts it is all on the faces or all off them, so
/// one point classification at its middle (exact, SMLib's) decides, and pieces on them next to each
/// other join.
fn contour_on(b: &ModelBody, seen: &Plane, sphere: &Sphere, faces: &[usize], rim: &[usize]) -> std::result::Result<Option<(f64, f64)>, Status> {
    circle_on(b, seen, sphere.center, sphere.radius, faces, rim, "sphere")
}

/// How far from a face's surface and trim a point of an outline's circle still lies on it (mm).
const ON_FACE: f64 = 1e-6;

/// [`contour_on`] for any circle of an outline that lies flat on the view `seen`, about `centre`
/// with `radius` (in `b`'s own frame): a sphere's contour, or the circle a torus's tube shows.
/// `noun` names the surface in a refusal.
fn circle_on(
    b: &ModelBody,
    seen: &Plane,
    centre: Vec3,
    radius: f64,
    faces: &[usize],
    rim: &[usize],
    noun: &str,
) -> std::result::Result<Option<(f64, f64)>, Status> {
    let sphere = &Sphere { center: centre, radius };
    if rim.len() > MAX_RIM_EDGES {
        return Err(Status::Unmeasurable(format!("the {noun}'s faces end at more than {MAX_RIM_EDGES} edges: give a radius another way")));
    }
    // The contour as a circle in its own axes about the centre, so a cut's parameter is the angle
    // `Sphere::contour_point` turns.
    let frame = Frame { origin: sphere.center.into(), x_axis: seen.x.into(), y_axis: seen.y.into() };
    let contour = Curve::Circle { frame, radius: sphere.radius };
    let crossed = b
        .body
        .outline_cuts(faces, &contour, [0.0, TAU], sphere.center, seen.normal())
        .map_err(|why| Status::Unmeasurable(format!("the {noun}'s faces end at an edge that doesn't read ({why}): give a radius another way")))?;
    let mut cuts: Vec<f64> = crossed.into_iter().map(|t| t.rem_euclid(TAU)).collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() <= SAME_ANGLE);
    // Each cut to the next round, the last back to the first; no cut leaves the whole contour.
    let arcs: Vec<(f64, f64)> = match cuts.as_slice() {
        [] => vec![(0.0, TAU)],
        [one] => vec![(*one, TAU)],
        _ => cuts.iter().zip(cuts.iter().cycle().skip(1)).map(|(a, b)| (*a, (b - a).rem_euclid(TAU))).collect(),
    };
    let mut pieces = Vec::with_capacity(arcs.len());
    for (start, sweep) in arcs.into_iter().filter(|(_, sweep)| *sweep > SAME_ANGLE) {
        // On one of `faces`, not just on the body: a circle a torus's tube shows can run along
        // another face's boundary where the torus was cut away, with no cut on it to end it.
        let middle = sphere.contour_point(seen, start + sweep / 2.0);
        let class = b.body.classify_point(middle).map_err(|e| Status::Unmeasurable(e.to_string()))?;
        let on =
            class == PointClass::OnBoundary && faces.iter().any(|&face| b.body.point_lies_on_face(face, middle, ON_FACE).ok().flatten().is_some());
        pieces.push((start, sweep, on));
    }
    Ok(longest_run(&pieces, true))
}

/// The longest run of `pieces` (each a start, a length, and whether it lies on the faces) on the
/// faces, the pieces next to each other joined: its start and its length. `round`, the pieces go
/// once round a full turn, so runs are counted round from a piece off the faces and none is split
/// at the list's end; with none off, the faces hold the whole turn.
fn longest_run(pieces: &[(f64, f64, bool)], round: bool) -> Option<(f64, f64)> {
    let from = match pieces.iter().position(|(_, _, on)| !on) {
        Some(off) if round => off,
        None if round => return pieces.first().map(|(start, _, _)| (*start, TAU)),
        _ => 0,
    };
    let (mut longest, mut run): (Option<(f64, f64)>, Option<(f64, f64)>) = (None, None);
    for (start, length, on) in pieces[from..].iter().chain(&pieces[..from]) {
        run = if *on { Some(run.map_or((*start, *length), |(at, so_far)| (at, so_far + length))) } else { None };
        if let Some((_, so_far)) = run
            && longest.is_none_or(|(_, most)| so_far > most)
        {
            longest = run;
        }
    }
    longest
}

/// The longest piece of the ray from `apex` along the unit `way` (both in `b`'s own frame, `way`
/// a side of the cone along `axis`), out to `reach`, that lies on `faces` of `b`: how far from the
/// apex it starts and ends, or `None` when none does. Cut as [`contour_on`] cuts a sphere's
/// contour, where the ray crosses the faces' rim `rim`, with one point classification at each
/// piece's middle.
fn ray_on(
    b: &ModelBody,
    apex: Vec3,
    axis: Vec3,
    way: Vec3,
    reach: f64,
    faces: &[usize],
    rim: &[usize],
) -> std::result::Result<Option<(f64, f64)>, Status> {
    if rim.len() > MAX_RIM_EDGES {
        return Err(Status::Unmeasurable(format!("the cone's faces end at more than {MAX_RIM_EDGES} edges: give its angle another way")));
    }
    // The ray lies in the plane of the axis and the ray; as a line from the apex one unit along
    // the ray, a cut's parameter is its distance from the apex.
    let normal = way.cross(axis).normalized().ok_or_else(|| Status::Unmeasurable("the cone's silhouette runs along its axis".into()))?;
    let ray = Curve::Line { start: apex.into(), end: (apex + way).into() };
    let crossed = b
        .body
        .outline_cuts(faces, &ray, [0.0, reach], apex, normal)
        .map_err(|why| Status::Unmeasurable(format!("the cone's faces end at an edge that doesn't read ({why}): give its angle another way")))?;
    let mut cuts = vec![0.0, reach];
    cuts.extend(crossed.into_iter().filter(|t| *t > 0.0 && *t < reach));
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() <= SAME_ANGLE * reach);
    let mut pieces = Vec::with_capacity(cuts.len());
    for pair in cuts.windows(2) {
        let (start, length) = (pair[0], pair[1] - pair[0]);
        let class = b.body.classify_point(apex + way * (start + length / 2.0)).map_err(|e| Status::Unmeasurable(e.to_string()))?;
        pieces.push((start, length, class == PointClass::OnBoundary));
    }
    Ok(longest_run(&pieces, false).map(|(start, length)| (start, start + length)))
}

/// The nearest start and furthest end along `apex + t * way` (`0..reach`) among stretches whose
/// midpoint lies on one of `faces` of body `b`, cut in the plane through `apex` with normal
/// `normal`.
#[allow(clippy::too_many_arguments)]
fn ray_span_on_faces(
    b: &ModelBody,
    apex: Vec3,
    way: Vec3,
    normal: Vec3,
    reach: f64,
    faces: &[usize],
    rim: &[usize],
    tol: f64,
) -> std::result::Result<Option<(f64, f64)>, Status> {
    if rim.len() > MAX_RIM_EDGES {
        return Err(Status::Unmeasurable(format!("the cone's faces end at more than {MAX_RIM_EDGES} edges: give its angle another way")));
    }
    let ray = Curve::Line { start: apex.into(), end: (apex + way).into() };
    let crossed = b
        .body
        .outline_cuts(faces, &ray, [0.0, reach], apex, normal)
        .map_err(|why| Status::Unmeasurable(format!("the cone's faces end at an edge that doesn't read ({why}): give its angle another way")))?;
    let mut cuts = vec![0.0, reach];
    cuts.extend(crossed.into_iter().filter(|t| *t > 0.0 && *t < reach));
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() <= SAME_ANGLE * reach);
    let mut span: Option<(f64, f64)> = None;
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if !(end - start > SAME_ANGLE * reach) {
            continue;
        }
        let mid = apex + way * ((start + end) * 0.5);
        if faces.iter().any(|&f| b.body.point_lies_on_face(f, mid, tol).is_ok_and(|p| p.is_some())) {
            span = Some(match span {
                Some((lo, hi)) => (lo.min(start), hi.max(end)),
                None => (start, end),
            });
        }
    }
    Ok(span)
}

/// What a dimension of `kind` reads, where the kind says: `None` for a chain, which shows its
/// members', and for a sphere, whose measure says (SØ or SR).
fn label_of(kind: &DimensionKind) -> Option<LabelKind> {
    match kind {
        DimensionKind::Angle { .. } | DimensionKind::Cone { .. } | DimensionKind::CentreAngle { .. } => Some(LabelKind::Angle),
        DimensionKind::Radial { diameter: false, .. }
        | DimensionKind::Pitch { diameter: false, .. }
        | DimensionKind::FlatRadial { diameter: false, .. }
        | DimensionKind::Torus { .. } => Some(LabelKind::Radius),
        DimensionKind::Radial { diameter: true, .. }
        | DimensionKind::Pitch { diameter: true, .. }
        | DimensionKind::FlatRadial { diameter: true, .. }
        | DimensionKind::Cylinder { .. } => Some(LabelKind::Diameter),
        DimensionKind::Chain { .. } | DimensionKind::Baseline { .. } | DimensionKind::Ordinate { .. } | DimensionKind::Sphere { .. } => None,
        DimensionKind::Linear { .. }
        | DimensionKind::Length { .. }
        | DimensionKind::Silhouettes { .. }
        | DimensionKind::Faces { .. }
        | DimensionKind::Centres { .. }
        | DimensionKind::FlatDistance { .. }
        | DimensionKind::FlatLength { .. } => Some(LabelKind::Length),
    }
}

fn label_prefix(kind: LabelKind) -> &'static str {
    match kind {
        LabelKind::Length | LabelKind::Angle => "",
        LabelKind::Radius => "R",
        LabelKind::Diameter => DIAMETER_SIGN,
        LabelKind::SphericalRadius => "SR",
        LabelKind::SphericalDiameter => SPHERICAL_DIAMETER,
    }
}

/// Whether `plus` and `minus` represent a symmetric ± tolerance (`plus == minus > 0`).
fn is_symmetric(plus: f64, minus: f64) -> bool {
    plus > 0.0 && (plus - minus).abs() <= 1e-12 * plus.abs().max(1.0)
}

/// The fewest decimal places in `0..=MAX_DECIMALS` needed to keep `display_val` within 1e-9 relative.
fn needed_decimals(display_val: f64) -> u8 {
    if !display_val.is_finite() {
        return 0;
    }
    let abs = display_val.abs();
    let tol = 1e-9 * abs.max(1.0);
    for p in 0..=MAX_DECIMALS {
        let factor = 10_f64.det_powi(i32::from(p));
        let rounded = (abs * factor).round() / factor;
        if (abs - rounded).abs() <= tol {
            return p;
        }
    }
    MAX_DECIMALS
}

/// Splits a valid `override_text` containing a single `{value}` token into `(before, after)`.
fn split_single_value_template(text: &str) -> Option<(String, String)> {
    let pieces = text_pieces(text).ok()?;
    let pos = pieces.iter().position(|p| *p == TextPiece::Value)?;
    if pieces[pos + 1..].contains(&TextPiece::Value) {
        return None;
    }
    let collect = |slice: &[TextPiece]| -> String {
        slice
            .iter()
            .filter_map(|p| match p {
                TextPiece::Words(w) => Some(w.as_str()),
                TextPiece::Value => None,
            })
            .collect()
    };
    Some((collect(&pieces[..pos]), collect(&pieces[pos + 1..])))
}

/// `text` as a dimension in `role` shows it: an auxiliary one in parentheses (ISO 129-1); an exact
/// one's box is drawn round it on paper.
pub fn in_role(role: DimensionRole, text: String) -> String {
    match role {
        DimensionRole::Auxiliary => format!("({text})"),
        DimensionRole::Normal | DimensionRole::Exact => text,
    }
}

/// Formats `d`'s displayed text with `shown`, the tolerance it shows, an optional structured ISO
/// 129-1 tolerance layout, and any warnings from `measured` and `label` in `units`. `after` is what
/// follows its `bare` number, the unit's sign ([`unit_after`]): it stands once, after a numeric
/// tolerance (`80 ±0.1 mm`) and before a fit (`80 mm H7`). A tolerance's own numbers are in
/// `tolerance_number`.
fn resolve_display(
    d: &Dimension,
    shown: Option<&DimensionTolerance>,
    measured: Option<Measured>,
    label: Option<LabelKind>,
    bare: Option<&str>,
    after: &str,
    units: &str,
    format: LengthFormat,
    tolerance_number: NumberFormat,
) -> (Option<String>, Option<ResolvedTolerance>, Vec<String>) {
    let number = bare.map(|bare| format!("{bare}{after}"));
    let number = number.as_deref();
    let plain_fallback = || d.override_text.as_deref().map_or_else(|| number.map(str::to_string), |t| Some(text_shown(t, number)));
    let (Some(m), Some(kind), Some(num_str), Some(tol)) = (measured, label, bare, shown) else {
        return (plain_fallback(), None, Vec::new());
    };
    if d.override_text.as_deref().is_some_and(|t| !text_shows_value(t)) {
        return (d.override_text.clone(), None, Vec::new());
    }
    let is_angle = kind == LabelKind::Angle;
    let unit = if is_angle { "deg" } else { units };
    let expr_kind = if is_angle { expr::Kind::Angle } else { expr::Kind::Length };
    let display_scale = if is_angle { 180.0 / PI } else { unit_scale(units).0 };
    let prefix = label_prefix(kind);
    let suffix = if is_angle { "°" } else { "" };
    let wrap_override = |core: &str| match d.override_text.as_deref() {
        Some(tpl) => text_shown(tpl, Some(core)),
        None => core.to_string(),
    };
    let mut warnings = Vec::new();
    match tol {
        DimensionTolerance::Fit { fit } => {
            let core = format!("{num_str}{after} {fit}");
            (Some(wrap_override(&core)), Some(ResolvedTolerance::Inline(fit.clone())), warnings)
        }
        DimensionTolerance::PlusMinus { plus, minus } => {
            let decimals = if is_angle { d.decimals } else { nominal_places(m.value, units, d.decimals, format) };
            let tol_decimals = tolerance_places(decimals, [*plus, *minus], display_scale);
            let style =
                DimensionStyle { unit: unit.into(), number: tolerance_number, decimals, tolerance_decimals: tol_decimals, repeat: Repeat::Times };
            let tol_enum = if is_symmetric(*plus, *minus) {
                Tolerance::Symmetric { deviation: *plus }
            } else {
                Tolerance::Deviations { upper: *plus, lower: -*minus }
            };
            let value = DimensionValue {
                nominal: m.value,
                kind: expr_kind,
                tolerance: tol_enum,
                presentation: TolerancePresentation::Deviations,
                role: Role::Normal,
                indicator: None,
                count: 1,
                not_to_scale: false,
            };
            let Ok(formatted) = format_dimension(&value, &style) else {
                return (plain_fallback(), None, warnings);
            };
            // A length written as a fraction is read from the fraction, not from the decimal the
            // number formatter rounded (#27833): 3.937 in at sixteenths reads 3 15/16.
            let fraction = if is_angle { None } else { fraction_shown_mm(m.value, units, format) };
            let outside = match fraction {
                Some(shown) => shown_leaves_tolerance(m.value, shown, *plus, -*minus),
                None => formatted.warnings.contains(&DimensionWarning::RoundingOutsideTolerance),
            };
            if outside {
                warnings.push("rounding the dimension value puts the unrounded measurement outside its tolerance".into());
            }
            match formatted.tolerance {
                ToleranceText::Symmetric(sym) => {
                    let sym = format!("{sym}{suffix}{after}");
                    let core = format!("{num_str} {sym}");
                    (Some(wrap_override(&core)), Some(ResolvedTolerance::Inline(sym)), warnings)
                }
                ToleranceText::Stacked { upper, lower } => {
                    let upper = if upper == "0" { upper } else { format!("{upper}{suffix}") };
                    let lower = if lower == "0" { lower } else { format!("{lower}{suffix}") };
                    let core = format!("{num_str} {upper}/{lower}{after}");
                    match d.override_text.as_deref() {
                        Some(tpl) => match split_single_value_template(tpl) {
                            Some((pre, post)) => (
                                Some(format!("{pre}{core}{post}")),
                                Some(ResolvedTolerance::Stacked { before: format!("{pre}{num_str}"), upper, lower, after: format!("{after}{post}") }),
                                warnings,
                            ),
                            None => (Some(text_shown(tpl, Some(&core))), None, warnings),
                        },
                        None => (
                            Some(core),
                            Some(ResolvedTolerance::Stacked { before: num_str.to_string(), upper, lower, after: after.to_string() }),
                            warnings,
                        ),
                    }
                }
                _ => (plain_fallback(), None, warnings),
            }
        }
        DimensionTolerance::Limits { upper, lower } => {
            let tol_decimals = tolerance_places(d.decimals, [*upper, *lower], display_scale);
            let style = DimensionStyle {
                unit: unit.into(),
                number: tolerance_number,
                decimals: d.decimals,
                tolerance_decimals: tol_decimals,
                repeat: Repeat::Times,
            };
            let Ok((upper_str, lower_str)) = format_limits_pair(*upper, *lower, expr_kind, &style) else {
                return (plain_fallback(), None, warnings);
            };
            let upper_s = format!("{upper_str}{suffix}");
            let lower_s = format!("{lower_str}{suffix}");
            let core = format!("{prefix}{upper_s}/{prefix}{lower_s}{after}");
            match d.override_text.as_deref() {
                Some(tpl) => match split_single_value_template(tpl) {
                    Some((pre, post)) => (
                        Some(format!("{pre}{core}{post}")),
                        Some(ResolvedTolerance::Limits {
                            before: format!("{pre}{prefix}"),
                            upper: upper_s,
                            lower: lower_s,
                            after: format!("{after}{post}"),
                        }),
                        warnings,
                    ),
                    None => (Some(text_shown(tpl, Some(&core))), None, warnings),
                },
                None => (
                    Some(core),
                    Some(ResolvedTolerance::Limits { before: prefix.to_string(), upper: upper_s, lower: lower_s, after: after.to_string() }),
                    warnings,
                ),
            }
        }
    }
}

/// Two faces' unit directions are one surface's past this cosine: a cylinder's axes, a cone's axes
/// and, as the cosine of their difference, a cone's half-angles ([`Curved::same`]).
const SAME_WAY: f64 = 1.0 - 1e-9;

/// Whether two cylinders are one: parallel axes, on one line, and one radius, to `tol` (the
/// kernel's own condition for faces on a common cylinder).
fn same_cylinder(a: &Cylinder, b: &Cylinder, tol: f64) -> bool {
    let off = b.origin - a.origin;
    a.axis.dot(b.axis).abs() > SAME_WAY && (a.radius - b.radius).abs() < tol && (off - a.axis * off.dot(a.axis)).len() < tol
}

/// The edges of `body` that meet at the vertex at `p` (in the body's own frame), read from the
/// exact geometry: a vertex is there when its point, or the exact end of an edge it bounds, lies
/// within `tol` of `p` or within the vertex's own tolerance. An imported vertex can sit off the
/// ends of its edges' curves by up to that tolerance, so `p` can be any of them; every edge that
/// uses the vertex is then at the corner, whichever end was given. Also says whether one of those
/// points lies within `tol` itself, not only within a vertex's tolerance.
fn edges_at_vertex(body: &solidcraft_kernel::Body, p: Vec3, tol: f64) -> (Vec<usize>, bool) {
    let topology = body.topology();
    let edges = body.edge_count();
    let ends = |e: usize| -> Option<[(u32, Vec3); 2]> {
        let [a, b] = topology.edge_vertices(e)?;
        let curve = body.edge_curve(e)?;
        let [t0, t1] = curve.interval();
        let (s, t) = (curve.point(t0)?, curve.point(t1)?);
        // Which curve end is which vertex: the nearer, so a reversed edge is read right too.
        let (pa, pb) = (body.vertex_point(a as usize)?, body.vertex_point(b as usize)?);
        Some(if s.dist(pa) + t.dist(pb) <= s.dist(pb) + t.dist(pa) { [(a, s), (b, t)] } else { [(a, t), (b, s)] })
    };
    let near = |v: u32, q: Vec3| q.dist(p) <= tol.max(body.vertex_tolerance(v as usize).unwrap_or(0.0));
    let mut exact = false;
    let mut here: Vec<u32> = Vec::new();
    let points = (0..body.vertex_count())
        .filter_map(|v| Some((u32::try_from(v).ok()?, body.vertex_point(v)?)))
        .chain((0..edges).flat_map(|e| ends(e).into_iter().flatten()));
    for (v, q) in points {
        if near(v, q) {
            exact |= q.dist(p) <= tol;
            if !here.contains(&v) {
                here.push(v);
            }
        }
    }
    let at = (0..edges).filter(|e| topology.edge_vertices(*e).is_some_and(|[a, b]| here.contains(&a) || here.contains(&b))).collect();
    (at, exact)
}

/// The vertices of `body` at an end of one of `edges` (an edge, or its pieces) that are the end of
/// no other edge, each once, from the body's topology: where that edge ends alone. A closed
/// edge's one vertex is both its ends, and a joint between two pieces is the end of both, so
/// neither counts.
fn lone_vertices(body: &solidcraft_kernel::Body, edges: &[usize]) -> Vec<usize> {
    let topology = body.topology();
    let ends_at = |v: u32| -> usize {
        (0..topology.edge_count()).filter_map(|e| topology.edge_vertices(e)).map(|[a, b]| usize::from(a == v) + usize::from(b == v)).sum()
    };
    let mut lone: Vec<u32> = Vec::new();
    for v in edges.iter().filter_map(|e| topology.edge_vertices(*e)).flatten() {
        if ends_at(v) == 1 && !lone.contains(&v) {
            lone.push(v);
        }
    }
    lone.into_iter().filter_map(|v| usize::try_from(v).ok()).collect()
}

/// Whether round edges `a` and `b` of one body lie on one circle, within the body's `tol`.
fn on_one_circle(a: &EdgeCircle, b: &EdgeCircle, tol: f64) -> bool {
    let circle = |c: &EdgeCircle| -> ([f64; 3], [f64; 3], f64) { (c.center.into(), Vec3::from(c.axis).into(), c.radius) };
    cad_geom::cylinder::circles_coincide(circle(a), circle(b), tol)
}

/// The edges of `body` that run on from `edges`, which lie on `circle`, end to end round that same
/// circle: each shares a vertex with one of them or with another that does, by the body's topology.
/// An arc of the circle across a gap shares none, so it isn't one of them.
fn runs_on(body: &solidcraft_kernel::Body, edges: &[usize], circle: &EdgeCircle, tol: f64) -> Vec<usize> {
    let topology = body.topology();
    let mut seen: BTreeSet<usize> = edges.iter().copied().collect();
    let mut ends: BTreeSet<u32> = edges.iter().filter_map(|&e| topology.edge_vertices(e)).flatten().collect();
    let mut on = Vec::new();
    loop {
        let before = on.len();
        for e in 0..topology.edge_count() {
            let Some([a, b]) = topology.edge_vertices(e) else { continue };
            if !(ends.contains(&a) || ends.contains(&b)) || !seen.insert(e) {
                continue;
            }
            if edge_circle(body, e).is_some_and(|c| on_one_circle(circle, &c, tol)) {
                on.push(e);
                ends.extend([a, b]);
            }
        }
        if on.len() == before {
            return on;
        }
    }
}

/// One command's picks on the bodies placed through one occurrence path. Each body's place is
/// worked out once, and only the body picked has its edge names worked out.
struct Picker<'a> {
    doc: &'a Document,
    state: Arc<ModelState>,
    path: &'a [u64],
    /// Each body's frame in the design's, by its index in `state`; `None` for a mesh body or one
    /// the path doesn't place.
    placed: BTreeMap<usize, Option<Mat>>,
}

impl<'a> Picker<'a> {
    fn new(doc: &'a Document, model: &Model, path: &'a [u64]) -> Picker<'a> {
        Picker { doc, state: model.state(), path, placed: BTreeMap::new() }
    }

    /// Body `i`'s frame in the design's, worked out on first use; `None` for a mesh body, which has
    /// no edges to pick, or one the path doesn't place.
    fn placed(&mut self, i: usize) -> Option<Mat> {
        let (state, doc, path) = (&self.state, self.doc, self.path);
        *self.placed.entry(i).or_insert_with(|| {
            let b = state.bodies.get(i).filter(|b| !b.body.is_mesh())?;
            doc.body_frame_at(b, path).ok()
        })
    }

    /// The edge `pick` names: its body's index and its own.
    fn edge(&mut self, pick: &EdgePick) -> Result<(usize, usize)> {
        let on = self.edges_on(pick, &|_| true)?;
        one_edge(pick, &on)
    }

    /// Every edge at `pick`, with edges of bodies `drawn` turns away set aside when an edge of a
    /// drawn body is there too (#25952). When none there are drawn, every edge stays. The drawn
    /// bodies are looked through first, so a hidden body's edge through the point never keeps a
    /// drawn curve's from being found.
    fn edges_drawn(&mut self, pick: &EdgePick, drawn: impl Fn(&str) -> bool) -> Result<Vec<(usize, usize)>> {
        let state = Arc::clone(&self.state);
        let shown = self.edges_on(pick, &|i| state.bodies.get(i).is_some_and(|b| drawn(&b.name)))?;
        if shown.is_empty() { self.edges_on(pick, &|_| true) } else { Ok(shown) }
    }

    /// Every edge `pick` can name on the bodies `keep` takes: each body's index and the edge's own.
    fn edges_on(&mut self, pick: &EdgePick, keep: &dyn Fn(usize) -> bool) -> Result<Vec<(usize, usize)>> {
        Ok(match pick {
            EdgePick::Index { body, index } => {
                let b = self.named(body, "edge")?;
                let count = self.state.bodies.get(b).map_or(0, |b| b.body.edge_count());
                require(*index < count, || format!("body `{body}` has no edge {index}"))?;
                if keep(b) { vec![(b, *index)] } else { Vec::new() }
            }
            EdgePick::Point(p) => {
                // Measured on each edge's exact curve. A point read off a drawn edge lies on a chord
                // of it, off the curve by up to the chord tolerance the body is drawn to, so the
                // edges that near are looked for when none passes through the point itself. Which of
                // several is meant isn't decided by which is nearer: the middle of a hole's chord can
                // lie on the rim of the pin in it. The caller refuses them all.
                let (mut on, mut near) = (Vec::new(), Vec::new());
                let on_it = point_tolerance(*p);
                for i in (0..self.state.bodies.len()).filter(|i| keep(*i)) {
                    let Some(back) = self.placed(i).and_then(|frame| mat_inverse(&frame)) else { continue };
                    let Some(b) = self.state.bodies.get(i) else { continue };
                    for (e, off) in b.body.edges_within(apply_point(&back, *p), b.display_tol().max(on_it))? {
                        if off <= on_it { on.push((i, e)) } else { near.push((i, e)) }
                    }
                }
                if on.is_empty() { near } else { on }
            }
        })
    }

    /// The one body called `body` that the path places here, for a pick of its `what` (edge or
    /// face) by index. A mesh body placed here is refused as one, with the way out (#41170).
    fn named(&mut self, body: &str, what: &str) -> Result<usize> {
        let named: Vec<usize> = (0..self.state.bodies.len()).filter(|i| self.state.bodies.get(*i).is_some_and(|b| b.name == *body)).collect();
        let placed: Vec<usize> = named.iter().copied().filter(|i| self.placed(*i).is_some()).collect();
        let mesh_here = |i: &usize| self.state.bodies.get(*i).is_some_and(|b| b.body.is_mesh() && self.doc.body_frame_at(b, self.path).is_ok());
        match placed.as_slice() {
            [b] => Ok(*b),
            [] if named.iter().any(mesh_here) => Err(DocError::Invalid(format!(
                "`{body}` is a mesh body, which has no edges or faces to pick; use Convert Mesh to make it a solid first"
            ))),
            [] => Err(DocError::Invalid(format!("no body `{body}` with edges is placed here"))),
            _ => Err(DocError::Invalid(format!("more than one body is called `{body}`: give a point on the {what}"))),
        }
    }

    /// The face `pick` names: its body's index and its own. A point prefers faces it actually lies
    /// on (exact B-rep geometry, tightest tolerance first) over another body that is merely within
    /// its 5 % pick reach, keeping the 5 % fallback ([`face_index_at`]) only when the point is off
    /// every face (#28793).
    fn face(&mut self, pick: &EdgePick) -> Result<(usize, usize)> {
        let on: Vec<(usize, usize)> = match pick {
            EdgePick::Index { body, index } => {
                let b = self.named(body, "face")?;
                let count = self.state.bodies.get(b).map_or(0, |b| b.body.face_count());
                require(*index < count, || format!("body `{body}` has no {}", crate::face_numbers::face(*index)))?;
                vec![(b, *index)]
            }
            EdgePick::Point(p) => {
                let bodies: Vec<_> = self
                    .state
                    .bodies
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| !b.body.is_mesh())
                    .filter_map(|(i, b)| {
                        let frame = self.doc.body_frame_at(b, self.path).ok()?;
                        let back = mat_inverse(&frame)?;
                        Some((i, b, apply_point(&back, *p)))
                    })
                    .collect();
                let exact_tol = point_tolerance(*p);
                let ref_size = bodies.iter().map(|(_, b, _)| b.body.size()).fold(0.0_f64, f64::max);
                let reach = (ref_size * 1e-4 + 1e-9).max(exact_tol);
                let mut hits: Vec<(usize, usize, f64)> = Vec::new();
                for &(i, b, local) in &bodies {
                    if let Ok(near) = b.body.faces_within(local, reach.min(pick_tolerance(b))) {
                        hits.extend(near.into_iter().map(|(f, d)| (i, f, d)));
                    }
                }
                if !hits.is_empty() {
                    let best = hits.iter().map(|(_, _, d)| *d).fold(f64::INFINITY, f64::min);
                    hits.into_iter().filter(|(_, _, d)| *d <= best + exact_tol).map(|(i, f, _)| (i, f)).collect()
                } else {
                    bodies.into_iter().filter_map(|(i, b, local)| face_index_at(b, local).map(|f| (i, f))).collect()
                }
            }
        };
        match on.as_slice() {
            [one] => Ok(*one),
            [] => Err(DocError::Invalid(format!("no face at {}", at(pick)))),
            several => Err(DocError::Invalid(format!("{} is on {} faces: give its body and index", at(pick), several.len()))),
        }
    }

    /// The bodies with a corner at `p`, each with its edges that end there; [`Picker::corner_among`]
    /// takes the one corner. Bodies `drawn` turns away are set aside when another body at `p` is
    /// drawn, so a corner two bodies share is the one the view draws (#25952). When none of the
    /// bodies there are drawn, every body stays. Either way, the bodies given are all drawn, or
    /// none is.
    fn corners_at(&mut self, p: Vec3, drawn: impl Fn(&str) -> bool) -> Vec<(usize, Vec<usize>)> {
        let mut found: Vec<(usize, Vec<usize>, bool)> = Vec::new();
        for i in 0..self.state.bodies.len() {
            if self.placed(i).is_none() {
                continue;
            }
            let Some(b) = self.state.bodies.get(i) else { continue };
            let Some(back) = self.doc.body_frame_at(b, self.path).ok().and_then(|frame| mat_inverse(&frame)) else { continue };
            let (edges, exact) = edges_at_vertex(&b.body, apply_point(&back, p), point_tolerance(p));
            if !edges.is_empty() {
                found.push((i, edges, exact));
            }
        }
        // A body whose corner is at `p` itself wins over one that reaches it only through an
        // imported vertex's tolerance: a separate body can sit that close to it.
        if found.iter().any(|(_, _, exact)| *exact) {
            found.retain(|(_, _, exact)| *exact);
        }
        let mut found: Vec<(usize, Vec<usize>)> = found.into_iter().map(|(i, edges, _)| (i, edges)).collect();
        // After the exact corner has won: a body the view does not draw does not make that corner
        // ambiguous. If the view draws none of them, they all stay, and the caller names the hidden one.
        let shown: Vec<_> = found.iter().filter(|(i, _)| self.state.bodies.get(*i).is_some_and(|b| drawn(&b.name))).cloned().collect();
        if !shown.is_empty() {
            found = shown;
        }
        found
    }

    /// The corner at `p` among `found`, the bodies with a corner there ([`Picker::corners_at`]):
    /// the body whose edges end there, and those edges; `None` when no edge of any body ends there.
    fn corner_among(&self, p: Vec3, mut found: Vec<(usize, Vec<usize>)>) -> Result<Option<(usize, Vec<usize>)>> {
        let corner = at(&EdgePick::Point(p));
        // The end of one open edge that no other edge reaches is a corner too: where a revolved
        // face closes on its axis (#30320). A closed edge's one vertex is only where it starts.
        let open = |body: usize, edge: usize| {
            let b = self.state.bodies.get(body);
            b.and_then(|b| b.body.topology().edge_vertices(edge)).is_some_and(|[start, end]| start != end)
        };
        match found.pop() {
            Some(_) if !found.is_empty() => Err(DocError::Invalid(format!("{corner} is a corner of more than one body: give its edges"))),
            Some((body, edges)) if (2..=MAX_VERTEX_EDGES).contains(&edges.len()) => Ok(Some((body, edges))),
            Some((body, edges)) if matches!(edges.as_slice(), [e] if open(body, *e)) => Ok(Some((body, edges))),
            Some((_, edges)) => Err(DocError::Invalid(format!(
                "{corner} is the end of {} edges: a corner is where 2 to {MAX_VERTEX_EDGES} edges meet, or where one edge ends alone",
                edges.len()
            ))),
            None => Ok(None),
        }
    }

    /// Body `body`'s edge `edge` is a circle or an arc, read from the exact curve ([`edge_circle`]) as
    /// its centre is ([`Lookup::centre`]): a circle held as a spline too, such as where a countersink
    /// meets its bore (#22308).
    fn round(&mut self, body: usize, edge: usize) -> Result<()> {
        let round = self.state.bodies.get(body).is_some_and(|b| edge_circle(&b.body, edge).is_some());
        require(round, || format!("edge {edge} isn't a circle or an arc: a centre is a circle's or an arc's"))
    }

    /// Body `body`'s `edges` meet at one point.
    fn meeting(&mut self, body: usize, edges: &[usize]) -> Result<()> {
        let b = self.placed(body).zip(self.state.bodies.get(body));
        let ends: Vec<[Vec3; 2]> = b
            .map(|(frame, b)| edges.iter().filter_map(|e| own_ends(b, *e)).map(|ends| ends.map(|p| apply_point(&frame, p))).collect())
            .unwrap_or_default();
        match shared_ends(&ends).len() {
            1 => Ok(()),
            0 => Err(DocError::Invalid("the corner's edges don't meet".into())),
            n => Err(DocError::Invalid(format!("the corner's edges meet at {n} points: give the corner as a point"))),
        }
    }

    /// Body `body`'s `edges` as a reference names them: the body's name, the feature that made
    /// it, and each edge's persistent name: where the point it was picked at is given, by the
    /// sketch line under it ([`crate::merged_side_names::named_by_line_at`]).
    fn names(&self, body: usize, edges: &[(usize, Option<Vec3>)]) -> Result<(String, u64, Vec<String>)> {
        let b = self.state.bodies.get(body).ok_or_else(|| DocError::Invalid("the body picked no longer exists".into()))?;
        let named = BodyEdges::new(b);
        let names = edges.iter().map(|(e, at)| {
            let name = named.name(*e).ok_or_else(|| DocError::Invalid(format!("edge {e} has no name")))?;
            Ok(at.and_then(|at| self.on_body(b, at)).map_or_else(|| name.into(), |p| crate::merged_side_names::named_by_line_at(b, name, p)))
        });
        Ok((b.name.clone(), b.feature, names.collect::<Result<_>>()?))
    }

    /// The name of face `face` of `b`, which `pick` picks, as [`Picker::names`] names an edge.
    fn face_name(&self, b: &ModelBody, face: usize, pick: &EdgePick) -> Option<String> {
        match pick.point().and_then(|at| self.on_body(b, at)) {
            Some(p) => b.picked_face_name(face, p),
            None => face_names(b).get(face).filter(|n| !n.is_empty()).cloned(),
        }
    }

    /// `at`, a point in the design's frame, in the own coordinates of `b`.
    fn on_body(&self, b: &ModelBody, at: Vec3) -> Option<Vec3> {
        Some(apply_point(&crate::mat_inverse(&self.doc.body_frame_at(b, self.path).ok()?)?, at))
    }
}

/// A pick, for a message.
fn at(pick: &EdgePick) -> String {
    match pick {
        EdgePick::Point(p) => format!("[{}, {}, {}]", p.x, p.y, p.z),
        EdgePick::Index { body, index } => format!("edge {index} of `{body}`"),
    }
}

/// The pieces a name found, as candidates.
pub(super) fn edge_candidates(body: &str, found: &Edges) -> Vec<Candidate> {
    found.pieces.iter().take(MAX_CANDIDATES).map(|(index, _)| Candidate::Edge { body: body.to_string(), index: *index }).collect()
}

/// The angle between two lines, from `between` (from one's direction to the other's, 0 to π): the
/// smaller one, whichever way the kernel runs each edge, or on its `other_side` π minus it.
fn between_lines(between: f64, other_side: bool) -> f64 {
    let smaller = between.min(PI - between);
    if other_side { PI - smaller } else { smaller }
}

/// One edge's arcs as one arc: its radius, and its centre, start, middle and end. The kernel gives a
/// whole circle as two halves. `None` unless every piece is an arc of one circle.
fn one_arc(segs: &[Seg2]) -> Option<(f64, [Vec2; 4])> {
    let &Seg2::Arc { center, radius, start, .. } = segs.first()? else { return None };
    let mut sweep = 0.0;
    for seg in segs {
        let &Seg2::Arc { center: c, radius: r, sweep: s, .. } = seg else { return None };
        if c.dist(center) > radius * 1e-9 || (r - radius).abs() > radius * 1e-9 {
            return None;
        }
        sweep += s;
    }
    let arc = Seg2::Arc { center, radius, start, sweep };
    Some((radius, [center, arc.start(), arc.mid(), arc.end()]))
}

/// The centre of the one circle every one of `pieces` lies on: `None` if they aren't on one circle.
/// A polyline that is straight: its line. Fitted to a drawing view's projected polyline, which
/// has no edge curve.
fn as_line(pts: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let (a, b) = (*pts.first()?, *pts.last()?);
    let d = (b - a).normalized()?;
    let len = (b - a).len();
    pts.iter().all(|p| p.dist_to_segment(a, b) <= len * 1e-6 + 1e-9).then_some((a, d))
}

/// A polyline on a circle: (centre, unit normal, radius). Fitted to a drawing view's projected
/// polyline, which has no edge curve.
fn as_circle(pts: &[Vec3]) -> Option<(Vec3, Vec3, f64)> {
    let n = pts.len();
    if n < 4 {
        return None;
    }
    let (a, b, c) = (*pts.first()?, *pts.get(n / 3)?, *pts.get(2 * n / 3)?);
    let (ab, ac) = (b - a, c - a);
    let nrm = ab.cross(ac);
    let l2 = nrm.len2();
    if l2 < 1e-24 {
        return None;
    }
    // Circumcentre of abc.
    let centre = a + (nrm.cross(ab) * ac.len2() + ac.cross(nrm) * ab.len2()) * (1.0 / (2.0 * l2));
    let r = (a - centre).len();
    let unit = nrm.normalized()?;
    pts.iter()
        .all(|p| ((*p - centre).len() - r).abs() <= r * 1e-3 + 1e-6 && (*p - centre).dot(unit).abs() <= r * 1e-3 + 1e-6)
        .then_some((centre, unit, r))
}

/// The circle is read from all their points together ([`as_circle`], four at least), since a short
/// arc's three points are too few to read one from alone, and every point lies on it, in its plane.
/// Two points could be a chord, so a piece needs three.
fn one_circle(pieces: &[(usize, Vec<Vec3>)]) -> Option<Vec3> {
    if pieces.iter().any(|(_, line)| line.len() < 3) {
        return None;
    }
    let points: Vec<Vec3> = pieces.iter().flat_map(|(_, line)| line.iter().copied()).collect();
    let (centre, normal, radius) = as_circle(&points)?;
    let tol = radius * 1e-6;
    let on = |p: &Vec3| ((*p - centre).len() - radius).abs() <= tol && (*p - centre).dot(normal).abs() <= tol;
    points.iter().all(on).then_some(centre)
}

/// A straight polyline's ends.
fn straight(line: &[Vec3]) -> Option<[Vec3; 2]> {
    as_line(line)?;
    Some([*line.first()?, *line.last()?])
}

#[cfg(test)]
#[path = "dimension_tests.rs"]
mod tests;
