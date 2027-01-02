//! The certificate of the goldens rows whose only change under the lazy UV trim's raise
//! (`topology::edgeuse::p3::trim_raise_distance`) and the corner fix's cover
//! (`topology::face::p2`) is a moved tolerance: for each moved edge or vertex tolerance `n`
//! (it was `o`), `g <= B <= n`, with `n < o` or the raise certified as below.
//!
//! [`ROWS`] holds, one line per case, the moved output values (unit, case, `[key, index, o,
//! n]`, the mechanical diff of the two goldens) and the moved entities (`[body, "e"|"v",
//! index, o, n]`, the edges and vertices of the B-reps the runner hands to [`super::written`]
//! whose tolerance differs between the two kernels, matched by entity, never by value). Here
//! each moved output value is checked against the case's output (to the bit, but for a mass
//! property or a tolerance whose last digits moved, which is certified as the run gives it:
//! [`with_the_runs_numbers`]) and must be the `o -> n` of a moved entity or an [`OTHER`] entry (a value that moved with them: rounding,
//! a box padded by a tolerance, a refit trim, a face domain bound to its trims; each class a
//! check), and each moved entity's tolerance must be `n` and certify:
//! - an edge: `B` is [`trim_image_gap_bound`] of each of its UV trims, a proved upper bound on
//!   the Hausdorff distance between the edge curve and the trim's image on its face (so on the
//!   true gap `g`); on a face of the edge where it holds no UV trim, `B` is the proved bound
//!   ([`curve_face_gap_bound_within`]) on the distance from its curve to the face's surface
//!   (a UV trim that is a line is enclosed as its NURB, the segment between its two control
//!   points, which is the line's geometry up to the slack [`line_evaluation_slack`] bounds,
//!   added to `B`; see `use_bound`);
//! - a vertex: its point is within `n` of the end of every edge curve that ends there, the
//!   evaluation's error bound (`Curve::point_error_bound`, from the curve's data) and the
//!   distance's rounding counted against it.
//!
//! Trust base: the enclosures are the kernel's (`trim_image_gap_bound`,
//! `curve_face_gap_bound_within`, `line_evaluation_slack`, `plane_uv_lipschitz`,
//! `Curve::point_error_bound`), which the stitch cover (`topology::edgeuse::p3`) also raises
//! with; this checks that each final tolerance covers its bounds on the final body, not those
//! enclosures themselves (their own tests do).
//!
//! So every lowered tolerance still covers what it is the tolerance for, and it is lower than
//! before: a tighter tolerance that is still valid.
//!
//! A raised tolerance (`n > o`: the corner fix's `keep_trim_covered` in
//! `topology::face::p2`, or `trim_raise_distance` raising a refit trim's edge to a proved
//! bound past twice upstream's distance) must cover the same way, and the old one must not have: for an edge
//! one of its trims' `B` exceeds `o` (the raise was needed for the enclosure; `B` is an upper
//! bound, so this argues rather than proves that `o` was short), for a vertex `o` does not
//! cover an edge end that `n` does. One raise is upstream's margin instead, in the units and
//! numbers [`VERTEX_MARGIN`] pins: a vertex at twice its gap to its edge uses' starts, padded
//! by the kernel's `GAP_REMEASURE_ULPS`, to the bit (`topology::face::p3`'s UV trim gaps, which the stitch reaches while it edits since
//! WR-732's retirement, #18934), still covering every end ([`vertex_is_twice_its_end_gap`]).

use solidcore::curve::curve::p2::CurveKind;
use solidcore::curve::curve::Curve;
use solidcore::kernel::Kernel;
use solidcore::math::Point3;
use solidcore::nurbs::b_spline_curve::ControlPointForm;
use solidcore::nurbs::math::CPoint;
use solidcore::query::curve_surface_gap::{
    clamped_trim_gap_bound, crv_on_surf_trim_gap_bound, curve_face_gap_bound_within,
    line_evaluation_slack, plane_uv_lipschitz, trim_image_gap_bound, uv_line_slack_on_surface,
};
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

use crate::case::repo_root;
use crate::CaseContext;

/// The moved values of each case whose moved values are all tolerances (positive; lowered,
/// or raised to cover a trim's proved bound) and whose output changed nowhere else.
/// `blend.fillet_executive_p3`'s `corner3x2-union-overhang-corner-edges6-13-r1` keeps its row
/// with the entities of today's topology: reading an ellipse point's angle at its nearest point
/// (`curve::ellipse::p2::foot_angle`, tangency-labs/solidcraft#24194) gives it the topology
/// main's own run already has on macOS, whose vertex numbering differs from main's on Linux:
/// edge 51's ends, vertices 44 and 46 (values 79 and 83) in main's Linux run, are 43 and 45
/// (values 75 and 79), matched here by hand. Value 83 is then another vertex's,
/// 4.0000000000555115e-5 in main's macOS run and in this one alike, so not a moved tolerance.
/// Edge 51 is raised past the old tolerance, a [`DROP_MARGIN`] raise.
/// The former `brep_mirror` mat0076 and mat0094 rows described a transformed
/// image. These transformations now refuse before publishing that image.
/// Their tolerance deltas are therefore no longer comparable: the recorded
/// body is the original input. The mirror runner's refusal regression checks
/// the complete serialized source record instead, including its tolerances.
const ROWS: &str = include_str!("trim_tolerance_rows.jsonl");

/// The moved edges (and vertices) this certificate does not certify yet, one per line: unit,
/// case, body, edge index (`v` and the index for a vertex, accepted only when its old
/// tolerance did not cover its edge ends either), class, (diagnostic only, never part of a
/// proof) a dense-sampling estimate of the edge's largest trim gap, and its new tolerance
/// (checked bit for bit for a `loose-raise`, [`open_tolerance`]; diagnostic otherwise).
/// Classes:
/// - `UNCOVERED`: the sampled gap of one of the edge's trims exceeds the new (and the old)
///   tolerance: an open defect, the tolerance does not cover that trim either way (the 27
///   there were before now keep upstream's tolerance or are raised to cover; left:
///   `topology.brep_p10`'s `gen0026` edges 20 and 33, [`DROP_MARGIN`] raises whose trim
///   on another face, edge use 78 on face 3 and 86 on face 4, is enclosed at 1.675e-5, past
///   both tolerances, on main's read as well: #20906);
/// - `rounding-bound`: a vertex of `primitive.api_primitives`' `gen1157`, about 8e8 from
///   the origin, where the evaluation's own error bound at that
///   scale exceeds what the tolerance can show: its edge ends evaluate onto its point, but
///   their curves' error bounds (1.4e-5 to 2.4e-5 a coordinate, times `sqrt 3`) exceed both
///   tolerances;
/// - `invalid-input`: a vertex of `gen0195`, whose input holds a non-finite coordinate
///   (`y = -inf`), so no tolerance covers its edge ends with their error bounds;
/// - `no-estimate`: the trim's image could not be sampled;
/// - `line-trim`: a lowered edge with a UV trim that is a line on a B-spline surface, whose
///   enclosure on any surface ([`uv_line_slack_on_surface`]: the line's own rounding moves its
///   parameter, carried to the surface by the net's bound rather than a plane's
///   [`plane_uv_lipschitz`]) is past both tolerances, its other trims enclosed within the new
///   tolerance (`topology.brep_local_operation`'s `fc0000`, `fc0006`, `fc0008` and `fc0025`:
///   edge 89, lowered to 1e-5, the line's `B` 6.4e-3, its other trim's 4.1e-8);
/// - `loose-raise`: the one class a raise may be open in: an edge raised to the kernel's
///   bound of a trim at the raise, where that bound is loose (its reparametrisation off the
///   correspondence over a short stretch, #19784's trim 3), so this test's enclosure of the
///   trims as kept shows none past the old tolerance; every enclosed trim is within the new
///   one, and a line trim on a B-spline surface stays open as in `line-trim`. No edge is in
///   it now. The edge of `Solids/nurb_fillet.smb` this class held, raised to 1.7e-3
///   (`topology.brep_local_operation`'s four `fc` cases, edge 93; `topology.brep_mirror`'s
///   `mat0019`, `mat0049` and `mat0094`, edge 46), is lowered to about 1e-5 by the drop's
///   curve-knot rule (tangency-labs/solidcraft#22201) and certified. The last one,
///   `topology.brep_local_operation`'s `gen0014` edge 2, raised to 8.9e-5, is lowered to 1e-5
///   with its vertices 2 and 3 and certified since the offset's trim extension changed
///   (tangency-labs/solidcraft#32498);
/// - `face-bound-loose`: an edge whose B-rep keeps no UV trim, whose face-gap enclosure
///   exceeds the new tolerance.
/// - `blend-surface`: an edge with a trim on a procedural blend surface, which has no exact
///   NURBS net, so no enclosure (`fillet_executive_p3`'s coons, bottle and letter-g cases;
///   the sampled gaps, over every trim of the edge, at most 50 % of the new tolerance);
/// - `not-enclosed`: a lowered edge with a trim whose bound is not enclosed (no proof either
///   way: nothing shows the bound is exceeded), its other trims enclosed within the new
///   tolerance (tangency-labs/solidcraft#21987). No lowered edge of these rows is in it now:
///   the seven there were (`topology.brep_local_operation`'s `fc0000`, `fc0006`, `fc0008` and
///   `fc0025` edge 73, `topology.brep_mirror`'s `mat0094` edge 26, `topology.brep_p2`'s
///   `refine_cci_f7_plane_b_uv` edges 26 and 47, each a UV line on a B-spline face) are
///   certified by the any-surface line enclosure lowered edges use since #21301. The class is
///   read by `kept_trim_rows` for its rows' kept trims (`heal.heal_data_p3`'s two
///   `r0.02_0.03` `s60` cones, edges 1 and 5, tolerance 1e-5) and by
///   `operand_trim_rows`' `local_operation_bodies_are_certified` for its cases' trims (none
///   now), [`not_enclosed_entries`];
///
/// The test requires the uncertified edges to be exactly these, so an entry that becomes
/// certified (or a new failure) shows up.
const OPEN: &str = include_str!("trim_tolerance_open.tsv");

/// The edges raised by `SetUVTrimCurve`'s margin (`topology::edgeuse::p1::set_uv_trim_curve`:
/// an edge below twice its new trim's raise distance `r` is raised to `2 r`, upstream's
/// `TOL_FACTOR`) where the read of `Fillet/sphere_diff_3cylinders.smb` makes the trims its
/// face classification finds missing (#20179): unit, case, body, edge. `r` is upstream's drop
/// distance `d` (the trim's `max_dist_to_surface`) or, where the trim's proved bound is below
/// it, that bound (`trim_raise_distance`, #18162), so `n = 2 r <= 2 d`. The raise is not
/// needed for the trim (its `B` is within the old tolerance): the margin is upstream's, wider
/// than the B-rep check needs (a gap within the tolerance), and moves every dropped trim
/// kernel-wide (#20912). `blend.fillet_executive_p3`'s `corner3x2-union-overhang-corner-edges6-13-r1`
/// edge 51 is one too: the stitch's lazy trim on the fillet corner (`get_or_create_uv_trim_curve`)
/// raises it from 4e-5 to twice its trim's proved bound (`trim_raise_distance`: `B` = 3.53e-5,
/// below the sampled 3.65e-5), past the old 6.94e-5, which covered `B` already. Each is
/// certified as a raise whose every trim's `B` is within the new
/// tolerance (none need be past the old), and derived: the drop, made again on a copy of the
/// body with the edge put back to its old tolerance, gives the new one bit for bit
/// ([`drop_margin_raise`]). The edge's vertices follow it
/// (`edge::set_tolerance`).
const DROP_MARGIN: &[(&str, &str, usize, usize)] = &[
    ("topology.brep_p10", "gen0026", 0, 20),
    ("topology.brep_p10", "gen0026", 0, 22),
    ("topology.brep_p10", "gen0026", 0, 27),
    ("topology.brep_p10", "gen0026", 0, 31),
    ("topology.brep_p10", "gen0026", 0, 33),
    (
        "blend.fillet_executive_p3",
        "corner3x2-union-overhang-corner-edges6-13-r1",
        0,
        51,
    ),
];

/// The smallest coordinate magnitude at which a `rounding-bound` entry is accepted: the class
/// is the evaluation's own error bound at about 8e8, so an entity of that class nearer the
/// origin is a new failure, not this one.
const ROUNDING_BOUND_SCALE: f64 = 1.0e8;

/// Whether every one of `points` has a coordinate of at least [`ROUNDING_BOUND_SCALE`] in
/// magnitude.
fn all_far(points: &[Point3]) -> bool {
    !points.is_empty()
        && points
            .iter()
            .all(|p| p.x.abs().max(p.y.abs()).max(p.z.abs()) >= ROUNDING_BOUND_SCALE)
}

