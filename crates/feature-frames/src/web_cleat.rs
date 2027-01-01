//! Web cleats: layout choices, bounds validation and geometric detailing checks for double or
//! single angle cleats bolted to a beam web and a support face (column flange, column web or
//! girder web).
//!
//! Pure geometry (frames, extents, hole positions, root-fillet clearances, 3D bolt clash and
//! wrench clearance) lives in [`cad_geom::cleat_layout`]. This module holds the feature's bounds,
//! support-side rules, optional detailing limits and human-readable check messages, performing no
//! strength calculations.

use cad_geom::cleat_layout::{self, BoltClashInput};
use cad_values::{Plane, Vec3};

pub use cad_geom::cleat_layout::{BoltClash, CleatExtents, CleatFrame, CleatSide, CleatSides, SupportHole, WebHole, WrenchClearance};

use crate::{Refused, Result};

/// Most vertical bolt rows a web cleat connection accepts.
pub const MAX_ROWS: usize = 64;
/// Largest length or dimension (mm) accepted as a valid input.
pub const MAX_DIMENSION: f64 = 1e5;
/// Smallest bolt hole diameter `d0` (mm) accepted as a valid input.
pub const MIN_HOLE_DIAMETER: f64 = 1.0;

/// Comparison tolerance (mm), matching [`cad_geom::cleat_layout::EPS`].
const TOL: f64 = cleat_layout::EPS;

fn invalid(reason: &'static str) -> Refused {
    Refused { operation: "web_cleat", reason }
}

/// Which face of the supporting member the cleats bolt onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupportKind {
    /// Column flange face: cleats sit on the outside of the flange.
    Flange,
    /// Column web face: cleats fit sideways between the column's flanges.
    Web,
    /// Girder web face: cleats fit vertically between the girder's top and bottom flanges.
    GirderWeb,
}

/// Optional detailing limits on hole spacings and edge distances (mm).
///
/// Leave every field as `None` to run pure geometric fit and clash checks with no rule set. When
/// supplied (for example from shared frame fabrication rules), values below a minimum produce a
/// [`Severity::Error`] finding and values above a maximum produce a [`Severity::Warning`] finding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FabricationLimits {
    /// Minimum end distance `e1` along the load direction (cleat ends and beam web end).
    pub min_end_distance: Option<f64>,
    /// Minimum edge distance `e2` across the load direction (cleat legs and support flange).
    pub min_edge_distance: Option<f64>,
    /// Minimum vertical bolt pitch `p1` between adjacent rows.
    pub min_pitch: Option<f64>,
    /// Minimum transverse gauge `p2` between the two support bolt lines (two-cleat case).
    pub min_gauge: Option<f64>,
    /// Maximum end or edge distance (advisory, typically for exposed steel).
    pub max_edge_distance: Option<f64>,
    /// Maximum vertical pitch or transverse gauge (advisory, typically for exposed steel).
    pub max_pitch: Option<f64>,
}

/// Input geometry, bolt envelope, layout and optional detailing limits for a web cleat connection
/// (all lengths in mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WebCleatInput {
    /// Beam web thickness `t_w`.
    pub beam_web_thickness: f64,
    /// Straight flat depth `d` of the beam web between its root fillets (`h - 2*t_f - 2*r`).
    pub beam_web_straight_depth: f64,
    /// Beam flange width `b` (checked against the support web's straight depth when bolting to a
    /// column web).
    pub beam_width: f64,

    /// Whether the cleats bolt onto a support flange, a column web, or a girder web.
    pub support_kind: SupportKind,
    /// Thickness of the bolted support element (`t_f` for a flange, `t_w` for a web).
    pub support_thickness: f64,
    /// Width of the support flange (used when `support_kind == SupportKind::Flange`).
    pub support_width: f64,
    /// Web thickness of the support (used for flange root-fillet clearance).
    pub support_web_thickness: f64,
    /// Root fillet radius `r1` of the support section (used for flange root-fillet clearance).
    pub support_root_radius: f64,
    /// Straight flat depth `d` of the support web between its root fillets (used when
    /// `support_kind` is `SupportKind::Web` or `SupportKind::GirderWeb`).
    pub support_straight_depth: f64,
    /// Optional available height of the support along `z` (warns when shorter than the cleats).
    pub support_height: Option<f64>,

    /// Width of the cleat leg bolted to the beam web (along `+x`).
    pub angle_leg_web: f64,
    /// Width of the cleat leg bolted to the support face (along `±y`).
    pub angle_leg_sup: f64,
    /// Leg thickness `t` of the angle cleat.
    pub angle_thickness: f64,
    /// Inner root fillet radius `r1` of the angle cleat.
    pub angle_root_radius: f64,
    /// Whether cleats sit on both sides of the beam web or on one side only.
    pub sides: CleatSides,

    /// Number of vertical bolt rows along `z` (`1..=MAX_ROWS`).
    pub n_rows: usize,
    /// Vertical bolt pitch `p1` between adjacent rows.
    pub pitch: f64,
    /// End distance `e1` from the top and bottom cleat ends to the outermost bolt rows.
    pub end_distance: f64,
    /// Gauge `g_web` from the angle heel to the web-bolt line (along `+x`).
    pub g_web: f64,
    /// Gauge `g_sup` from the angle heel to the support-bolt line (along `±y`).
    pub g_sup: f64,
    /// Erection clearance gap between the support face (`x = 0`) and the beam end.
    pub gap: f64,

    /// Bolt hole diameter `d0`.
    pub hole_diameter: f64,
    /// Bounding radius of the web bolt (nut / washer / head) inside the cleat corner.
    pub web_bolt_radius: f64,
    /// Bounding radius of the support bolt (head / washer / nut) inside the cleat corner.
    pub sup_bolt_radius: f64,
    /// Bounding radius of the support bolt (washer / nut / head) on the far side of the support
    /// element (used for support flange root-fillet and support web fit checks).
    pub sup_bolt_back_radius: f64,
    /// Protrusion of the web bolt along `±y` past the inner face of the cleat's web leg.
    pub web_bolt_protrusion: f64,
    /// Protrusion of the support bolt along `+x` past the inner face of the cleat's support leg.
    pub sup_bolt_protrusion: f64,
    /// Optional socket / wrench outer radius for installation clearance warnings.
    pub socket_radius: Option<f64>,

    /// Optional minimum/maximum spacing and edge limits (none by default).
    pub limits: FabricationLimits,
}