/// [`OPEN`] entries of `unit`: `(case, body, entity)`, the entity an edge's index or `v` and
/// a vertex's, to its class.
fn open_entries(unit: &str) -> std::collections::BTreeMap<(String, usize, String), String> {
    OPEN.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.first() == Some(&unit)).then(|| {
                (
                    (
                        f[1].to_string(),
                        f[2].parse().expect("body"),
                        f[3].to_string(),
                    ),
                    f[4].to_string(),
                )
            })
        })
        .collect()
}

/// The `not-enclosed` entries of [`OPEN`], of every unit: unit, case, body and edge index
/// (`kept_trim_rows` reads those of its rows).
pub(crate) fn not_enclosed_entries() -> Vec<(String, String, usize, usize)> {
    OPEN.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| l.split('\t').collect::<Vec<&str>>())
        .filter(|f| f.get(4) == Some(&"not-enclosed"))
        .map(|f| {
            (
                f[0].to_string(),
                f[1].to_string(),
                f[2].parse().expect("body"),
                f[3].parse().expect("edge"),
            )
        })
        .collect()
}

/// The new tolerance an [`OPEN`] entry of `unit` records (its last column), for a class whose
/// entry pins it (`loose-raise`: the raise is open only at exactly that tolerance).
fn open_tolerance(unit: &str, key: &(String, usize, String)) -> Option<f64> {
    OPEN.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| l.split('\t').collect::<Vec<&str>>())
        .find(|f| {
            f.first() == Some(&unit)
                && f.get(1) == Some(&key.0.as_str())
                && f.get(2).and_then(|b| b.parse::<usize>().ok()) == Some(key.1)
                && f.get(3) == Some(&key.2.as_str())
        })
        .and_then(|f| f.get(6).and_then(|t| t.parse().ok()))
}

/// The moved output values that are not a moved entity's tolerance, one per line: unit,
/// case, key, index, class, and the body ([`super::written`] order) the class is checked on.
/// Each class is a proof checked here:
/// - `rounding`: the value moved by at most two units in the last place: EQUAL (a
///   reordered sum's rounding, far below anything the case measures);
/// - `quadrature`: a mass property that moved by at most 1e-13 of itself: EQUAL, MEASURED
///   rather than proved (the integration over the faces sums its pieces in another order
///   once a trim is refit);
/// - `integration`: a mass property (`brep_mass_properties`' estimate at [`MASS_ACCURACY`])
///   of a case whose every other moved value is a moved entity's tolerance (the integrator
///   builds the UV trims it integrates over, each fit to its edge's tolerance, so a lower
///   tolerance moves its estimate): the new value is within [`MASS_ACCURACY`] of its scale of
///   every point of a certified enclosure of the exact property of the body
///   (`mass::enclosure::enclose_mass_properties`), so of the exact value, the accuracy the
///   runner asks ([`MassBands`]); EQUAL at the case's own accuracy, PROVEN
///   (`stubs4-delete-edge-bottle-e8-r0.1`'s centroid x, `Izz` and products zx and xy also
///   carry, by at most 1e-15, the move of the integration's origin, the middle of the body's
///   exact box, 1.53e-5 in x once the round's exact box divides at its net's knots and no
///   longer counts a point outside the face: checked the same way;
///   `issue_2176_tabbed_plate_tab_side_r0_5`'s centroid x and products 10 and 11 carry the
///   same kind of move, by at most 4.1e-11, the origin 2.15e-6 in x once the tight box of its
///   B-spline face 7 searches within the face's trims and ends at x = -25 instead of
///   -25.0000043, #21660: checked the same way);
/// - `padding`: a box coordinate padded by an edge's tolerance (`query.brep`'s tight box
///   expanded by its entities' tolerances): it moved inward by exactly a moved edge's
///   `o - n` (to four units in the last place), that edge certified as every other;
/// - `trim`: a value of a UV trim (its interval or a sample) in `topology.brep_mirror`'s
///   `record` (by the record's layout), or an end of an edge's interval in the graph's
///   `geometry` (by its layout, [`graph_edge_interval`]), refit while its edge's tolerance
///   was lower: that trim's `B` (in `geometry`, that of every trim of the edge) is within its
///   edge's tolerance (a proved cover, the trim is valid for the tolerance it was fit to); a
///   trim of an edge in [`OPEN`] is open with it (counted apart, not proved);
/// - `domain`: a value of a face's surface record (its natural domain, or a sample over it)
///   that moved with the face's refit trims (the surface's domain is bound to them): some
///   face's surface record holds it, and every UV trim on each face whose record holds it is
///   within its edge's tolerance (no entry holds it now).
const OTHER: &str = include_str!("trim_tolerance_other.tsv");

/// The accuracy `blend.fillet_executive_p3`'s runner asks of the mass integrator
/// (`end_to_end.rs`, `brep_mass_properties`).
const MASS_ACCURACY: f64 = 1e-4;

/// Certified enclosures of a body's mass properties (density 1, about the origin), to check
/// an `integration` value ([`OTHER`]).
struct MassBands {
    /// The enclosures, asked a tenth of [`MASS_ACCURACY`] of their scale wide (one that spends
    /// its budget first is wider, still valid).
    e: solidcore::mass::enclosure::MassEnclosure,
    /// Half the diagonal of the body's box, `R`: the scale of a centroid coordinate (and,
    /// times the volume and `R`, of a moment).
    r: f64,
}

impl MassBands {
    /// The enclosures of `b`'s mass properties; panics where they cannot be made.
    fn of(k: &Kernel, b: &Brep, case: &str) -> Self {
        let mut b = b
            .clone_standing_for_self()
            .unwrap_or_else(|e| panic!("{case}: no copy: {e:?}"));
        let e = solidcore::mass::enclosure::enclose_mass_properties(k, &mut b, 0.1 * MASS_ACCURACY)
            .unwrap_or_else(|e| panic!("{case}: no mass enclosure: {e:?}"));
        let bbox = solidcore::query::brep::calculate_bounding_box(
            k,
            &mut b,
            solidcore::query::brep::BoundingBoxOptions::default(),
        )
        .unwrap_or_else(|e| panic!("{case}: no box: {e:?}"));
        Self {
            e,
            r: 0.5 * bbox.size().length(),
        }
    }

    /// Checks value `index` of a `mass_properties` record (`area, volume, mass`, the centroid,
    /// the axial inertias, the products): `value` is within [`MASS_ACCURACY`] of its scale
    /// (the area's, the volume's, `R` for a centroid coordinate, `V R^2` for a moment, or the
    /// value's own where larger) of both ends of its enclosure, so of the exact value.
    fn check(&self, index: usize, value: f64) -> Result<(), String> {
        let e = &self.e;
        let vr2 = e.volume.hi * self.r * self.r;
        let (band, scale) = match index {
            0 => (e.area, e.area.hi),
            1 | 2 => (e.volume, e.volume.hi),
            3..=5 => (e.centroid[index - 3], self.r),
            6..=8 => (e.inertia[index - 6], vr2),
            9..=11 => (e.products[index - 9], vr2),
            _ => return Err(format!("no mass property {index}")),
        };
        let accuracy = MASS_ACCURACY * scale.max(value.abs());
        // (the farthest the exact value can be; written so a NaN fails)
        let far = (value - band.lo).max(band.hi - value);
        if far <= accuracy {
            Ok(())
        } else {
            Err(format!(
                "{value:e} is up to {far:e} off the certified [{:e}, {:e}] (accuracy {accuracy:e})",
                band.lo, band.hi
            ))
        }
    }
}

/// [`OTHER`] entries of `unit`: `(case, key, index) -> (class, body)`.
fn other_entries(
    unit: &str,
) -> std::collections::BTreeMap<(String, String, usize), (String, usize)> {
    OTHER
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.first() == Some(&unit)).then(|| {
                (
                    (
                        f[1].to_string(),
                        f[2].to_string(),
                        f[3].parse().expect("index"),
                    ),
                    (f[4].to_string(), f[5].parse().expect("body")),
                )
            })
        })
        .collect()
}

/// The distance from `a` to `b` in units in the last place of the larger magnitude (the
/// spacing of doubles just above it).
fn ulps(a: f64, b: f64) -> f64 {
    let m = a.abs().max(b.abs());
    (a - b).abs() / (f64::from_bits(m.to_bits() + 1) - m)
}

/// The kernel's floor of the bound, as a fraction of the edge's tolerance
/// (`topology::edgeuse::p3::TRIM_BOUND_FLOOR`): below it a tighter bound changes nothing.
const FLOOR: f64 = 1.0e-3;

/// One case's moved values and the B-rep entities whose tolerance moved.
struct Row {
    case: String,
    /// `(key, index, old, new)` of each moved output value.
    moved: Vec<(String, usize, f64, f64)>,
    /// `(body, edge?, index, old, new)` of each moved edge or vertex tolerance: the B-rep
    /// (in the order the runner hands them to [`super::written`]), whether it is an edge
    /// (else a vertex), its index, and its tolerance before and after.
    entities: Vec<(usize, bool, usize, f64, f64)>,
}

/// [`ROWS`] of `unit`.
fn rows(unit: &str) -> Vec<Row> {
    let mut out = Vec::new();
    for line in ROWS.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).expect("a row");
        if v[0].as_str() != Some(unit) {
            continue;
        }
        let num = |d: &serde_json::Value| d.as_f64().expect("a number");
        let index = |d: &serde_json::Value| {
            usize::try_from(d.as_u64().expect("an index")).expect("an index")
        };
        let moved = v[2]
            .as_array()
            .expect("moved values")
            .iter()
            .map(|d| {
                (
                    d[0].as_str().expect("key").to_string(),
                    index(&d[1]),
                    num(&d[2]),
                    num(&d[3]),
                )
            })
            .collect();
        let entities = v[3]
            .as_array()
            .expect("moved entities")
            .iter()
            .map(|d| {
                (
                    index(&d[0]),
                    d[1].as_str() == Some("e"),
                    index(&d[2]),
                    num(&d[3]),
                    num(&d[4]),
                )
            })
            .collect();
        out.push(Row {
            case: v[1].as_str().expect("case").to_string(),
            moved,
            entities,
        });
    }
    out
}

/// How close, as a fraction of itself, a run's tolerance is to the table's to be the same moved
/// tolerance: it is a measured gap, whose last digits follow any rounding before it.
const SAME_TOLERANCE: f64 = 1e-6;

/// `row` with the run's own numbers where the certificate judges those rather than their digits:
/// the mass properties `certified` names (each is checked against its certified enclosure,
/// [`MassBands`]) and the tolerances within [`SAME_TOLERANCE`] of the table's (each must cover
/// its bounds). Everything else keeps the table's number, which must match to the bit.
fn with_the_runs_numbers(
    row: &Row,
    values: &std::collections::BTreeMap<String, Vec<f64>>,
    tolerance: impl Fn(usize, bool, usize) -> Option<f64>,
    certified: impl Fn(&str, usize) -> bool,
) -> Row {
    let same = |n: f64, new: f64| (n - new).abs() <= SAME_TOLERANCE * new.abs();
    let moved = row.moved.iter().map(|(key, index, old, new)| {
        let now = values.get(key).and_then(|v| v.get(*index)).copied();
        let is_tolerance = row
            .entities
            .iter()
            .any(|e| e.3.to_bits() == old.to_bits() && e.4.to_bits() == new.to_bits());
        let now = now.filter(|n| {
            if is_tolerance {
                same(*n, *new)
            } else {
                certified(key, *index)
            }
        });
        (key.clone(), *index, *old, now.unwrap_or(*new))
    });
    let entities = row
        .entities
        .iter()
        .map(|&(body, is_edge, index, old, new)| {
            let now = tolerance(body, is_edge, index).filter(|n| same(*n, new));
            (body, is_edge, index, old, now.unwrap_or(new))
        });
    Row {
        case: row.case.clone(),
        moved: moved.collect(),
        entities: entities.collect(),
    }
}