/// Severity of a web cleat layout check finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Geometric interference, out-of-bounds hole, or violated minimum detailing limit.
    Error,
    /// Advisory finding (tight wrench clearance, short support, or exposed-steel maximum).
    Warning,
}

/// Machine-readable identifier for a web cleat layout check finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleatCheckCode {
    /// Cleat length `L` exceeds the beam web's straight depth `d`.
    CleatTooTall,
    /// Web-leg hole extends past the outer edge of the cleat's web leg.
    HoleOffWebLeg,
    /// Support-leg hole extends past the outer edge of the cleat's support leg.
    HoleOffSupportLeg,
    /// Edge distance on the cleat's web leg is below `min_edge_distance`.
    WebLegEdgeTooSmall,
    /// Edge distance on the cleat's support leg is below `min_edge_distance`.
    SupportLegEdgeTooSmall,
    /// End distance `e1` on the cleat ends breaks out of the end or is below `min_end_distance`.
    EndDistanceTooSmall,
    /// Vertical bolt pitch `p1` causes overlapping holes or is below `min_pitch`.
    PitchTooSmall,
    /// Transverse gauge `w` between the two support bolt lines causes overlapping holes or is
    /// below `min_gauge`.
    GaugeTooSmall,
    /// An end or edge distance exceeds `max_edge_distance` (warning).
    EdgeTooLarge,
    /// Vertical pitch or transverse gauge exceeds `max_pitch` (warning).
    PitchTooLarge,
    /// Web bolt hole runs off the beam web end (`g_web - d0 / 2 < gap`).
    HoleOffBeamWebEnd,
    /// End distance on the beam web (`g_web - gap`) is below `min_end_distance`.
    BeamWebEndTooSmall,
    /// Web bolt bearing envelope bites onto the cleat's inner root fillet `r1`.
    RootRadiusWeb,
    /// Support bolt bearing envelope bites onto the cleat's inner root fillet `r1`.
    RootRadiusSupport,
    /// Web bolts and support bolts collide in 3D inside the cleat corner.
    BoltClash3d,
    /// Wrench / socket clearance inside the cleat corner is tight (warning).
    WrenchClearanceTight,
    /// Support bolt hole extends past the edge of the support flange.
    HoleOffSupportFlange,
    /// Edge distance on the support flange is below `min_edge_distance`.
    SupportFlangeEdgeTooSmall,
    /// Support bolt envelope bites onto the support's flange-to-web root fillet.
    SupportFlangeRoot,
    /// Lateral width of beam and cleat(s) exceeds the column web's straight depth.
    SupportWebTooNarrow,
    /// Cleat length `L` exceeds the girder web's straight depth.
    GirderWebTooShallow,
    /// Support bolt envelope extends past the support web's straight depth (sideways on a column
    /// web, or vertically on a girder web).
    SupportWebBoltFit,
    /// Support height is shorter than the cleat length `L` (warning).
    SupportTooShort,
}

/// One geometric or detailing finding produced by [`plan`].
#[derive(Clone, Debug, PartialEq)]
pub struct CleatFinding {
    /// Machine-readable check code.
    pub code: CleatCheckCode,
    /// Error or warning severity.
    pub severity: Severity,
    /// Measured geometric quantity (mm).
    pub measured: f64,
    /// Required threshold or limit (mm).
    pub required: f64,
    /// Plain-English explanation in US English.
    pub message: String,
}