/// When `row` does not match the run, every value and tolerance that differs (the table's and
/// the run's, with their bits) and the row as the run gives it, ready to paste into [`ROWS`]:
/// `values` is the case's output and `tolerance` the run's tolerance of a row entity (`body`,
/// edge?, index), `None` where the run has no such entity (it keeps the table's value in the
/// row, and is named). `None` when the row matches.
fn mismatch_report(
    unit: &str,
    row: &Row,
    values: &std::collections::BTreeMap<String, Vec<f64>>,
    tolerance: impl Fn(usize, bool, usize) -> Option<f64>,
) -> Option<String> {
    let bits = |x: f64| format!("{x:e} ({:#018x})", x.to_bits());
    let mut lines = Vec::new();
    let mut moved = Vec::new();
    for (key, index, old, new) in &row.moved {
        let now = values.get(key).and_then(|v| v.get(*index)).copied();
        match now {
            Some(n) if n.to_bits() == new.to_bits() => {}
            Some(n) => lines.push(format!(
                "  {key}[{index}]: table {}, run {}",
                bits(*new),
                bits(n)
            )),
            None => lines.push(format!(
                "  {key}[{index}]: table {}, run: not in the output",
                bits(*new)
            )),
        }
        moved.push(serde_json::json!([key, index, old, now.unwrap_or(*new)]));
    }
    let mut entities = Vec::new();
    for &(body, is_edge, index, old, new) in &row.entities {
        let kind = if is_edge { "edge" } else { "vertex" };
        let now = tolerance(body, is_edge, index);
        match now {
            Some(n) if n.to_bits() == new.to_bits() => {}
            Some(n) => lines.push(format!(
                "  body {body} {kind} {index}: table {}, run {}",
                bits(new),
                bits(n)
            )),
            None => lines.push(format!(
                "  body {body} {kind} {index}: table {}, run: no {kind}",
                bits(new)
            )),
        }
        let tag = if is_edge { "e" } else { "v" };
        entities.push(serde_json::json!([
            body,
            tag,
            index,
            old,
            now.unwrap_or(new)
        ]));
    }
    (!lines.is_empty()).then(|| {
        format!(
            "{unit} {}: the row does not match this run:\n{}\nthe row as this run gives it: {}",
            row.case,
            lines.join("\n"),
            serde_json::json!([unit, row.case, moved, entities])
        )
    })
}

/// `B` of each UV trim of `e`, on the face of the edge use that holds it, as the kernel
/// computes it for the raise (`trim_deviation_bound`: an owner-less copy of the surface, the
/// edge's interval, the floor a thousandth of the edge's tolerance); `None` where it is not
/// enclosed.
fn trim_bounds(k: &Kernel, b: &Brep, e: EdgeId) -> Vec<Option<f64>> {
    let rec = b.edge(e).expect("edge");
    rec.edgeuses
        .iter()
        .filter_map(|&eu| match use_bound(k, b, e, eu) {
            UseBound::NoTrim => None,
            UseBound::Open => Some(None),
            UseBound::Bound(x) => Some(Some(x)),
        })
        .collect()
}

/// `B` of the UV trim of one edge use ([`use_bound`]).
#[derive(Debug)]
enum UseBound {
    /// The use keeps no trim, or the edge no curve.
    NoTrim,
    /// The bound is not enclosed.
    Open,
    /// The enclosed bound.
    Bound(f64),
}

/// `B` of the UV trim of `e`'s use `eu` ([`trim_bounds`]).
fn use_bound(k: &Kernel, b: &Brep, e: EdgeId, eu: EdgeuseId) -> UseBound {
    use_bound_on(k, b, e, eu, false)
}

/// [`trim_bounds`] with a UV line enclosed on any surface with an exact net, not only a plane
/// ([`uv_line_slack_on_surface`]), each with its edge use: the certificate of the trims a
/// split's new face keeps (`kept_trim_rows`).
pub(crate) fn trim_bounds_any_surface(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
) -> Vec<(EdgeuseId, Option<f64>)> {
    let rec = b.edge(e).expect("edge");
    rec.edgeuses
        .iter()
        .filter_map(|&eu| match use_bound_on(k, b, e, eu, true) {
            UseBound::NoTrim => None,
            UseBound::Open => Some((eu, None)),
            UseBound::Bound(x) => Some((eu, Some(x))),
        })
        .collect()
}

/// [`use_bound`]; with `any_surface`, a UV line on a surface other than a plane is enclosed
/// too ([`trim_bounds_any_surface`]).
fn use_bound_on(k: &Kernel, b: &Brep, e: EdgeId, eu: EdgeuseId, any_surface: bool) -> UseBound {
    let rec = b.edge(e).expect("edge");
    let Some(curve) = rec.curve.as_ref() else {
        return UseBound::NoTrim;
    };
    let Some(trim) = b.edgeuse(eu).expect("edge use").uv_trim_curve.as_ref() else {
        return UseBound::NoTrim;
    };
    let face = eu1::face(b, eu).expect("face").expect("a face");
    let surface = b
        .face(face)
        .expect("face")
        .surface
        .as_ref()
        .expect("surface");
    // A UV line on a plane is enclosed as its NURB (the segment between its two control
    // points), which `trim_image_gap_bound` encloses as it does any B-spline, plus how far the
    // line's analytic evaluation (`P + s V`, `s` rounded from the parameter, which
    // `trim_image_gap_bound` refuses) can be from that NURB at the same parameter in UV, `d`
    // ([`line_evaluation_slack`]: the rounding of the analytic point and the control points'
    // measured distance from it, each against the exact line), carried to the plane by
    // [`plane_uv_lipschitz`]. A line on another surface stays open.
    let line_nurb;
    let mut line_slack = 0.0;
    let trim = match trim.kind() {
        CurveKind::Line(l) => {
            let nurb = l.base_with_nurb().expect("a line's NURB").into_owned();
            let cpts = nurb.control_points().expect("a line's NURB").to_vec();
            let Some(d) = line_evaluation_slack(l, true) else {
                return UseBound::Open;
            };
            line_slack = if any_surface {
                match uv_line_slack_on_surface(k, surface, &cpts, d).expect("the slack") {
                    Some(x) => x,
                    None => return UseBound::Open,
                }
            } else {
                let Some(lip) = plane_uv_lipschitz(surface, &cpts, d) else {
                    return UseBound::Open;
                };
                lip * d * (1.0 + 4.0 * f64::EPSILON)
            };
            line_nurb = Curve::from(nurb);
            &line_nurb
        }
        _ => trim,
    };
    let mut surface = surface.clone_for_evaluation().expect("a copy");
    let _ = surface.set_owner(None);
    let ivl = rec.interval;
    let range = [ivl.min(), ivl.max()];
    let floor = FLOOR * rec.tolerance;
    // (with `any_surface`, an edge curve on a surface is enclosed through its own UV curve
    // and surface: [`crv_on_surf_trim_gap_bound`])
    let mut bound = if any_surface && matches!(curve.kind(), CurveKind::CrvOnSurf(_)) {
        crv_on_surf_trim_gap_bound(k, &surface, curve, trim, range, floor).expect("the bound")
    } else {
        trim_image_gap_bound(k, &surface, curve, trim, range, floor).expect("the bound")
    };
    // Past the tolerance (or not enclosed), the same pair is bounded again on an exactly
    // translated copy ([`exact_translated_bound`]): the same geometry, nearer the origin,
    // where the enclosures are not widened by the coordinates; the smaller bound is kept.
    if !bound.is_some_and(|x| x + line_slack <= rec.tolerance) {
        if let Some(x) = exact_translated_bound(k, &surface, curve, trim, range, floor) {
            bound = Some(bound.map_or(x, |b| b.min(x)));
        }
    }
    // A B-spline trim whose domain ends inside the edge's interval is evaluated clamped there:
    // bounded on its domain plus the curve's run over the slivers ([`clamped_trim_gap_bound`]).
    if any_surface && !bound.is_some_and(|x| x + line_slack <= rec.tolerance) {
        if let Some(x) =
            clamped_trim_gap_bound(k, &surface, curve, trim, range, floor).expect("the bound")
        {
            bound = Some(bound.map_or(x, |b| b.min(x)));
        }
    }
    match bound {
        Some(x) if line_slack == 0.0 => UseBound::Bound(x),
        Some(x) => UseBound::Bound((x + line_slack) * (1.0 + 4.0 * f64::EPSILON)),
        None => UseBound::Open,
    }
}

/// [`trim_image_gap_bound`] of `trim` against `curve` on `surface`, computed on a copy of the
/// curve and the surface moved by `-T`, where the move is exact: every distance of the copy
/// is the original's, so its bound is a bound of the original pair (#18166: a body built at
/// the origin, its tolerances proved there, then moved about 8e8 away, where the enclosures
/// widen with the coordinates: `primitive.api_primitives`' `gen1157`, whose moved edges the
/// body as built leaves uncertified are certified on this copy).
///
/// `T` is a sum of steps, each exact on its own, so the whole move is exact. A step is, per
/// axis, the power of two at most the middle of the moved curve's control points' coordinate
/// (`0` where that middle is under `1` in magnitude or not normal): it about halves the
/// middle, so the steps bring the middle of the copy's curve under `1` on each axis, within
/// [`TRANSLATION_STEPS`] steps, stopping early at the first step that would not be
/// exact (the copy then stays where the last exact step left it). The copy is built here,
/// not by a transform (which divides by the weight and multiplies back, rounding): each
/// stored homogeneous coordinate `X` of weight `w` (`1` for a non-rational point) becomes
/// `X - w t` for a step `t`, so the Euclidean point `X / w` moves by exactly `-t`. Exactness
/// is checked, never assumed: `w t` exact (a power of two times a weight, normal or zero),
/// `X - w t` with no rounding error (Knuth's two-sum error `0`), and the copy's stored
/// coordinates the last step's values, bit for bit, its weights unchanged. `None` where no
/// step is exact, for a curve or surface that is not a B-spline, or where the bound is not
/// enclosed.
fn exact_translated_bound(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    trim: &Curve,
    range: [f64; 2],
    floor: f64,
) -> Option<f64> {
    let CurveKind::BSpline(c) = curve.kind() else {
        return None;
    };
    let SurfaceKind::BSpline(sb) = surface.kind() else {
        return None;
    };
    let weight = |p: &CPoint| if p.w > 0.0 { p.w } else { 1.0 };
    let cp = c.control_points().ok()?;
    let (n, m, sp) = sb.control_points().ok()?;
    if m == 0 {
        return None;
    }
    // `p` moved by `-t`, or `None` where a coordinate's move is not exact
    let step = |p: &CPoint, t: [f64; 3]| -> Option<CPoint> {
        let mut out = [0.0; 3];
        for (o, (x, tc)) in out.iter_mut().zip([(p.x, t[0]), (p.y, t[1]), (p.z, t[2])]) {
            let s = weight(p) * tc;
            let d = x - s;
            // (Knuth's two-sum of `x` and `-s`: its error, exactly)
            let bb = d - x;
            let err = (x - (d - bb)) + (-s - bb);
            if !((s == 0.0 || s.is_normal()) && d.is_finite() && err == 0.0) {
                return None;
            }
            *o = d;
        }
        Some(CPoint {
            x: out[0],
            y: out[1],
            z: out[2],
            w: p.w,
        })
    };
    let (mut cur_c, mut cur_s) = (cp.to_vec(), sp.clone());
    let mut moved_any = false;
    for _ in 0..TRANSLATION_STEPS {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in &cur_c {
            for (i, x) in [p.x, p.y, p.z].into_iter().enumerate() {
                let e = x / weight(p);
                lo[i] = lo[i].min(e);
                hi[i] = hi[i].max(e);
            }
        }
        let t: [f64; 3] = std::array::from_fn(|i| {
            let mid = 0.5 * lo[i] + 0.5 * hi[i];
            if mid.is_normal() && mid.abs() >= 1.0 {
                // (the exponent bits alone: the largest power of two at most |mid|)
                f64::from_bits(mid.abs().to_bits() & 0x7ff0_0000_0000_0000).copysign(mid)
            } else {
                0.0
            }
        });
        if t == [0.0; 3] {
            break;
        }
        let next_c: Option<Vec<CPoint>> = cur_c.iter().map(|p| step(p, t)).collect();
        let next_s: Option<Vec<CPoint>> = cur_s.iter().map(|p| step(p, t)).collect();
        let (Some(next_c), Some(next_s)) = (next_c, next_s) else {
            break;
        };
        (cur_c, cur_s, moved_any) = (next_c, next_s, true);
    }
    if !moved_any {
        return None;
    }
    let same = |p: &CPoint, q: &CPoint| {
        [(p.x, q.x), (p.y, q.y), (p.z, q.z), (p.w, q.w)]
            .into_iter()
            .all(|(a, b)| a.to_bits() == b.to_bits())
    };
    let mut mc = c.clone();
    for (i, p) in cur_c.iter().enumerate() {
        mc.set_control_point(
            ControlPointForm::HomogeneousRational,
            i,
            Point3::new(p.x, p.y, p.z),
            p.w,
        )
        .ok()?;
    }
    let mcp = mc.control_points().ok()?;
    if mcp.len() != cp.len()
        || !cp
            .iter()
            .zip(&cur_c)
            .all(|(p, q)| p.w.to_bits() == q.w.to_bits())
        || !cur_c.iter().zip(mcp).all(|(p, q)| same(p, q))
    {
        return None;
    }
    let mut ms = sb.clone();
    // (`n` rows of `m` points: point `[i][j]` at `i m + j`)
    for (i, row) in cur_s.chunks(m).enumerate() {
        for (j, p) in row.iter().enumerate() {
            ms.set_control_point(
                ControlPointForm::HomogeneousRational,
                i,
                j,
                Point3::new(p.x, p.y, p.z),
                p.w,
            )
            .ok()?;
        }
    }
    let (mn, mm, mp) = ms.control_points().ok()?;
    if (n, m) != (mn, mm)
        || sp.len() != mp.len()
        || !sp
            .iter()
            .zip(&cur_s)
            .all(|(p, q)| p.w.to_bits() == q.w.to_bits())
        || !cur_s.iter().zip(&mp).all(|(p, q)| same(p, q))
    {
        return None;
    }
    let moved_curve = Curve::from(mc);
    let moved_surface = Surface::from(ms);
    trim_image_gap_bound(k, &moved_surface, &moved_curve, trim, range, floor).ok()?
}

/// The most steps of [`exact_translated_bound`]'s move (a cap): each about halves a middle
/// of at least `1`, so 1100 steps cover any finite middle (under `2^1024`).
const TRANSLATION_STEPS: usize = 1100;

/// The owner of a value of a geometry record (`topology_brep_mirror::geometry`).
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    /// A count, an edge curve's value, a status.
    Other,
    /// A value of the UV trim of that edge use (its type, natural interval and samples).
    Trim(EdgeId, EdgeuseId),
    /// A value of that face's surface (its type, natural domain and samples).
    Face(FaceId),
}

/// The owner of each value of a geometry record of `b`: `topology_brep_mirror::geometry`,
/// with the UV trims when `uv_trim` (`topology.brep_mirror`'s `record`, after its status:
/// `status`), without them in `blend.feature_executive`'s `record`.
fn record_owners(k: &Kernel, b: &Brep, status: bool, uv_trim: bool) -> Vec<Owner> {
    // as `curve_samples`: -1 for no curve, else the type, the interval and five samples
    // (four values each, one for a sample that does not evaluate)
    let curve = |c: Option<&Curve>| match c {
        None => 1,
        Some(c) => {
            let d = c.natural_interval();
            3 + (0..5)
                .map(|i| {
                    if c.evaluate_point(k, d.evaluate(f64::from(i) / 4.0)).is_ok() {
                        4
                    } else {
                        1
                    }
                })
                .sum::<usize>()
        }
    };
    // as `surface_samples`: -1 for no surface, else the type, the domain's corners and the
    // 3 x 3 grid of samples
    let surface = |s: Option<&Surface>| match s {
        None => 1,
        Some(s) => {
            let d = s.natural_uv_domain_if_built();
            let (a, z) = (d.min(), d.max());
            let mut n = 5;
            for i in 0..3 {
                for j in 0..3 {
                    let uv = solidcore::geom::vector2d::Point2::new(
                        a.x + (z.x - a.x) * f64::from(i) / 2.0,
                        a.y + (z.y - a.y) * f64::from(j) / 2.0,
                    );
                    n += if s.evaluate_point(k, uv).is_ok() {
                        4
                    } else {
                        1
                    };
                }
            }
            n
        }
    };
    // the status, the edge count
    let mut out = vec![Owner::Other; usize::from(status) + 1];
    for e in solidcore::topology::brep::p1::edges(b, None).expect("edges") {
        let rec = b.edge(e).expect("edge");
        out.extend(std::iter::repeat_n(
            Owner::Other,
            curve(rec.curve.as_ref()) + 1,
        ));
        if uv_trim {
            for &eu in &rec.edgeuses {
                let n = curve(b.edgeuse(eu).expect("edge use").uv_trim_curve.as_ref());
                out.extend(std::iter::repeat_n(Owner::Trim(e, eu), n));
            }
        }
    }
    // the face count
    out.push(Owner::Other);
    for f in solidcore::topology::brep::p1::faces(b, None).expect("faces") {
        let n = surface(b.face(f).expect("face").surface.as_ref());
        out.extend(std::iter::repeat_n(Owner::Face(f), n));
    }
    out
}

/// The edge (its number in the graph's walk, [`Canon::reachable`]) and the end (`0` the
/// start, `1` the end) of its interval that index `i` of a `graph` output's `geometry` holds,
/// or `None` for any other value. The layout is `units::boolean_merge_p1::graph`'s: each
/// vertex use's UV (2 values), each vertex's point and tolerance (4), each face's UV domain
/// and tolerance (5), each edge's interval and tolerance (3); the counts of faces, edges,
/// vertex uses and vertices are `graph`'s ints 3, 7, 8 and 9.
///
/// [`Canon::reachable`]: crate::units::boolean_merge_p1::Canon::reachable
fn graph_edge_interval(graph: &[i64], i: usize) -> Option<(usize, usize)> {
    let count = |j: usize| graph.get(j).and_then(|&n| usize::try_from(n).ok());
    let (nf, ne, nvu, nv) = (count(3)?, count(7)?, count(8)?, count(9)?);
    let r = i.checked_sub(2 * nvu + 4 * nv + 5 * nf)?;
    (r < 3 * ne && r % 3 < 2).then_some((r / 3, r % 3))
}

/// The face of `b` whose surface record (`topology_brep_mirror`'s `surface_samples`: its
/// natural domain's corners and the coordinates of the 3 x 3 grid of samples over it) holds
/// `value` bit for bit.
fn faces_with_surface_value(k: &Kernel, b: &Brep, value: f64) -> Vec<FaceId> {
    solidcore::topology::brep::p1::faces(b, None)
        .expect("faces")
        .into_iter()
        .filter(|&f| {
            let Some(s) = b.face(f).expect("face").surface.as_ref() else {
                return false;
            };
            let d = s.natural_uv_domain_if_built();
            let (a, z) = (d.min(), d.max());
            let mut vals = vec![a.x, a.y, z.x, z.y];
            for i in 0..3 {
                for j in 0..3 {
                    let uv = solidcore::geom::vector2d::Point2::new(
                        a.x + (z.x - a.x) * f64::from(i) / 2.0,
                        a.y + (z.y - a.y) * f64::from(j) / 2.0,
                    );
                    if let Ok(p) = s.evaluate_point(k, uv) {
                        vals.extend([p.x, p.y, p.z]);
                    }
                }
            }
            vals.iter().any(|v| v.to_bits() == value.to_bits())
        })
        .collect()
}

/// The values a `record` holds for curve `c` (as `brep_mirror`'s `curve_samples`): its
/// natural interval's ends and the coordinates of its five samples.
fn curve_record_values(k: &Kernel, c: &Curve) -> Vec<f64> {
    let d = c.natural_interval();
    let mut vals = vec![d.min(), d.max()];
    for i in 0..5 {
        if let Ok(p) = c.evaluate_point(k, d.evaluate(f64::from(i) / 4.0)) {
            vals.extend([p.x, p.y, p.z]);
        }
    }
    vals
}

/// `B` of every UV trim on face `f` against its edge's tolerance: `Ok(worst B / tol)`, or the
/// first trim that is not covered.
fn face_trims_covered(k: &Kernel, b: &Brep, f: FaceId) -> Result<f64, String> {
    let mut worst = 0.0_f64;
    let mut any = false;
    for e in solidcore::topology::brep::p1::edges(b, None).expect("edges") {
        let rec = b.edge(e).expect("edge");
        for &eu in &rec.edgeuses {
            if eu1::face(b, eu).expect("face") != Some(f) {
                continue;
            }
            match use_bound(k, b, e, eu) {
                UseBound::NoTrim => {}
                UseBound::Bound(x) if x <= rec.tolerance => {
                    any = true;
                    worst = worst.max(x / rec.tolerance);
                }
                x => {
                    return Err(format!(
                        "edge {} use {}: B {x:?} over {:e}",
                        e.index(),
                        eu.index(),
                        rec.tolerance
                    ))
                }
            }
        }
    }
    if any {
        Ok(worst)
    } else {
        Err("no UV trim on the face".to_string())
    }
}

/// A proved bound on the distance from `e`'s curve over its interval to the surface of its
/// face `f` ([`curve_face_gap_bound_within`], floor a thousandth of `n`, cut until shown within
/// `n` where it is), plus the rounding of the
/// curve's evaluation against its NURBS data (none for a B-spline or an ellipse, evaluated on
/// it; for a line, evaluated analytically, [`line_evaluation_slack`]); `None` where it is not
/// enclosed or the curve is of another kind.
fn face_bound(k: &Kernel, b: &Brep, e: EdgeId, f: FaceId, n: f64) -> Option<f64> {
    let rec = b.edge(e).expect("edge");
    let curve = rec.curve.as_ref()?;
    let line;
    let (bs, slack) = match curve.kind() {
        CurveKind::BSpline(bs) => (bs, 0.0),
        CurveKind::Ellipse(el) => (el.base(), 0.0),
        CurveKind::Line(l) => {
            line = l.base_with_nurb().expect("a line's NURB");
            (&*line, line_evaluation_slack(l, false)?)
        }
        _ => return None,
    };
    let ivl = rec.interval;
    // (pieces whose bound shows the gap within `n` close at once; a gap just within it is cut
    // until shown so)
    let enough = n / (1.0 + 4.0 * f64::EPSILON) - slack;
    curve_face_gap_bound_within(
        k,
        b,
        f,
        bs,
        [ivl.min(), ivl.max()],
        FLOOR * n,
        [enough, f64::INFINITY],
    )
    .expect("the bound")
    .map(|g| (g + slack) * (1.0 + 4.0 * f64::EPSILON))
}

/// The bounds that certify `e`'s tolerance `n`, one per checked gap, for every face of the
/// edge: the `B` of each UV trim the edge's uses on that face hold ([`use_bound`]), or, on a
/// face where none holds one, its curve's distance to the face's surface ([`face_bound`]);
/// `None` where a gap is not enclosed, and a single `None` for an edge on no face. With the
/// number of faces bounded without a trim. With `any_surface`, a UV line trim on a surface
/// other than a plane is enclosed too ([`use_bound_on`], the certificate
/// [`trim_bounds_any_surface`] gives).
fn edge_bounds(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    n: f64,
    any_surface: bool,
) -> (Vec<Option<f64>>, usize) {
    let rec = b.edge(e).expect("edge");
    let faces = edge::faces(b, e, None).expect("faces");
    if faces.is_empty() {
        return (vec![None], 0);
    }
    let mut out = Vec::new();
    let mut trimless = 0;
    for f in faces {
        let mut on_face = Vec::new();
        for &eu in &rec.edgeuses {
            if eu1::face(b, eu).expect("face") != Some(f) {
                continue;
            }
            match use_bound_on(k, b, e, eu, any_surface) {
                UseBound::NoTrim => {}
                UseBound::Open => on_face.push(None),
                UseBound::Bound(x) => on_face.push(Some(x)),
            }
        }
        if on_face.is_empty() {
            on_face.push(face_bound(k, b, e, f, n));
            trimless += 1;
        }
        out.extend(on_face);
    }
    (out, trimless)
}

/// Derives a [`DROP_MARGIN`] raise of edge `e` of `b` from `old` to `new` on a copy of `b`:
/// for a use of the edge that holds a trim, the copy with that trim taken off and the edge put
/// back to `old`, where `get_or_create_uv_trim_curve` on the use (the drop the classification
/// makes) reports the drop distance `d` and leaves the edge at `new`, bit for bit, with
/// `old < new`; and with the trim's `B` on `b` ([`use_bound`]), `new` is one of
/// `trim_raise_distance`'s raises, doubled: `2 d` with `B <= new` (upstream's), or `2 B` with
/// `B < d` (the proved distance, below upstream's). Either way `B <= new` and `new <= 2 d`.
/// Returns `(d, B)` of the first use that gives `new`.
fn drop_margin_raise(b: &Brep, e: EdgeId, old: f64, new: f64) -> Result<(f64, f64), String> {
    let uses: Vec<EdgeuseId> = b
        .edge(e)
        .expect("edge")
        .edgeuses
        .iter()
        .copied()
        .filter(|&eu| b.edgeuse(eu).expect("edge use").uv_trim_curve.is_some())
        .collect();
    let mut tried = Vec::new();
    for eu in uses {
        let mut m = b.clone_standing_for_self().map_err(|x| format!("{x:?}"))?;
        m.edgeuse_mut(eu)
            .map_err(|x| format!("{x:?}"))?
            .uv_trim_curve = None;
        edge::set_tolerance(&mut m, e, old, false, false).map_err(|x| format!("{x:?}"))?;
        let k = Kernel::default();
        let fetch = solidcore::topology::edgeuse::p3::get_or_create_uv_trim_curve(
            &k, &mut m, eu, true, false, true,
        )
        .map_err(|x| format!("{x:?}"))?;
        if let Err(x) = fetch.status {
            tried.push(format!("use {}: the drop: {x:?}", eu.index()));
            continue;
        }
        let d = fetch.dist_to_surf;
        let now = m.edge(e).map_err(|x| format!("{x:?}"))?.tolerance;
        if now.to_bits() != new.to_bits() {
            tried.push(format!(
                "use {}: the drop leaves {now:e} (d {d:e})",
                eu.index()
            ));
            continue;
        }
        let bm = match use_bound(&k, b, e, eu) {
            UseBound::Bound(x) => x,
            x => return Err(format!("use {}: the trim: {x:?}", eu.index())),
        };
        // (written so a NaN fails; doubling is exact)
        let upstream = new.to_bits() == (2.0 * d).to_bits() && bm <= new;
        let proved = new.to_bits() == (2.0 * bm).to_bits() && bm < d;
        if !(d > 0.0 && new > old && (upstream || proved)) {
            return Err(format!(
                "{old:e} -> {new:e} is neither 2 d (d {d:e}) covering B {bm:e} nor 2 B below 2 d"
            ));
        }
        return Ok((d, bm));
    }
    Err(format!("no use gives {new:e}: {tried:?}"))
}