/// Computed layout, hole positions, clearances and check findings for a web cleat connection.
#[derive(Clone, Debug, PartialEq)]
pub struct WebCleatPlan {
    /// Length `L = (n_rows - 1) * pitch + 2 * end_distance` of each cleat (mm).
    pub cleat_length: f64,
    /// Symmetrical vertical row offsets `z` about `z = 0`, top to bottom (mm).
    pub row_z: Vec<f64>,
    /// Transverse gauge `w = beam_web_thickness + 2 * g_sup` between support bolt lines (mm).
    pub support_gauge: f64,
    /// Total bolted steel grip on the beam web (`t_w + sides.count() * t`, mm).
    pub web_grip: f64,
    /// Total bolted steel grip on the support (`t + support_thickness`, mm).
    pub support_grip: f64,
    /// Bounding extents of the cleat(s) in connection frame `F` (mm).
    pub extents: CleatExtents,
    /// Bolt hole centers on the beam web and cleat web leg(s) in frame `F`.
    pub web_holes: Vec<WebHole>,
    /// Bolt hole centers on the support leg(s) and support face in frame `F`.
    pub support_holes: Vec<SupportHole>,
    /// Signed clearance from the web bolt envelope to the cleat's inner root fillet `r1` (mm).
    pub root_clearance_web: f64,
    /// Signed clearance from the support bolt envelope to the cleat's inner root fillet `r1` (mm).
    pub root_clearance_sup: f64,
    /// 3D bolt-to-bolt clash evaluation inside the cleat corner.
    pub bolt_clash: BoltClash,
    /// Optional socket / wrench clearance evaluation when `socket_radius` was supplied.
    pub wrench_clearance: Option<WrenchClearance>,
    /// Geometric and detailing findings, empty when every check passes.
    pub findings: Vec<CleatFinding>,
}

impl WebCleatPlan {
    /// Whether any finding has [`Severity::Error`].
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.findings.iter().any(|f| f.severity == Severity::Error)
    }

    /// Whether any finding has [`Severity::Warning`].
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        self.findings.iter().any(|f| f.severity == Severity::Warning)
    }

    /// Whether every geometric and detailing check passed with no errors or warnings.
    #[must_use]
    pub fn is_clear(&self) -> bool {
        self.findings.is_empty()
    }
}

/// Builds the connection coordinate frame `F` from the beam web mid-plane and support face plane.
///
/// # Errors
///
/// Returns [`Refused`] if either plane is not orthonormal, if the two planes are not
/// perpendicular, or if an orientation hint is degenerate or perpendicular to its target axis.
pub fn connection_frame(web_plane: &Plane, support_plane: &Plane, beam_dir_hint: Option<Vec3>, up_hint: Option<Vec3>) -> Result<CleatFrame> {
    CleatFrame::from_planes(web_plane, support_plane, beam_dir_hint, up_hint)
        .ok_or_else(|| invalid("web plane and support plane must be orthonormal and perpendicular"))
}

fn positive_in_range(v: f64) -> bool {
    v.is_finite() && v > 0.0 && v <= MAX_DIMENSION
}

fn non_negative_in_range(v: f64) -> bool {
    (0.0..=MAX_DIMENSION).contains(&v)
}

fn validate_optional_positive(v: Option<f64>, reason: &'static str) -> Result<()> {
    if let Some(x) = v
        && !positive_in_range(x)
    {
        return Err(invalid(reason));
    }
    Ok(())
}