/// Whether the point of `v` is within `n` of the end of every edge curve of `v` that ends
/// there, the evaluation's error bound and the distance's rounding counted against it.
fn vertex_covers_its_ends(k: &Kernel, b: &Brep, v: VertexId, n: f64) -> bool {
    let at = b.vertex(v).expect("vertex").point;
    for e in solidcore::topology::vertex::edges(b, v, None).expect("edges") {
        let rec = b.edge(e).expect("edge");
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        let (v0, v1) = edge::start_end_vertices(b, e).expect("ends");
        for (end, t) in [
            (v0, rec.interval.evaluate(0.0)),
            (v1, rec.interval.evaluate(1.0)),
        ] {
            if end != Some(v) {
                continue;
            }
            // The evaluation's error per coordinate, bounded from the curve's data (its
            // control points), not from the size of the point it returns; no bound, not
            // covered.
            let p = curve.evaluate_point(k, t).expect("end point");
            let Some(error) = curve.point_error_bound(t) else {
                return false;
            };
            let up = |x: f64| x * (1.0 + 4.0 * f64::EPSILON);
            if up(up(at.distance(p)) + up(error * up(3.0_f64.sqrt()))) > n {
                return false;
            }
        }
    }
    true
}

/// The units whose vertices the stitch raises to upstream's margin while it edits
/// (#18934), with how many raised vertices each row set holds there; a raise of that kind
/// anywhere else, or another count, fails.
const VERTEX_MARGIN: &[(&str, usize)] = &[("heal.stitch_p1", 24), ("heal.stitch_p2", 14)];

/// Whether `n` is upstream's margin on the gap of `v`, bit for bit as the kernel computes
/// it: `topology::face::p3`'s UV trim gaps with `adjust_tolerances` raise a vertex below
/// its cover to the cover, twice the gap padded by `GAP_REMEASURE_ULPS` units in the last
/// place of the vertex's largest coordinate (`geom::tol::vertex_tol_covering_gap`, whose
/// docs derive the pad: the body check's own measure of the gap differs from this one by at
/// most the two evaluations' rounding), `gap` the distance from its point to the 3D point of
/// an edge use that starts there, at the use's start (`NormalizedEvaluate(0)`). So `n` is
/// the cover of the largest such gap of `v`'s edge uses, to the bit, and every gap is
/// finite (a NaN fails). The stitch reaches those gaps while it edits since WR-732's
/// retirement (#18934), where main kept the gap plus the zone tolerance.
fn vertex_is_twice_its_end_gap(k: &Kernel, b: &Brep, v: VertexId, n: f64) -> bool {
    let Ok(mut b) = b.clone_standing_for_self() else {
        return false;
    };
    let at = b.vertex(v).expect("vertex").point;
    let starts: Vec<EdgeuseId> = b
        .edgeuses()
        .iter()
        .filter(|(_, u)| {
            u.vertexuse
                .and_then(|vu| b.vertexuse(vu).ok())
                .and_then(|vu| vu.vertex)
                == Some(v)
        })
        .map(|(eu, _)| eu)
        .collect();
    let mut gap = None::<f64>;
    for eu in starts {
        let Ok(e) = solidcore::topology::edgeuse::p3::normalized_evaluate(
            k, &mut b, eu, 0.0, false, false, true,
        ) else {
            return false;
        };
        let d = at.distance(e.point);
        if !d.is_finite() {
            return false;
        }
        gap = Some(gap.map_or(d, |g| if d > g { d } else { g }));
    }
    gap.is_some_and(|g| {
        g > 0.0 && solidcore::geom::tol::vertex_tol_covering_gap(g, at).to_bits() == n.to_bits()
    })
}

/// What one unit's moved values were certified by.
#[derive(Debug, Default)]
struct Tally {
    cases: usize,
    /// Moved output values, each the new tolerance of a moved entity.
    values: usize,
    /// Moved edges whose every UV trim is bounded.
    edges: usize,
    /// Moved vertices within their tolerance of their edges' ends.
    vertices: usize,
    /// Raised vertices at upstream's margin, twice their gap to their edge uses' starts
    /// ([`vertex_is_twice_its_end_gap`]), still covering every end; as many as
    /// [`VERTEX_MARGIN`] pins.
    vertex_margin: usize,
    /// Trims bounded (or faces, for an edge without trims).
    trims: usize,
    /// Faces of moved edges on which the edge holds no UV trim, bounded against the face's
    /// surface instead.
    trimless: usize,
    /// Moved edges listed in [`OPEN`].
    open: usize,
    /// `trim` values on a trim of an edge listed in [`OPEN`] (open with it).
    open_values: usize,
    /// Raised edges: every trim's `B` within the new tolerance, one above the old.
    raised: usize,
    /// [`DROP_MARGIN`] raises, every trim within the new tolerance.
    drop_margin: usize,
    /// [`OTHER`] values: `rounding`, `quadrature`, `integration`, `padding`, `trim`,
    /// and `domain`.
    rounding: usize,
    quadrature: usize,
    integration: usize,
    padding: usize,
    trim_values: usize,
    domain: usize,
    /// The largest `B / n`.
    worst: f64,
}

/// Runs every moved case of `unit` and checks each moved value and entity (see the module
/// docs).
fn certify(unit: &str) -> Tally {
    let runner = crate::registry()
        .into_iter()
        .find(|u| u.id() == unit)
        .expect("the unit");
    let ctx = CaseContext {
        root: repo_root(),
        seeds: 16,
    };
    let cases = runner.cases(&ctx).expect("cases");
    let rows = rows(unit);
    assert!(!rows.is_empty(), "{unit}: no rows");
    let k = Kernel::default();
    let mut tally = Tally::default();
    let mut failures = Vec::new();
    let open = open_entries(unit);
    let mut open_seen = std::collections::BTreeSet::new();
    let other = other_entries(unit);
    let mut other_seen = std::collections::BTreeSet::new();
    for row in &rows {
        // every row is checked: a check that cannot go on fails its own row, and the next row
        // is still checked, so one failing row never hides another
        let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let case = cases
                .iter()
                .find(|c| c.name == row.case)
                .unwrap_or_else(|| panic!("{unit}: no case {}", row.case));
            super::watch_written();
            let out = runner.run_rust(case);
            let bodies = super::take_written();
            let mut mass_bands = std::collections::BTreeMap::new();
            let out = out.unwrap_or_else(|e| panic!("{unit} {}: {e:?}", row.case));
            // a row that does not match fails with all of its mismatches and the run's row
            let run_tolerance = |body: usize, is_edge: bool, index: usize| {
                let b = bodies.get(body)?;
                if is_edge {
                    b.edges()
                        .iter()
                        .find(|(e, _)| usize::try_from(e.index()) == Ok(index))
                        .map(|(_, rec)| rec.tolerance)
                } else {
                    b.vertices()
                        .iter()
                        .find(|(v, _)| usize::try_from(v.index()) == Ok(index))
                        .map(|(_, rec)| rec.tolerance)
                }
            };
            let certified = |key: &str, index: usize| {
                other
                    .get(&(row.case.clone(), key.to_string(), index))
                    .is_some_and(|(class, _)| class == "integration")
            };
            let row = &with_the_runs_numbers(row, &out.values, run_tolerance, certified);
            if let Some(report) = mismatch_report(unit, row, &out.values, run_tolerance) {
                panic!("{report}");
            }
            tally.cases += 1;
            // each moved output value is the new tolerance of a moved entity, old to new
            for (key, index, old, new) in &row.moved {
                let at = format!("{unit} {} {key}[{index}]", row.case);
                let now = out
                    .values
                    .get(key)
                    .and_then(|v| v.get(*index))
                    .unwrap_or_else(|| panic!("{at}: not in the output"));
                assert_eq!(
                    now.to_bits(),
                    new.to_bits(),
                    "{at}: output {now:e}, table {new:e}"
                );
                // (a value is a moved entity's tolerance by its old and new bits, not by the
                // output's layout, which 21 units lay out 21 ways: a coordinate that moved by
                // exactly a moved tolerance's pair, both bit for bit, would pass as one. Every
                // entity is certified below whichever values match it)
                if row
                    .entities
                    .iter()
                    .any(|e| e.3.to_bits() == old.to_bits() && e.4.to_bits() == new.to_bits())
                {
                    tally.values += 1;
                    continue;
                }
                let entry = (row.case.clone(), key.clone(), *index);
                let (class, body) = other
                    .get(&entry)
                    .unwrap_or_else(|| panic!("{at}: {old:e} -> {new:e} is no moved entity's"));
                other_seen.insert(entry);
                match class.as_str() {
                    "rounding" if ulps(*old, *new) <= 2.0 => tally.rounding += 1,
                    "quadrature" if (new - old).abs() <= 1e-13 * old.abs().max(new.abs()) => {
                        tally.quadrature += 1;
                    }
                    "integration"
                        if key.ends_with("mass_properties")
                            && row.moved.iter().all(|(key, _, old, new)| {
                                key.ends_with("mass_properties")
                                    || row.entities.iter().any(|e| {
                                        e.3.to_bits() == old.to_bits()
                                            && e.4.to_bits() == new.to_bits()
                                    })
                            })
                            && bodies.get(*body).is_some() =>
                    {
                        let b = bodies.get(*body).expect("a body");
                        let bands = mass_bands
                            .entry(*body)
                            .or_insert_with(|| MassBands::of(&k, b, &row.case));
                        match bands.check(*index, *new) {
                            Ok(()) => tally.integration += 1,
                            Err(why) => failures.push(format!("{at}: {old:e} -> {new:e}: {why}")),
                        }
                    }
                    "padding"
                        if row.entities.iter().any(|e| {
                            e.1 && e.4 < e.3
                                && ((new - old).abs() - (e.3 - e.4)).abs()
                                    <= 4.0 * f64::EPSILON * old.abs().max(new.abs())
                        }) && new.abs() < old.abs() =>
                    {
                        tally.padding += 1;
                    }
                    "trim" => {
                        let b = bodies.get(*body).unwrap_or_else(|| panic!("{at}: no body"));
                        // a `record` by its layout, the graph's `geometry` by the value (an end of
                        // the trims' natural intervals, every trim holding it checked)
                        let uses = if key.ends_with("record") {
                            let owner = record_owners(&k, b, true, true).get(*index).copied();
                            let Some(Owner::Trim(e, eu)) = owner else {
                                panic!("{at}: not a UV trim's value");
                            };
                            // (and the trim's record holds the value: the layout is right)
                            let trim = b.edgeuse(eu).expect("edge use").uv_trim_curve.as_ref();
                            assert!(
                                trim.is_some_and(|c| curve_record_values(&k, c)
                                    .iter()
                                    .any(|v| v.to_bits() == new.to_bits())),
                                "{at}: not in its trim's record"
                            );
                            vec![(e, eu)]
                        } else {
                            // the graph's `geometry` by its layout: an end of an edge's interval,
                            // that edge's every trim checked
                            let graph = key
                                .strip_suffix("geometry")
                                .and_then(|p| out.ints.get(&format!("{p}graph")))
                                .unwrap_or_else(|| panic!("{at}: no graph"));
                            let Some((e, end)) = graph_edge_interval(graph, *index) else {
                                panic!("{at}: not an end of an edge's interval");
                            };
                            let walked = crate::units::boolean_merge_p1::Canon::reachable(b);
                            let e = *walked
                                .edges
                                .items
                                .get(e)
                                .unwrap_or_else(|| panic!("{at}: no edge {e}"));
                            let ivl = b.edge(e).expect("edge").interval;
                            let now = if end == 0 { ivl.min() } else { ivl.max() };
                            assert_eq!(now.to_bits(), new.to_bits(), "{at}: the edge's interval");
                            b.edge(e)
                                .expect("edge")
                                .edgeuses
                                .iter()
                                .map(|&eu| (e, eu))
                                .filter(|&(_, eu)| {
                                    b.edgeuse(eu).expect("edge use").uv_trim_curve.is_some()
                                })
                                .collect()
                        };
                        if uses.is_empty() {
                            failures.push(format!("{at}: no UV trim's interval ends at {new:e}"));
                        }
                        let mut covered = true;
                        for (e, eu) in uses {
                            let tol = b.edge(e).expect("edge").tolerance;
                            let key = (row.case.clone(), *body, e.index().to_string());
                            match use_bound(&k, b, e, eu) {
                                UseBound::Bound(x) if x <= tol => {
                                    tally.worst = tally.worst.max(x / tol);
                                }
                                // the trim of an edge in OPEN: open with it (the edge's own
                                // entry is checked below)
                                _ if open.contains_key(&key) => {
                                    covered = false;
                                    tally.open_values += 1;
                                }
                                x => {
                                    covered = false;
                                    failures.push(format!(
                                        "{at}: the trim of edge {} use {}: B {x:?} over {tol:e}",
                                        e.index(),
                                        eu.index()
                                    ));
                                }
                            }
                        }
                        if covered {
                            tally.trim_values += 1;
                        }
                    }
                    "domain" => {
                        let b = bodies.get(*body).unwrap_or_else(|| panic!("{at}: no body"));
                        // a `record` by its layout, a graph's `geometry` by the value
                        let faces = if key.ends_with("record") {
                            match record_owners(&k, b, false, false).get(*index) {
                                // (and the face's record holds the value: the layout is right)
                                Some(&Owner::Face(f))
                                    if faces_with_surface_value(&k, b, *new).contains(&f) =>
                                {
                                    vec![f]
                                }
                                _ => Vec::new(),
                            }
                        } else {
                            faces_with_surface_value(&k, b, *new)
                        };
                        let covered = if faces.is_empty() {
                            Err("no face's surface record".to_string())
                        } else {
                            faces.iter().try_fold(0.0_f64, |w, &f| {
                                face_trims_covered(&k, b, f).map(|x| w.max(x))
                            })
                        };
                        match covered {
                            Ok(w) => {
                                tally.domain += 1;
                                tally.worst = tally.worst.max(w);
                            }
                            Err(why) => failures.push(format!("{at}: {why}")),
                        }
                    }
                    _ => failures.push(format!("{at}: {old:e} -> {new:e} is not `{class}`")),
                }
            }
            // each moved entity: its tolerance covers what it is the tolerance for, and is lower,
            // or raised past what the old one covered
            for &(body, is_edge, index, old, new) in &row.entities {
                let kind = if is_edge { "edge" } else { "vertex" };
                let at = format!("{unit} {} body {body} {kind} {index}", row.case);
                assert!(new != old && new > 0.0, "{at}: {old:e} -> {new:e}");
                let raised = new > old;
                let b = bodies.get(body).unwrap_or_else(|| panic!("{at}: no body"));
                if is_edge {
                    let (e, rec) = b
                        .edges()
                        .iter()
                        .find(|(e, _)| usize::try_from(e.index()) == Ok(index))
                        .unwrap_or_else(|| panic!("{at}: no edge"));
                    assert_eq!(rec.tolerance.to_bits(), new.to_bits(), "{at}: tolerance");
                    // (each face of the edge: its trims' bounds, or the curve's distance to its
                    // surface where the edge holds no trim on it; for a lowered edge a UV line on
                    // any surface with an exact net is enclosed too, as `fc0000`'s edge 73, whose
                    // line trim on its B-spline face 27 is enclosed at 1.0e-8 once WR-495's mate
                    // leaves it there, tangency-labs/solidcraft#21301; a raise keeps the
                    // plane-only enclosure its `loose-raise` entries are recorded against)
                    let (bounds, trimless) = edge_bounds(&k, b, e, new, !raised);
                    tally.trimless += trimless;
                    let mut bad = Vec::new();
                    for x in &bounds {
                        tally.trims += 1;
                        match x {
                            Some(x) if *x <= new => tally.worst = tally.worst.max(x / new),
                            Some(x) => bad.push(format!("B {x:e}")),
                            None => bad.push("B not enclosed".to_string()),
                        }
                    }
                    let key = (row.case.clone(), body, index.to_string());
                    if raised {
                        // a raise: the new tolerance covers every trim, and one trim's bound is
                        // above the old tolerance (in OPEN only as a `loose-raise`: at least one
                        // trim enclosed, none past the old tolerance, every one within the new,
                        // and the new tolerance exactly the entry's, so a raise that moves is
                        // seen; counted open, never proved)
                        let past = bounds.iter().flatten().any(|x| *x > old);
                        if DROP_MARGIN.contains(&(unit, row.case.as_str(), body, index)) {
                            // a raise by `SetUVTrimCurve`'s margin: every trim within the new
                            // tolerance, or the edge in OPEN as `UNCOVERED`, every bound past the
                            // new tolerance past the old as well (the old tolerance did not cover
                            // it either: #20906); and the raise is the drop's, derived on a copy
                            // ([`drop_margin_raise`])
                            if let Err(why) = drop_margin_raise(b, e, old, new) {
                                failures.push(format!("{at}: drop margin not derived: {why}"));
                            } else if bad.is_empty() {
                                assert!(
                                    !open.contains_key(&key),
                                    "{at}: certified, remove it from OPEN"
                                );
                                tally.drop_margin += 1;
                            } else if open.get(&key).is_some_and(|c| c == "UNCOVERED")
                                && bounds
                                    .iter()
                                    .all(|x| x.is_some_and(|x| x <= new || x > old))
                            {
                                open_seen.insert(key);
                                tally.open += 1;
                            } else {
                                failures.push(format!("{at}: drop margin: {bad:?}"));
                            }
                        } else if bad.is_empty() && past {
                            tally.raised += 1;
                        } else if open.get(&key).is_some_and(|c| c == "loose-raise")
                            && !past
                            && bounds.iter().any(Option::is_some)
                            && bounds.iter().flatten().all(|x| *x <= new)
                            && open_tolerance(unit, &key).map(f64::to_bits) == Some(new.to_bits())
                        {
                            open_seen.insert(key);
                            tally.open += 1;
                        } else {
                            failures.push(format!(
                            "{at}: raised {old:e} -> {new:e}: {bad:?}, a bound past old: {past}"
                        ));
                        }
                    } else if bad.is_empty() {
                        tally.edges += 1;
                        assert!(
                            !open.contains_key(&key),
                            "{at}: certified, remove it from OPEN"
                        );
                    } else if let Some(class) = open.get(&key) {
                        // open: the old tolerance does not certify the new geometry either (some
                        // trim's `B` past it, or not enclosed). Not a claim about the old geometry,
                        // which this test does not build: the entry is counted open, never proved.
                        assert!(
                            class != "rounding-bound",
                            "{at}: `rounding-bound` is a vertex class"
                        );
                        // (`not-enclosed`: only the missing enclosure is open, every enclosed
                        // bound within the new tolerance)
                        if class == "not-enclosed"
                            && !(bounds.iter().any(Option::is_none)
                                && bounds.iter().flatten().all(|x| *x <= new))
                        {
                            failures.push(format!(
                                "{at}: {old:e} -> {new:e}: not `not-enclosed`: {bad:?}"
                            ));
                        }
                        if bounds.iter().all(|x| x.is_some_and(|x| x <= old)) {
                            failures.push(format!(
                                "{at}: {old:e} -> {new:e}: certified at the old tolerance, not \
                             the new: {bad:?}"
                            ));
                        }
                        open_seen.insert(key);
                        tally.open += 1;
                    } else {
                        failures.push(format!("{at}: {old:e} -> {new:e}: {bad:?}"));
                    }
                } else {
                    let (v, rec) = b
                        .vertices()
                        .iter()
                        .find(|(v, _)| usize::try_from(v.index()) == Ok(index))
                        .unwrap_or_else(|| panic!("{at}: no vertex"));
                    assert_eq!(rec.tolerance.to_bits(), new.to_bits(), "{at}: tolerance");
                    let key = (row.case.clone(), body, format!("v{index}"));
                    // (a vertex raised to exactly the new tolerance of an edge of its that this row
                    // raises: `edge::set_tolerance` keeps a vertex's tolerance at least its edges',
                    // so it follows that edge, whose own raise is certified above or fails; the
                    // raise is then the edge's, not the vertex's, and the new tolerance must still
                    // cover the ends of every edge of the vertex)
                    let follows_a_raised_edge = || {
                        solidcore::topology::vertex::edges(b, v, None)
                            .expect("edges")
                            .into_iter()
                            .any(|e| {
                                let tol = b.edge(e).expect("edge").tolerance;
                                tol.to_bits() == new.to_bits()
                                    && row.entities.iter().any(|&(eb, ie, ei, eo, en)| {
                                        eb == body
                                            && ie
                                            && usize::try_from(e.index()) == Ok(ei)
                                            && en > eo
                                    })
                            })
                    };
                    let follows = raised && follows_a_raised_edge();
                    if follows && vertex_covers_its_ends(&k, b, v, new) {
                        tally.vertices += 1;
                        assert!(
                            !open.contains_key(&key),
                            "{at}: certified, remove it from OPEN"
                        );
                    } else if raised && !follows && vertex_covers_its_ends(&k, b, v, old) {
                        // (upstream's margin: a vertex the UV trim gaps raise to twice its gap
                        // to an end of its edges, padded, which the old tolerance covered already; the
                        // new one must still cover every end)
                        if VERTEX_MARGIN.iter().any(|m| m.0 == unit)
                            && vertex_is_twice_its_end_gap(&k, b, v, new)
                            && vertex_covers_its_ends(&k, b, v, new)
                        {
                            tally.vertex_margin += 1;
                        } else {
                            failures.push(format!("{at}: raised {old:e} -> {new:e}: old covered"));
                        }
                    } else if vertex_covers_its_ends(&k, b, v, new) {
                        tally.vertices += 1;
                        assert!(
                            !open.contains_key(&key),
                            "{at}: certified, remove it from OPEN"
                        );
                    } else if open.contains_key(&key) && !vertex_covers_its_ends(&k, b, v, old) {
                        // open: neither tolerance covers the new edge ends (the old geometry is
                        // not built here: counted open, never proved)
                        if open.get(&key).is_some_and(|c| c == "rounding-bound") {
                            assert!(
                                all_far(&[rec.point]),
                                "{at}: `rounding-bound` near the origin"
                            );
                        }
                        open_seen.insert(key);
                        tally.open += 1;
                    } else {
                        failures.push(format!("{at}: {old:e} -> {new:e}: an edge end is farther"));
                    }
                }
            }
        }));
        if let Err(p) = checked {
            let why = p
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a non-string panic".into());
            failures.push(format!("{unit} {}: {why}", row.case));
        }
    }
    println!("{unit}: {tally:?}");
    let margin = VERTEX_MARGIN
        .iter()
        .find(|m| m.0 == unit)
        .map_or(0, |m| m.1);
    if tally.vertex_margin != margin {
        failures.push(format!(
            "{unit}: {} vertices at upstream's margin, VERTEX_MARGIN pins {margin}",
            tally.vertex_margin
        ));
    }
    let open_keys: std::collections::BTreeSet<_> = open.keys().cloned().collect();
    if open_seen != open_keys {
        failures.push(format!(
            "{unit}: OPEN entries not reached (or reached but not listed): {:?}",
            open_keys
                .symmetric_difference(&open_seen)
                .collect::<Vec<_>>()
        ));
    }
    let other_keys: std::collections::BTreeSet<_> = other.keys().cloned().collect();
    if other_seen != other_keys {
        failures.push(format!(
            "{unit}: OTHER entries not reached (or reached but not listed): {:?}",
            other_keys
                .symmetric_difference(&other_seen)
                .collect::<Vec<_>>()
        ));
    }
    assert!(
        failures.is_empty(),
        "{unit}: {} not certified:\n{}",
        failures.len(),
        failures.join("\n")
    );
    tally
}

macro_rules! certified_units {
    ($($name:ident: $unit:literal,)*) => {
        $(
            #[test]
            fn $name() {
                let t = certify($unit);
                assert!(t.values + t.rounding + t.quadrature + t.integration + t.padding + t.trim_values + t.domain > 0, "{t:?}");
            }
        )*
    };
}