fn validate_input(input: &WebCleatInput) -> Result<()> {
    if input.n_rows == 0 || input.n_rows > MAX_ROWS {
        return Err(invalid("row count must be between 1 and 64"));
    }
    let positive = [
        input.beam_web_thickness,
        input.beam_web_straight_depth,
        input.beam_width,
        input.support_thickness,
        input.angle_leg_web,
        input.angle_leg_sup,
        input.angle_thickness,
        input.end_distance,
        input.g_web,
        input.g_sup,
        input.web_bolt_radius,
        input.sup_bolt_radius,
        input.sup_bolt_back_radius,
    ];
    if !positive.iter().all(|&v| positive_in_range(v)) {
        return Err(invalid("a required dimension is not positive, finite, or within 100000 mm"));
    }
    if !(input.hole_diameter.is_finite() && input.hole_diameter >= MIN_HOLE_DIAMETER && input.hole_diameter <= MAX_DIMENSION) {
        return Err(invalid("hole diameter must be between 1 mm and 100000 mm"));
    }
    let hole_r = 0.5 * input.hole_diameter;
    if [input.web_bolt_radius, input.sup_bolt_radius, input.sup_bolt_back_radius].iter().any(|&r| r < hole_r - TOL) {
        return Err(invalid("bolt bearing radii must be at least half the hole diameter"));
    }
    if input.n_rows > 1 {
        if !positive_in_range(input.pitch) {
            return Err(invalid("pitch must be positive, finite, and within 100000 mm when there are multiple rows"));
        }
    } else if !non_negative_in_range(input.pitch) {
        return Err(invalid("pitch must be non-negative, finite, and within 100000 mm"));
    }
    let non_negative = [
        input.support_width,
        input.support_web_thickness,
        input.support_root_radius,
        input.support_straight_depth,
        input.angle_root_radius,
        input.gap,
        input.web_bolt_protrusion,
        input.sup_bolt_protrusion,
    ];
    if !non_negative.iter().all(|&v| non_negative_in_range(v)) {
        return Err(invalid("a clearance, radius, protrusion or support dimension is negative, non-finite, or past 100000 mm"));
    }
    match input.support_kind {
        SupportKind::Flange => {
            if !positive_in_range(input.support_width) {
                return Err(invalid("support flange width must be positive and within 100000 mm"));
            }
        }
        SupportKind::Web | SupportKind::GirderWeb => {
            if !positive_in_range(input.support_straight_depth) {
                return Err(invalid("support web straight depth must be positive and within 100000 mm"));
            }
        }
    }
    if input.angle_leg_web <= input.angle_thickness || input.angle_leg_sup <= input.angle_thickness {
        return Err(invalid("angle leg widths must be greater than angle thickness"));
    }
    validate_optional_positive(input.support_height, "support height must be positive, finite, and within 100000 mm")?;
    validate_optional_positive(input.socket_radius, "socket radius must be positive, finite, and within 100000 mm")?;
    let lim = &input.limits;
    validate_optional_positive(lim.min_end_distance, "minimum end distance must be positive, finite, and within 100000 mm")?;
    validate_optional_positive(lim.min_edge_distance, "minimum edge distance must be positive, finite, and within 100000 mm")?;
    validate_optional_positive(lim.min_pitch, "minimum pitch must be positive, finite, and within 100000 mm")?;
    validate_optional_positive(lim.min_gauge, "minimum gauge must be positive, finite, and within 100000 mm")?;
    validate_optional_positive(lim.max_edge_distance, "maximum edge distance must be positive, finite, and within 100000 mm")?;
    validate_optional_positive(lim.max_pitch, "maximum pitch must be positive, finite, and within 100000 mm")?;
    if let (Some(lo), Some(hi)) = (lim.min_edge_distance, lim.max_edge_distance)
        && lo > hi + TOL
    {
        return Err(invalid("minimum edge distance cannot exceed maximum edge distance"));
    }
    if let (Some(lo), Some(hi)) = (lim.min_end_distance, lim.max_edge_distance)
        && lo > hi + TOL
    {
        return Err(invalid("minimum end distance cannot exceed maximum edge distance"));
    }
    if let (Some(lo), Some(hi)) = (lim.min_pitch, lim.max_pitch)
        && lo > hi + TOL
    {
        return Err(invalid("minimum pitch cannot exceed maximum pitch"));
    }
    if let (Some(lo), Some(hi)) = (lim.min_gauge, lim.max_pitch)
        && lo > hi + TOL
    {
        return Err(invalid("minimum gauge cannot exceed maximum pitch"));
    }
    Ok(())
}

fn fmt_mm(v: f64) -> String {
    let rounded = (v * 100.0).round() / 100.0 + 0.0;
    let s = format!("{rounded:.2}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_owned()
}

fn push_finding(findings: &mut Vec<CleatFinding>, code: CleatCheckCode, severity: Severity, measured: f64, required: f64, message: String) {
    findings.push(CleatFinding { code, severity, measured, required, message });
}

/// Computes the web cleat layout, hole positions, clearances and geometric/detailing findings.
///
/// # Errors
///
/// Returns [`Refused`] if any input parameter is non-finite, out of bounds, degenerate (`n_rows`
/// outside `1..=64`, `angle_leg <= angle_thickness`, non-positive required lengths), or has
/// contradictory optional detailing limits.
pub fn plan(input: &WebCleatInput) -> Result<WebCleatPlan> {
    validate_input(input)?;

    let cleat_length =
        cleat_layout::cleat_length(input.n_rows, input.pitch, input.end_distance).ok_or_else(|| invalid("cleat length could not be computed"))?;
    if cleat_length > MAX_DIMENSION {
        return Err(invalid("cleat length exceeds 100000 mm"));
    }
    let row_z = cleat_layout::bolt_row_offsets(input.n_rows, input.pitch).ok_or_else(|| invalid("bolt row offsets could not be computed"))?;
    let support_gauge =
        cleat_layout::support_gauge(input.beam_web_thickness, input.g_sup).ok_or_else(|| invalid("support gauge could not be computed"))?;
    let extents = cleat_layout::cleat_extents(input.sides, input.beam_web_thickness, input.angle_leg_web, input.angle_leg_sup, cleat_length)
        .ok_or_else(|| invalid("cleat extents could not be computed"))?;
    let web_holes = cleat_layout::web_leg_holes(input.sides, input.beam_web_thickness, input.g_web, &row_z)
        .ok_or_else(|| invalid("web leg hole positions could not be computed"))?;
    let support_holes = cleat_layout::support_leg_holes(input.sides, input.beam_web_thickness, input.angle_thickness, input.g_sup, &row_z)
        .ok_or_else(|| invalid("support leg hole positions could not be computed"))?;

    let root_clearance_web = cleat_layout::root_bearing_clearance(input.g_web, input.angle_thickness, input.angle_root_radius, input.web_bolt_radius)
        .ok_or_else(|| invalid("web leg root-fillet clearance could not be computed"))?;
    let root_clearance_sup = cleat_layout::root_bearing_clearance(input.g_sup, input.angle_thickness, input.angle_root_radius, input.sup_bolt_radius)
        .ok_or_else(|| invalid("support leg root-fillet clearance could not be computed"))?;

    let clash_input = BoltClashInput {
        angle_thickness: input.angle_thickness,
        g_web: input.g_web,
        g_sup: input.g_sup,
        web_bolt_radius: input.web_bolt_radius,
        sup_bolt_radius: input.sup_bolt_radius,
        web_bolt_protrusion: input.web_bolt_protrusion,
        sup_bolt_protrusion: input.sup_bolt_protrusion,
    };
    let bolt_clash = cleat_layout::bolt_clash(&clash_input).ok_or_else(|| invalid("bolt clash check could not be computed"))?;
    let wrench_clearance = match input.socket_radius {
        Some(sock_r) => Some(
            cleat_layout::wrench_clearance(&clash_input, input.angle_root_radius, sock_r)
                .ok_or_else(|| invalid("wrench clearance check could not be computed"))?,
        ),
        None => None,
    };

    let web_grip = input.beam_web_thickness + input.sides.count() as f64 * input.angle_thickness;
    let support_grip = input.angle_thickness + input.support_thickness;

    let mut findings = Vec::new();
    let hole_r = 0.5 * input.hole_diameter;
    let lim = &input.limits;

    // 1. Cleat height against beam web straight depth.
    if cleat_length > input.beam_web_straight_depth + TOL {
        push_finding(
            &mut findings,
            CleatCheckCode::CleatTooTall,
            Severity::Error,
            cleat_length,
            input.beam_web_straight_depth,
            format!(
                "Cleat length ({} mm) is taller than the beam web straight depth ({} mm).",
                fmt_mm(cleat_length),
                fmt_mm(input.beam_web_straight_depth)
            ),
        );
    }

    // 2. Cleat leg hole fit and edge/end/pitch/gauge distances.
    let e2_web = input.angle_leg_web - input.g_web;
    if e2_web < hole_r - TOL {
        push_finding(
            &mut findings,
            CleatCheckCode::HoleOffWebLeg,
            Severity::Error,
            e2_web,
            hole_r,
            format!("Web-leg bolt hole breaks out of the cleat edge (edge distance {} mm < hole radius {} mm).", fmt_mm(e2_web), fmt_mm(hole_r)),
        );
    } else if let Some(min_e2) = lim.min_edge_distance
        && e2_web < min_e2 - TOL
    {
        push_finding(
            &mut findings,
            CleatCheckCode::WebLegEdgeTooSmall,
            Severity::Error,
            e2_web,
            min_e2,
            format!("Cleat web-leg edge distance ({} mm) is below the minimum ({} mm).", fmt_mm(e2_web), fmt_mm(min_e2)),
        );
    } else if let Some(max_e) = lim.max_edge_distance
        && e2_web > max_e + TOL
    {
        push_finding(
            &mut findings,
            CleatCheckCode::EdgeTooLarge,
            Severity::Warning,
            e2_web,
            max_e,
            format!("Cleat web-leg edge distance ({} mm) exceeds the maximum ({} mm).", fmt_mm(e2_web), fmt_mm(max_e)),
        );
    }

    let e2_sup = input.angle_leg_sup - input.g_sup;
    if e2_sup < hole_r - TOL {
        push_finding(
            &mut findings,
            CleatCheckCode::HoleOffSupportLeg,
            Severity::Error,
            e2_sup,
            hole_r,
            format!("Support-leg bolt hole breaks out of the cleat edge (edge distance {} mm < hole radius {} mm).", fmt_mm(e2_sup), fmt_mm(hole_r)),
        );
    } else if let Some(min_e2) = lim.min_edge_distance
        && e2_sup < min_e2 - TOL
    {
        push_finding(
            &mut findings,
            CleatCheckCode::SupportLegEdgeTooSmall,
            Severity::Error,
            e2_sup,
            min_e2,
            format!("Cleat support-leg edge distance ({} mm) is below the minimum ({} mm).", fmt_mm(e2_sup), fmt_mm(min_e2)),
        );
    } else if let Some(max_e) = lim.max_edge_distance
        && e2_sup > max_e + TOL
    {
        push_finding(
            &mut findings,
            CleatCheckCode::EdgeTooLarge,
            Severity::Warning,
            e2_sup,
            max_e,
            format!("Cleat support-leg edge distance ({} mm) exceeds the maximum ({} mm).", fmt_mm(e2_sup), fmt_mm(max_e)),
        );
    }

    if input.end_distance < hole_r - TOL {
        push_finding(
            &mut findings,
            CleatCheckCode::EndDistanceTooSmall,
            Severity::Error,
            input.end_distance,
            hole_r,
            format!("Cleat end distance ({} mm) is less than half the hole diameter ({} mm).", fmt_mm(input.end_distance), fmt_mm(hole_r)),
        );
    } else if let Some(min_e1) = lim.min_end_distance
        && input.end_distance < min_e1 - TOL
    {
        push_finding(
            &mut findings,
            CleatCheckCode::EndDistanceTooSmall,
            Severity::Error,
            input.end_distance,
            min_e1,
            format!("Cleat end distance ({} mm) is below the minimum ({} mm).", fmt_mm(input.end_distance), fmt_mm(min_e1)),
        );
    } else if let Some(max_e) = lim.max_edge_distance
        && input.end_distance > max_e + TOL
    {
        push_finding(
            &mut findings,
            CleatCheckCode::EdgeTooLarge,
            Severity::Warning,
            input.end_distance,
            max_e,
            format!("Cleat end distance ({} mm) exceeds the maximum ({} mm).", fmt_mm(input.end_distance), fmt_mm(max_e)),
        );
    }

    if input.n_rows > 1 {
        let min_bolt_pitch = 2.0 * input.web_bolt_radius.max(input.sup_bolt_radius).max(input.sup_bolt_back_radius);
        if input.pitch < input.hole_diameter - TOL {
            push_finding(
                &mut findings,
                CleatCheckCode::PitchTooSmall,
                Severity::Error,
                input.pitch,
                input.hole_diameter,
                format!(
                    "Bolt row pitch ({} mm) is smaller than the hole diameter ({} mm), so adjacent holes overlap.",
                    fmt_mm(input.pitch),
                    fmt_mm(input.hole_diameter)
                ),
            );
        } else if input.pitch < min_bolt_pitch - TOL {
            push_finding(
                &mut findings,
                CleatCheckCode::PitchTooSmall,
                Severity::Error,
                input.pitch,
                min_bolt_pitch,
                format!(
                    "Bolt row pitch ({} mm) is smaller than twice the largest bolt bearing radius ({} mm), so adjacent fastener envelopes overlap.",
                    fmt_mm(input.pitch),
                    fmt_mm(min_bolt_pitch)
                ),
            );
        } else if let Some(min_p1) = lim.min_pitch
            && input.pitch < min_p1 - TOL
        {
            push_finding(
                &mut findings,
                CleatCheckCode::PitchTooSmall,
                Severity::Error,
                input.pitch,
                min_p1,
                format!("Bolt row pitch ({} mm) is below the minimum ({} mm).", fmt_mm(input.pitch), fmt_mm(min_p1)),
            );
        } else if let Some(max_p) = lim.max_pitch
            && input.pitch > max_p + TOL
        {
            push_finding(
                &mut findings,
                CleatCheckCode::PitchTooLarge,
                Severity::Warning,
                input.pitch,
                max_p,
                format!("Bolt row pitch ({} mm) exceeds the maximum ({} mm).", fmt_mm(input.pitch), fmt_mm(max_p)),
            );
        }
    }

    if input.sides == CleatSides::Both {
        let min_back_gauge = 2.0 * input.sup_bolt_back_radius;
        if support_gauge < input.hole_diameter - TOL {
            push_finding(
                &mut findings,
                CleatCheckCode::GaugeTooSmall,
                Severity::Error,
                support_gauge,
                input.hole_diameter,
                format!(
                    "Support bolt gauge ({} mm) is smaller than the hole diameter ({} mm), so the two bolt lines overlap.",
                    fmt_mm(support_gauge),
                    fmt_mm(input.hole_diameter)
                ),
            );
        } else if support_gauge < min_back_gauge - TOL {
            push_finding(
                &mut findings,
                CleatCheckCode::GaugeTooSmall,
                Severity::Error,
                support_gauge,
                min_back_gauge,
                format!(
                    "Support bolt gauge ({} mm) is smaller than twice the far-side bolt bearing radius ({} mm), so adjacent far-side fastener envelopes overlap.",
                    fmt_mm(support_gauge),
                    fmt_mm(min_back_gauge)
                ),
            );
        } else if let Some(min_p2) = lim.min_gauge
            && support_gauge < min_p2 - TOL
        {
            push_finding(
                &mut findings,
                CleatCheckCode::GaugeTooSmall,
                Severity::Error,
                support_gauge,
                min_p2,
                format!("Support bolt gauge ({} mm) is below the minimum ({} mm).", fmt_mm(support_gauge), fmt_mm(min_p2)),
            );
        } else if let Some(max_p) = lim.max_pitch
            && support_gauge > max_p + TOL
        {
            push_finding(
                &mut findings,
                CleatCheckCode::PitchTooLarge,
                Severity::Warning,
                support_gauge,
                max_p,
                format!("Support bolt gauge ({} mm) exceeds the maximum ({} mm).", fmt_mm(support_gauge), fmt_mm(max_p)),
            );
        }
    }

    // 3. Beam web end distance (measured from x = gap).
    let e_beam_end = input.g_web - input.gap;
    if e_beam_end < hole_r - TOL {
        push_finding(
            &mut findings,
            CleatCheckCode::HoleOffBeamWebEnd,
            Severity::Error,
            e_beam_end,
            hole_r,
            format!("Web bolt hole runs off the beam web end (end distance {} mm < hole radius {} mm).", fmt_mm(e_beam_end), fmt_mm(hole_r)),
        );
    } else if let Some(min_e1) = lim.min_end_distance
        && e_beam_end < min_e1 - TOL
    {
        push_finding(
            &mut findings,
            CleatCheckCode::BeamWebEndTooSmall,
            Severity::Error,
            e_beam_end,
            min_e1,
            format!("Beam web end distance ({} mm) is below the minimum ({} mm).", fmt_mm(e_beam_end), fmt_mm(min_e1)),
        );
    }

    // 4. Angle cleat inner root fillet r1 clearances.
    let mut root_clash = false;
    let need_web_root = input.angle_thickness + input.angle_root_radius + input.web_bolt_radius;
    if root_clearance_web < -TOL {
        root_clash = true;
        push_finding(
            &mut findings,
            CleatCheckCode::RootRadiusWeb,
            Severity::Error,
            input.g_web,
            need_web_root,
            format!(
                "Web-leg gauge ({} mm) puts the bolt onto the cleat root fillet (requires at least {} mm).",
                fmt_mm(input.g_web),
                fmt_mm(need_web_root)
            ),
        );
    }
    let need_sup_root = input.angle_thickness + input.angle_root_radius + input.sup_bolt_radius;
    if root_clearance_sup < -TOL {
        root_clash = true;
        push_finding(
            &mut findings,
            CleatCheckCode::RootRadiusSupport,
            Severity::Error,
            input.g_sup,
            need_sup_root,
            format!(
                "Support-leg gauge ({} mm) puts the bolt onto the cleat root fillet (requires at least {} mm).",
                fmt_mm(input.g_sup),
                fmt_mm(need_sup_root)
            ),
        );
    }

    // 5. 3D bolt-to-bolt clash inside the cleat corner.
    if bolt_clash.clashes {
        let least_overlap = bolt_clash.x_clearance.max(bolt_clash.y_clearance);
        push_finding(
            &mut findings,
            CleatCheckCode::BoltClash3d,
            Severity::Error,
            least_overlap,
            0.0,
            format!(
                "Web bolts and support bolts collide in 3D inside the cleat corner (x clearance {} mm, y clearance {} mm).",
                fmt_mm(bolt_clash.x_clearance),
                fmt_mm(bolt_clash.y_clearance)
            ),
        );
    }

    // 6. Wrench / socket clearance warning (reported only when no root or bolt clash exists).
    if !root_clash
        && !bolt_clash.clashes
        && let Some(wc) = wrench_clearance
        && wc.tight
    {
        let (measured, required) = if wc.web_clearance < -TOL && wc.sup_clearance < -TOL {
            if wc.web_clearance <= wc.sup_clearance { (input.g_web, wc.required_web_gauge) } else { (input.g_sup, wc.required_sup_gauge) }
        } else if wc.web_clearance < -TOL {
            (input.g_web, wc.required_web_gauge)
        } else {
            (input.g_sup, wc.required_sup_gauge)
        };
        push_finding(
            &mut findings,
            CleatCheckCode::WrenchClearanceTight,
            Severity::Warning,
            measured,
            required,
            format!(
                "Wrench socket clearance is tight inside the cleat corner (gauge {} mm, socket needs at least {} mm from heel).",
                fmt_mm(measured),
                fmt_mm(required)
            ),
        );
    }

    // 7. Support-side checks (flange, column web, or girder web).
    let bolt_offset = 0.5 * input.beam_web_thickness + input.g_sup;
    match input.support_kind {
        SupportKind::Flange => {
            let e2_flange = 0.5 * input.support_width - bolt_offset;
            if e2_flange < hole_r - TOL {
                push_finding(
                    &mut findings,
                    CleatCheckCode::HoleOffSupportFlange,
                    Severity::Error,
                    e2_flange,
                    hole_r,
                    format!(
                        "Support bolt hole extends past the support flange edge (edge distance {} mm < hole radius {} mm).",
                        fmt_mm(e2_flange),
                        fmt_mm(hole_r)
                    ),
                );
            } else if let Some(min_e2) = lim.min_edge_distance
                && e2_flange < min_e2 - TOL
            {
                push_finding(
                    &mut findings,
                    CleatCheckCode::SupportFlangeEdgeTooSmall,
                    Severity::Error,
                    e2_flange,
                    min_e2,
                    format!("Support flange edge distance ({} mm) is below the minimum ({} mm).", fmt_mm(e2_flange), fmt_mm(min_e2)),
                );
            } else if let Some(max_e) = lim.max_edge_distance
                && e2_flange > max_e + TOL
            {
                push_finding(
                    &mut findings,
                    CleatCheckCode::EdgeTooLarge,
                    Severity::Warning,
                    e2_flange,
                    max_e,
                    format!("Support flange edge distance ({} mm) exceeds the maximum ({} mm).", fmt_mm(e2_flange), fmt_mm(max_e)),
                );
            }

            let need_half = 0.5 * input.support_web_thickness + input.support_root_radius + input.sup_bolt_back_radius;
            if bolt_offset < need_half - TOL {
                if input.sides == CleatSides::Both {
                    let need_gauge = 2.0 * need_half;
                    push_finding(
                        &mut findings,
                        CleatCheckCode::SupportFlangeRoot,
                        Severity::Error,
                        support_gauge,
                        need_gauge,
                        format!(
                            "Support bolt gauge ({} mm) puts the bolt onto the support flange root fillet (requires at least {} mm).",
                            fmt_mm(support_gauge),
                            fmt_mm(need_gauge)
                        ),
                    );
                } else {
                    push_finding(
                        &mut findings,
                        CleatCheckCode::SupportFlangeRoot,
                        Severity::Error,
                        bolt_offset,
                        need_half,
                        format!(
                            "Support bolt offset ({} mm) puts the bolt onto the support flange root fillet (requires at least {} mm).",
                            fmt_mm(bolt_offset),
                            fmt_mm(need_half)
                        ),
                    );
                }
            }
        }
        SupportKind::Web => {
            let half_envelope = (0.5 * input.beam_width).max(extents.lateral_reach);
            let half_depth = 0.5 * input.support_straight_depth;
            if half_envelope > half_depth + TOL {
                if input.sides == CleatSides::Both {
                    let total_width = 2.0 * half_envelope;
                    push_finding(
                        &mut findings,
                        CleatCheckCode::SupportWebTooNarrow,
                        Severity::Error,
                        total_width,
                        input.support_straight_depth,
                        format!(
                            "Cleat and beam width ({} mm) exceeds the support web straight depth ({} mm).",
                            fmt_mm(total_width),
                            fmt_mm(input.support_straight_depth)
                        ),
                    );
                } else {
                    push_finding(
                        &mut findings,
                        CleatCheckCode::SupportWebTooNarrow,
                        Severity::Error,
                        half_envelope,
                        half_depth,
                        format!(
                            "Beam and single-cleat half-width from centerline ({} mm) exceeds half the support web straight depth ({} mm).",
                            fmt_mm(half_envelope),
                            fmt_mm(half_depth)
                        ),
                    );
                }
            }

            let support_bolt_radius = input.sup_bolt_radius.max(input.sup_bolt_back_radius);
            let max_bolt_offset = half_depth - support_bolt_radius;
            if bolt_offset > max_bolt_offset + TOL {
                if input.sides == CleatSides::Both {
                    let max_gauge = input.support_straight_depth - 2.0 * support_bolt_radius;
                    push_finding(
                        &mut findings,
                        CleatCheckCode::SupportWebBoltFit,
                        Severity::Error,
                        support_gauge,
                        max_gauge,
                        format!(
                            "Support bolt gauge ({} mm) pushes the fastener outside the support web straight depth (maximum {} mm).",
                            fmt_mm(support_gauge),
                            fmt_mm(max_gauge)
                        ),
                    );
                } else {
                    push_finding(
                        &mut findings,
                        CleatCheckCode::SupportWebBoltFit,
                        Severity::Error,
                        bolt_offset,
                        max_bolt_offset,
                        format!(
                            "Support bolt offset ({} mm) pushes the fastener outside the support web straight depth (maximum {} mm).",
                            fmt_mm(bolt_offset),
                            fmt_mm(max_bolt_offset)
                        ),
                    );
                }
            }
        }
        SupportKind::GirderWeb => {
            // On a girder web the flanges are above and below: lateral width is unconstrained,
            // while the cleat length and vertical fastener span must fit in the straight depth.
            if cleat_length > input.support_straight_depth + TOL {
                push_finding(
                    &mut findings,
                    CleatCheckCode::GirderWebTooShallow,
                    Severity::Error,
                    cleat_length,
                    input.support_straight_depth,
                    format!(
                        "Cleat length ({} mm) exceeds the girder web straight depth ({} mm).",
                        fmt_mm(cleat_length),
                        fmt_mm(input.support_straight_depth)
                    ),
                );
            }
            let support_bolt_radius = input.sup_bolt_radius.max(input.sup_bolt_back_radius);
            let vertical_bolt_span = (input.n_rows - 1) as f64 * input.pitch + 2.0 * support_bolt_radius;
            if vertical_bolt_span > input.support_straight_depth + TOL {
                push_finding(
                    &mut findings,
                    CleatCheckCode::SupportWebBoltFit,
                    Severity::Error,
                    vertical_bolt_span,
                    input.support_straight_depth,
                    format!(
                        "Support bolt vertical span ({} mm) pushes the fastener outside the girder web straight depth ({} mm).",
                        fmt_mm(vertical_bolt_span),
                        fmt_mm(input.support_straight_depth)
                    ),
                );
            }
        }
    }

    // 8. Available support height against cleat length.
    if let Some(h_sup) = input.support_height
        && h_sup < cleat_length - TOL
    {
        push_finding(
            &mut findings,
            CleatCheckCode::SupportTooShort,
            Severity::Warning,
            h_sup,
            cleat_length,
            format!("Support height ({} mm) is shorter than the cleat length ({} mm).", fmt_mm(h_sup), fmt_mm(cleat_length)),
        );
    }

    Ok(WebCleatPlan {
        cleat_length,
        row_z,
        support_gauge,
        web_grip,
        support_grip,
        extents,
        web_holes,
        support_holes,
        root_clearance_web,
        root_clearance_sup,
        bolt_clash,
        wrench_clearance,
        findings,
    })
}

#[cfg(test)]
#[path = "web_cleat_tests.rs"]
mod tests;