certified_units! {
    api_primitives: "primitive.api_primitives",
    primitive_creation_p1: "primitive.primitive_creation_p1",
    fillet_executive_p3: "blend.fillet_executive_p3",
    feature_executive: "blend.feature_executive",
    offset_geometry_creation: "offset.offset_geometry_creation",
    stitch_p1: "heal.stitch_p1",
    stitch_p2: "heal.stitch_p2",
    brep: "query.brep",
    face_p2: "query.face_p2",
    api_files: "topology.api_files",
    brep_cutting: "topology.brep_cutting",
    brep_local_operation: "topology.brep_local_operation",
    brep_mirror: "topology.brep_mirror",
    brep_p10: "topology.brep_p10",
    brep_p2: "topology.brep_p2",
    brep_p4: "topology.brep_p4",
    edgeuse_p3: "topology.edgeuse_p3",
    face_p3: "topology.face_p3",
}

/// An edge that holds a UV trim on one of its faces only is bounded on the other against
/// that face's surface ([`edge_bounds`]): a box edge with its trims made on its first face, its
/// second face's surface then swapped for that of a face the edge does not touch (so the edge
/// lies up to the box's size off it). The first face's trims still certify; the second face's
/// bound does not, where bounding the trims alone saw nothing wrong (#18166 review).
#[test]
fn an_edge_face_without_a_trim_is_bounded_against_its_surface() {
    let mut k = Kernel::default();
    let mut b = solidcore::primitive::api_primitives::create_box(
        &mut k,
        Point3::new(0.0, 0.0, 0.0),
        10.0,
        20.0,
        30.0,
    )
    .expect("a box");
    let e = b.edges().iter().map(|(e, _)| e).next().expect("an edge");
    let faces = edge::faces(&b, e, None).expect("faces");
    assert_eq!(faces.len(), 2);
    let uses = b.edge(e).expect("edge").edgeuses.clone();
    for &eu in &uses {
        if eu1::face(&b, eu).expect("face") == Some(faces[0]) {
            solidcore::topology::edgeuse::p3::get_or_create_uv_trim_curve(
                &k, &mut b, eu, false, false, true,
            )
            .expect("a trim")
            .status
            .expect("a trim");
        }
    }
    // (the box's own trims, or a trim made with its mate's, are dropped from the second face:
    // the edge must lie on one face without a trim)
    for &eu in &uses {
        if eu1::face(&b, eu).expect("face") == Some(faces[1]) {
            b.edgeuse_mut(eu).expect("use").uv_trim_curve = None;
        }
    }
    let on_second = |b: &Brep| {
        uses.iter()
            .filter(|&&eu| eu1::face(b, eu).expect("face") == Some(faces[1]))
            .any(|&eu| b.edgeuse(eu).expect("use").uv_trim_curve.is_some())
    };
    assert!(!on_second(&b), "the second face holds no trim");
    let tol = b.edge(e).expect("edge").tolerance;
    let certified = |bounds: &[Option<f64>]| bounds.iter().all(|x| x.is_some_and(|x| x <= tol));
    let (bounds, trimless) = edge_bounds(&k, &b, e, tol, false);
    assert_eq!(trimless, 1, "{bounds:?}");
    assert!(bounds.len() >= 2 && certified(&bounds), "{bounds:?}");
    let others: Vec<FaceId> = b
        .faces()
        .iter()
        .map(|(f, _)| f)
        .filter(|f| !faces.contains(f))
        .collect();
    assert_eq!(others.len(), 4);
    for o in others {
        let mut moved = b.clone_standing_for_self().expect("a copy");
        let surface = moved.face(o).expect("face").surface.clone();
        moved.face_mut(faces[1]).expect("face").surface = surface;
        let (bounds, trimless) = edge_bounds(&k, &moved, e, tol, false);
        assert_eq!(trimless, 1);
        assert!(!certified(&bounds), "face {}: {bounds:?}", o.index());
        // (the trims alone still certify)
        let trims: Vec<Option<f64>> = uses
            .iter()
            .filter_map(|&eu| match use_bound(&k, &moved, e, eu) {
                UseBound::NoTrim => None,
                UseBound::Open => Some(None),
                UseBound::Bound(x) => Some(Some(x)),
            })
            .collect();
        assert!(!trims.is_empty() && certified(&trims), "{trims:?}");
    }
}

/// #18166 regression: `heal.stitch_p2` `cov_tjunc8_do_cand_v` joins an edge onto edge 3,
/// which keeps its own curve for the joined edge's face, 2.427e-4 from that face's surface,
/// and upstream raises the tolerance only to the two curves' distance (`GlueEdges`,
/// `UpdateObjectTolerance`): edge 3 was left at 2.181e-4. When the stitch ends it now raises
/// the tolerance to the kept curve's proved distance to every face its joins gave it without
/// a trim (`topology::edgeuse::p3::cover_joined_faces`), so every edge of the stitched body is within
/// its tolerance of each face on which it holds no trim ([`face_bound`]).
#[test]
fn a_stitch_join_keeps_its_edge_covering_the_faces_it_joins() {
    let unit = "heal.stitch_p2";
    let runner = crate::registry()
        .into_iter()
        .find(|u| u.id() == unit)
        .expect("the unit");
    let ctx = CaseContext {
        root: repo_root(),
        seeds: 16,
    };
    let cases = runner.cases(&ctx).expect("cases");
    let case = cases
        .iter()
        .find(|c| c.name == "cov_tjunc8_do_cand_v")
        .expect("the case");
    super::watch_written();
    let out = runner.run_rust(case);
    let bodies = super::take_written();
    out.expect("the case runs");
    let k = Kernel::default();
    let mut bad = Vec::new();
    let mut checked = 0;
    for (i, b) in bodies.iter().enumerate() {
        for (e, rec) in b.edges().iter() {
            for f in edge::faces(b, e, None).expect("faces") {
                let trimmed = rec.edgeuses.iter().any(|&eu| {
                    eu1::face(b, eu).expect("face") == Some(f)
                        && b.edgeuse(eu).expect("use").uv_trim_curve.is_some()
                });
                if trimmed {
                    continue;
                }
                checked += 1;
                let x = face_bound(&k, b, e, f, rec.tolerance);
                if !matches!(x, Some(x) if x <= rec.tolerance) {
                    bad.push(format!(
                        "body {i} edge {} face {}: tol {:e}, B {x:?}",
                        e.index(),
                        f.index(),
                        rec.tolerance
                    ));
                }
            }
        }
    }
    assert!(checked > 0, "no face without a trim");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The bodies `unit`'s case `name` writes.
fn stitched_bodies(unit: &str, name: &str) -> Vec<Brep> {
    let runner = crate::registry()
        .into_iter()
        .find(|u| u.id() == unit)
        .expect("the unit");
    let ctx = CaseContext {
        root: repo_root(),
        seeds: 16,
    };
    let cases = runner.cases(&ctx).expect("cases");
    let case = cases.iter().find(|c| c.name == name).expect("the case");
    super::watch_written();
    let out = runner.run_rust(case);
    let bodies = super::take_written();
    out.expect("the case runs");
    bodies
}

/// The largest distance between a straight edge and what each of its faces has for it, for
/// `e` on planes only: on a face where a use of `e` holds a UV trim, that trim's image; on any
/// other face, the plane itself. An edge, its trims and the planes are all affine here (two
/// control points, no weights, which this asserts), so the difference of an edge and its
/// trim's image is affine in their shared parameter and its length is largest at an end: the
/// two ends give the true gap, not a sample of it. Returned with a bound on the rounding of
/// these evaluations, from the size of the numbers in them.
fn straight_edge_gap(k: &Kernel, b: &Brep, e: EdgeId) -> (f64, f64) {
    let rec = b.edge(e).expect("edge");
    let straight = |c: &Curve| match c.kind() {
        CurveKind::Line(_) => true,
        CurveKind::BSpline(bs) => bs
            .gw_nurb()
            .is_some_and(|n| n.degree() == 1 && n.n() == 1 && !n.is_rational()),
        _ => false,
    };
    let curve = rec.curve.as_ref().expect("a curve");
    assert!(straight(curve), "edge {} is not straight", e.index());
    let ends = [rec.interval.min(), rec.interval.max()];
    let mut gap = 0.0_f64;
    let mut size = 0.0_f64;
    for f in edge::faces(b, e, None).expect("faces") {
        let surface = b.face(f).expect("face").surface.as_ref().expect("surface");
        let SurfaceKind::Plane(plane) = surface.kind() else {
            panic!("edge {}: a face that is not a plane", e.index());
        };
        let corner = surface
            .evaluate_point(k, solidcore::math::Point2::new(0.0, 0.0))
            .expect("the plane's corner");
        let trims: Vec<&Curve> = rec
            .edgeuses
            .iter()
            .filter(|&&eu| eu1::face(b, eu).expect("face") == Some(f))
            .filter_map(|&eu| b.edgeuse(eu).expect("edge use").uv_trim_curve.as_ref())
            .collect();
        for t in ends {
            let p = curve.evaluate_point(k, t).expect("a point");
            size = size.max(p.max_dimension()).max(corner.max_dimension());
            for trim in &trims {
                assert!(straight(trim), "edge {}: a curved trim", e.index());
                let uv = trim.evaluate_point(k, t).expect("a UV point");
                let image = surface
                    .evaluate_point(k, solidcore::math::Point2::new(uv.x, uv.y))
                    .expect("the trim's image");
                gap = gap.max(p.distance(image));
            }
            if trims.is_empty() {
                gap = gap.max((p - corner).dot(plane.evaluate_normal()).abs());
            }
        }
    }
    // each coordinate is a few products and sums of numbers of at most `2 * size` (the planes'
    // sides are under twice the edges' coordinates), so 32 unit roundings of it cover them
    (gap, 32.0 * f64::EPSILON * size)
}

/// `primitive.api_primitives` `gen1108` builds a pyramid whose 8 edges are lines 5.5e8 to 7.8e8
/// long, with a tolerance of 1e-5. The stitch's cover (#18166) used to raise all of them, to
/// 2.4e-5 to 3.5e-5, because its bound of a UV trim on a plane was no better than that at this
/// size. tangency-labs/solidcraft#35384 bounds a straight edge on a plane directly, within
/// 1e-5, and none is raised. That is right: in exact rational arithmetic on the body's own
/// numbers the largest gap between an edge and a trim's image is 1.6e-7. So every edge keeps
/// its 1e-5, and the true gap ([`straight_edge_gap`]), rounding included, is within it.
#[test]
fn a_stitch_cover_leaves_long_straight_edges_that_cover_their_trims() {
    let bodies = stitched_bodies("primitive.api_primitives", "gen1108");
    let k = Kernel::default();
    let mut checked = 0;
    for (i, b) in bodies.iter().enumerate() {
        for (e, rec) in b.edges().iter() {
            checked += 1;
            let (gap, rounding) = straight_edge_gap(&k, b, e);
            println!("body {i} edge {}: gap {gap:e} + {rounding:e}", e.index());
            assert!(
                gap + rounding <= rec.tolerance,
                "body {i} edge {}: gap {gap:e} + {rounding:e}, tolerance {:e}",
                e.index(),
                rec.tolerance
            );
            assert_eq!(rec.tolerance, 1.0e-5, "body {i} edge {}", e.index());
        }
    }
    assert!(checked >= 8, "{checked} edges");
}

/// The check above sees a trim that is off: the same pyramid with one trim moved so that its
/// image is about 2e-5 from its edge has a gap past the tolerance.
#[test]
fn a_moved_trim_of_a_long_straight_edge_is_seen() {
    let mut bodies = stitched_bodies("primitive.api_primitives", "gen1108");
    let k = Kernel::default();
    let b = bodies.first_mut().expect("a body");
    let (e, eu) = b
        .edges()
        .iter()
        .find_map(|(e, rec)| {
            let eu = *rec
                .edgeuses
                .iter()
                .find(|&&eu| b.edgeuse(eu).expect("use").uv_trim_curve.is_some())?;
            Some((e, eu))
        })
        .expect("a trimmed edge");
    let f = eu1::face(b, eu).expect("face").expect("a face");
    let surface = b.face(f).expect("face").surface.clone().expect("surface");
    let p2 = |x: f64, y: f64| solidcore::math::Point2::new(x, y);
    let at = |x: f64, y: f64| surface.evaluate_point(&k, p2(x, y)).expect("a point");
    let ivl = b.edge(e).expect("edge").interval;
    let trim = b
        .edgeuse(eu)
        .expect("use")
        .uv_trim_curve
        .clone()
        .expect("trim");
    let end = |t: f64| trim.evaluate_point(&k, t).expect("a UV point");
    let (p, q) = (end(ivl.min()), end(ivl.max()));
    // across the trim, by 2e-5 over the length of that side of the plane
    let (dx, dy) = if (p.x - q.x).abs() > (p.y - q.y).abs() {
        (0.0, 2.0e-5 / at(0.0, 0.0).distance(at(0.0, 1.0)))
    } else {
        (2.0e-5 / at(0.0, 0.0).distance(at(1.0, 0.0)), 0.0)
    };
    let moved = |v: Point3| Point3::new(v.x + dx, v.y + dy, 0.0);
    b.edgeuse_mut(eu).expect("use").uv_trim_curve = Some(Curve::from(
        solidcore::curve::line::Line::from_points(moved(p), moved(q), 2),
    ));
    let (gap, _) = straight_edge_gap(&k, b, e);
    assert!((1.0e-5..4.0e-5).contains(&gap), "gap {gap:e}");
}

/// #18166 regression: `heal.stitch_p1` `cov_tjunc9_into_shell` raises vertex 22 with an edge
/// its stitch cover raised (`edge::set_tolerance` keeps a vertex at least its edges'
/// tolerance), but an edge of that vertex ends 1.02 from it, under 1.1e-3. When the cover
/// raises an edge it now raises each of the edge's vertices to its proved distance to the
/// ends of all its edges (`topology::edgeuse::p3` `cover_vertex_ends`), so every vertex of
/// the stitched body covers its edges' ends ([`vertex_covers_its_ends`]).
#[test]
fn a_stitch_cover_keeps_its_vertices_covering_their_edges_ends() {
    let bodies = stitched_bodies("heal.stitch_p1", "cov_tjunc9_into_shell");
    let k = Kernel::default();
    let mut bad = Vec::new();
    let mut checked = 0;
    for (i, b) in bodies.iter().enumerate() {
        for (v, rec) in b.vertices().iter() {
            if solidcore::topology::vertex::edges(b, v, None)
                .expect("edges")
                .is_empty()
            {
                continue;
            }
            checked += 1;
            if !vertex_covers_its_ends(&k, b, v, rec.tolerance) {
                bad.push(format!(
                    "body {i} vertex {}: tol {:e}",
                    v.index(),
                    rec.tolerance
                ));
            }
        }
    }
    assert!(checked > 0, "no vertex with an edge");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// What leaves edge `e` of `b` uncovered: each of its trims ([`trim_bounds`]) and each face on
/// which it holds no trim ([`face_bound`]) whose enclosure is not within its tolerance; and how
/// many trims and faces were checked.
fn uncovered(k: &Kernel, b: &Brep, e: EdgeId) -> (Vec<String>, usize) {
    let rec = b.edge(e).expect("edge");
    let mut bad = Vec::new();
    let mut checked = 0;
    for x in trim_bounds(k, b, e) {
        checked += 1;
        if !matches!(x, Some(x) if x <= rec.tolerance) {
            bad.push(format!("trim: tol {:e}, B {x:?}", rec.tolerance));
        }
    }
    for f in edge::faces(b, e, None).expect("faces") {
        let trimmed = rec.edgeuses.iter().any(|&eu| {
            eu1::face(b, eu).expect("face") == Some(f)
                && b.edgeuse(eu).expect("use").uv_trim_curve.is_some()
        });
        if trimmed {
            continue;
        }
        checked += 1;
        let x = face_bound(k, b, e, f, rec.tolerance);
        if !matches!(x, Some(x) if x <= rec.tolerance) {
            bad.push(format!(
                "face {}: tol {:e}, B {x:?}",
                f.index(),
                rec.tolerance
            ));
        }
    }
    (bad, checked)
}

/// #18166 regression: the stitch covers the faces its joins give an edge when the operation
/// ends, on the trims and faces it ends with, not at the join. `heal.stitch_p1` `cov_cube4_stitch`
/// joins a face to edge 28 that holds no trim yet; a join-time cover raised the edge from 1e-5
/// to 1.0237e-5, past anything the result needs: the stitch then fits trims on both of the
/// edge's faces, and the edge's tolerance is the larger of their enclosures `B` exactly
/// (1.0119866231728448e-5, the raise a corner fix made to cover the trim it moved), with
/// nothing added by the join. Edge 17 of the same body ends with no trim on the face its join
/// gave it: its tolerance covers that face's enclosure after the stitch's orientation reverses
/// the face's surface (the cover at the end of the stitch, 1.20009989803294e-5, is the
/// enclosure before it, which comes out 2.4e-19 larger on the reversed surface). Both edges
/// are within their tolerance of every trim and every trimless face.
#[test]
fn a_stitch_covers_its_joins_on_the_final_trims() {
    let k = Kernel::default();
    let bodies = stitched_bodies("heal.stitch_p1", "cov_cube4_stitch");
    let b = bodies.first().expect("the stitched body");
    let e28 = EdgeId::from_index(28);
    let trims: Vec<f64> = trim_bounds(&k, b, e28)
        .into_iter()
        .map(|x| x.expect("an enclosed trim of edge 28"))
        .collect();
    assert_eq!(trims.len(), 2, "edge 28: a trim on each face");
    let needed = trims.iter().copied().fold(0.0_f64, f64::max);
    assert_eq!(
        b.edge(e28).expect("edge 28").tolerance.to_bits(),
        needed.to_bits(),
        "edge 28: the tolerance is its trims' largest B, {needed:e}"
    );
    let mut bad = Vec::new();
    for e in [EdgeId::from_index(17), e28] {
        let (x, checked) = uncovered(&k, b, e);
        assert!(checked > 0, "edge {}: nothing checked", e.index());
        bad.extend(x.into_iter().map(|x| format!("edge {}: {x}", e.index())));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// #18166 regression: `heal.stitch_p1` `cov_tjunc11_stitch` gives edge 12 a face by a join and
/// ends with no trim of the edge there; the edge ends within its tolerance of that face's
/// enclosure and of every trim. The cover at the end of the stitch raises it to the face's
/// enclosure, 1.0687382852519145e-5, and the orientation that follows reverses the face's
/// surface, on which the same enclosure is 1.0687382852519804e-5; the edge is kept covering
/// the face across it.
#[test]
fn a_stitch_covers_the_faces_its_joins_give_an_edge() {
    let k = Kernel::default();
    let bodies = stitched_bodies("heal.stitch_p1", "cov_tjunc11_stitch");
    let b = bodies.first().expect("the stitched body");
    let (bad, checked) = uncovered(&k, b, EdgeId::from_index(12));
    assert!(checked > 0, "edge 12: nothing checked");
    assert!(bad.is_empty(), "edge 12: {}", bad.join("\n"));
}

/// #18162 regression: `heal.stitch_p2` `cov_tjunc11_do_nonmanifold_gaps` closes a corner's
/// UV gap by moving the ends of two trims onto the vertex's UV point
/// (`topology::face::p2::fix_uv_trim_curves_notified`, upstream `sm_FixUVTrimCurves`) after
/// their edges' tolerances were set. A step of 1.4e-7 in UV is 1.4e-5 in 3D on those faces,
/// and upstream leaves the tolerances as they were: edge 0 kept 1.311e-5 (upstream) under a
/// trim 1.424e-5 away. Every edge of the stitched body now has each of its trims within
/// its tolerance by the enclosure `B` ([`trim_bounds`]). Edge 35 retains a natural side
/// on a spline face. Its tolerance must be exactly the larger of the trim's enclosure
/// and the bound on the opposite face, where the edge holds no trim.
#[test]
fn stitched_corner_fix_keeps_its_edges_covering_their_trims() {
    let unit = "heal.stitch_p2";
    let runner = crate::registry()
        .into_iter()
        .find(|u| u.id() == unit)
        .expect("the unit");
    let ctx = CaseContext {
        root: repo_root(),
        seeds: 16,
    };
    let cases = runner.cases(&ctx).expect("cases");
    let case = cases
        .iter()
        .find(|c| c.name == "cov_tjunc11_do_nonmanifold_gaps")
        .expect("the case");
    super::watch_written();
    let out = runner.run_rust(case);
    let bodies = super::take_written();
    out.expect("the case runs");
    let k = Kernel::default();
    let body = bodies.first().expect("the stitched body");
    let edge = EdgeId::from_index(35);
    let tolerance = body.edge(edge).unwrap().tolerance;
    let (bounds, trimless) = edge_bounds(&k, body, edge, tolerance, false);
    assert_eq!(trimless, 1, "edge 35 has one face without a trim");
    let [Some(first), Some(second)] = bounds.as_slice() else {
        panic!("edge 35 needs a trim and a face enclosure: {bounds:?}");
    };
    assert_eq!(tolerance, first.max(*second));
    let mut bad = Vec::new();
    let mut trims = 0;
    for (i, b) in bodies.iter().enumerate() {
        for (e, rec) in b.edges().iter() {
            for x in trim_bounds(&k, b, e) {
                trims += 1;
                if !matches!(x, Some(x) if x <= rec.tolerance) {
                    bad.push(format!(
                        "body {i} edge {}: tol {:e}, B {x:?}",
                        e.index(),
                        rec.tolerance
                    ));
                }
            }
        }
    }
    assert!(trims > 0, "no trims");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A row that does not match its run fails naming every mismatched value and tolerance, with
/// the row as the run gives it (an entity the run no longer has keeps the table's tolerance),
/// which parses back as a row; a row that matches gives no report.
#[test]
fn a_mismatched_row_reports_all_of_its_values_and_the_runs_row() {
    let row = Row {
        case: "c".into(),
        moved: vec![
            ("result_geometry".into(), 1, 8e-5, 7e-5),
            ("result_geometry".into(), 2, 8e-5, 7e-5),
        ],
        entities: vec![(0, true, 3, 8e-5, 7e-5), (0, false, 4, 8e-5, 7e-5)],
    };
    let values =
        std::collections::BTreeMap::from([("result_geometry".to_string(), vec![0.0, 6e-5, 7e-5])]);
    let matching = |_: usize, _: bool, _: usize| Some(7e-5);
    let mut all = values.clone();
    all.insert("result_geometry".into(), vec![0.0, 7e-5, 7e-5]);
    assert!(mismatch_report("u", &row, &all, matching).is_none());
    let run = |_: usize, is_edge: bool, _: usize| is_edge.then_some(6e-5);
    let report = mismatch_report("u", &row, &values, run).expect("a report");
    assert!(
        report.contains("result_geometry[1]: table 7e-5"),
        "{report}"
    );
    assert!(!report.contains("result_geometry[2]"), "{report}");
    assert!(report.contains("body 0 edge 3: table 7e-5"), "{report}");
    assert!(
        report.contains("body 0 vertex 4: table 7e-5 (0x3f12599ed7c6fbd2), run: no vertex"),
        "{report}"
    );
    let pasted = report
        .rsplit("the row as this run gives it: ")
        .next()
        .expect("the row");
    let v: serde_json::Value = serde_json::from_str(pasted).expect("a row that parses");
    assert_eq!(v[2][0][3].as_f64(), Some(6e-5));
    assert_eq!(v[2][1][3].as_f64(), Some(7e-5));
    assert_eq!(v[3][0][4].as_f64(), Some(6e-5));
    assert_eq!(v[3][1][1].as_str(), Some("v"));
    assert_eq!(v[3][1][4].as_f64(), Some(7e-5));
}

/// The run's number stands in for the table's only where it is certified: a mass property named
/// so, and a tolerance that moved in its last digits. Any other move is still reported.
#[test]
fn only_certified_numbers_are_taken_from_the_run() {
    let key = |k: &str| k.to_string();
    let row = Row {
        case: "c".into(),
        moved: vec![
            (key("mass_properties"), 0, 2.0, 1.0),
            (key("mass_properties"), 1, 2.0, 1.0),
            (key("result_geometry"), 0, 8e-5, 7e-5),
            (key("result_geometry"), 1, 9e-5, 6e-5),
        ],
        entities: vec![(0, true, 3, 8e-5, 7e-5), (0, true, 4, 9e-5, 6e-5)],
    };
    let hair = 7e-5 * (1.0 + 1e-8);
    let values = std::collections::BTreeMap::from([
        (key("mass_properties"), vec![1.5, 1.5]),
        (key("result_geometry"), vec![hair, 6.1e-5]),
    ]);
    let run = |_: usize, _: bool, i: usize| Some(if i == 3 { hair } else { 6.1e-5 });
    let taken = with_the_runs_numbers(&row, &values, run, |k, i| k == "mass_properties" && i == 0);
    let new: Vec<f64> = taken.moved.iter().map(|m| m.3).collect();
    assert_eq!(new, [1.5, 1.0, hair, 6e-5]);
    assert_eq!(taken.entities[0].4, hair);
    assert_eq!(taken.entities[1].4, 6e-5);
    let report = mismatch_report("u", &taken, &values, run).expect("two moves are left");
    assert!(report.contains("mass_properties[1]") && report.contains("result_geometry[1]"));
    assert!(!report.contains("mass_properties[0]") && !report.contains("result_geometry[0]"));
}
