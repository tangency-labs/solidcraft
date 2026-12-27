//! The living hinge feature (#17484): solidcore plans staggered slots over the sketch's area inside
//! the plate's outline, each slot becomes a prism through the plate along the sketch normal, and
//! the prisms, apart from each other, are one tool: the plate is cut once, not once per slot.

use super::*;
use solidcraft_feature_cell_grid::living_hinge::data::{HingeClip, LivingHingePlan, LivingHingeSpec, SlotKind};
use solidcraft_feature_cell_grid::route;

/// The most slots one living hinge cuts into a body. The kernel's boolean and its check take time
/// that grows faster than the slot count, as for a cell grid's cells. Release, 3 mm plate, the
/// dialog's defaults: 100 slots 1.6 s, 167 slots 3.3 s, 211 slots 4.8 s (about N^1.5), so 500 slots
/// is about 17 s, and still under 35 s if the curve steepens to a cell grid's N^1.9
/// (`living_hinge_slot_count_speed`).
pub const MAX_CUT_SLOTS: usize = 500;

/// Past this many slots the cut takes noticeable time (about 4 s by the timings above), and the
/// feature says so.
pub const SLOW_CUT_SLOTS: usize = 200;

/// What a living hinge made: the counts and the sizes of its plan (design 8.1).
#[derive(Clone, Debug, Default, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
pub struct HingeReport {
    /// Slots cut.
    pub slots: usize,
    /// Rows holding at least one slot.
    pub rows: usize,
    /// Lattice slots that met the material and were left out.
    pub left_out: usize,
    /// Slots cut as the lattice has them.
    pub whole: usize,
    /// Slots shortened by an edge.
    pub shortened: usize,
    /// Slots that run out through the plate's edge.
    pub run_out: usize,
    /// The slots' centre lines, summed (mm).
    pub cut_length: f64,
    /// The slots' outlines, summed (mm).
    pub outline_length: f64,
    /// The area the slots open (mm²).
    pub open_area: f64,
    /// The band's width across the rows (mm).
    pub band_width: f64,
}

impl HingeReport {
    /// The counts and the sizes of `plan`.
    #[must_use]
    pub fn of(plan: &LivingHingePlan) -> Self {
        let count = |k: SlotKind| plan.slots.iter().filter(|s| s.kind == k).count();
        Self {
            slots: plan.slots.len(),
            rows: plan.rows,
            left_out: plan.left_out,
            whole: count(SlotKind::Whole),
            shortened: count(SlotKind::Shortened),
            run_out: count(SlotKind::RunOut),
            cut_length: plan.cut_length,
            outline_length: plan.outline_length,
            open_area: plan.open_area,
            band_width: plan.band_width,
        }
    }
}

/// The inputs of a living hinge, resolved: the pattern, the slots' angle (radians from the
/// sketch's X axis), the anchor in the sketch plane, the area's loops and the sketch.
pub(crate) struct HingeInputs {
    pub spec: LivingHingeSpec,
    pub angle: f64,
    pub anchor: Option<Vec2>,
    pub field: Vec<Loop2>,
    pub sketch: SolvedSketch,
}

/// The pattern and the area of the living hinge `f`.
pub(crate) fn spec_and_field(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState) -> Result<HingeInputs> {
    let FeatureKind::LivingHinge { sketch, profiles, slot_length, bridge, row_spacing, slot_width, angle, anchor, clip, margin, .. } = &f.kind else {
        return Err(DocError::Invalid("not a living hinge".into()));
    };
    let ss = constructor_profile_in_frame(
        doc,
        st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch} (it must come earlier in the timeline)")))?,
        f,
    )?;
    let regions = solidcraft_sketch::merge_regions(&select_profiles(&ss, profiles)?);
    let field: Vec<Loop2> = regions.iter().flat_map(|r| r.loops().cloned()).collect();
    let defaults = route::default_living_hinge();
    let spec = LivingHingeSpec {
        slot_length: val(vals, slot_length, Kind::Length)?,
        bridge: val(vals, bridge, Kind::Length)?,
        row_spacing: val(vals, row_spacing, Kind::Length)?,
        slot_width: match slot_width {
            Some(e) => val(vals, e, Kind::Length)?,
            None => defaults.slot_width,
        },
        margin: match margin {
            Some(e) => val(vals, e, Kind::Length)?,
            None => defaults.margin,
        },
        clip: *clip,
    };
    let angle = match angle {
        Some(e) => val(vals, e, Kind::Angle)?,
        None => 0.0,
    };
    // The anchor is a point of the component's space: its place in the sketch's plane.
    let anchor = match anchor {
        Some(p) => Some(ss.plane.to_local(point(vals, p)?)),
        None => None,
    };
    Ok(HingeInputs { spec, angle, anchor, field, sketch: ss })
}

/// The plate's outline seen along `plane`'s normal: the loops of every body of `scope` in `shown`.
/// A body with no flat face facing along the normal is refused; one with faces neither flat nor
/// square to the sketch is read from its flat faces, with a warning.
pub(crate) fn plate(shown: &ModelState, plane: &Plane, scope: &[String], warning: &mut Option<String>) -> Result<Vec<Loop2>> {
    // The outlines of several bodies are united: loops of two bodies that overlap, put side by
    // side, would read their shared footprint as outside the plate (crossings are counted).
    let mut united: Option<(Vec<Region2>, f64)> = None;
    let mut any = false;
    for b in shown.bodies.iter().filter(|b| scope.contains(&b.name)) {
        any = true;
        let outline = route::living_hinge_plate_outline(&b.body, plane)?;
        if outline.regions.is_empty() {
            return Err(DocError::Invalid(format!("{} has no flat face parallel to the sketch: a living hinge cuts a flat plate", b.name)));
        }
        if outline.other > 0 {
            append_warning(
                warning,
                format!(
                    "{} has faces that are neither flat nor square to the sketch (a chamfer, a round edge): its outline is read from its flat faces only",
                    b.name
                ),
            );
        }
        united = Some(match united {
            None => (outline.regions, outline.tolerance),
            Some((acc, tolerance)) => {
                let tolerance = tolerance.max(outline.tolerance);
                (kernel::planar_regions_boolean(&acc, &outline.regions, BoolOp::Union, tolerance)?, tolerance)
            }
        });
    }
    if !any {
        return Err(DocError::Invalid("a living hinge needs a plate to cut".into()));
    }
    Ok(united.map(|(regions, _)| regions).unwrap_or_default().iter().flat_map(|r| r.loops().cloned()).collect())
}

/// The slots over `field` in `plate`, checked against the cap.
pub(crate) fn plan(inputs: &HingeInputs, plate: &[Loop2], warning: &mut Option<String>) -> Result<LivingHingePlan> {
    let plan = route::plan_living_hinge(&inputs.field, plate, &inputs.spec, inputs.angle, inputs.anchor)?;
    if inputs.spec.slot_length <= inputs.spec.bridge {
        append_warning(
            warning,
            "the slots are no longer than the bridges: neighbouring rows do not overlap, so the plate will hardly bend".to_string(),
        );
    }
    if plan.slots.is_empty() {
        return Err(DocError::Invalid("no slot fits in the area: use shorter slots, a smaller bridge or margin, or a larger area".into()));
    }
    if plan.slots.len() > MAX_CUT_SLOTS {
        return Err(DocError::Invalid(format!(
            "the hinge has {} slots, more than the {MAX_CUT_SLOTS} a living hinge cuts into a body: use longer slots, a wider row spacing or a smaller area",
            plan.slots.len()
        )));
    }
    if inputs.spec.clip != HingeClip::RunOut {
        // A hinge bends only where every row is cut through to the plate's edge (#17484): Whole and
        // Shorten leave the strip uncut where Run out would cut through it.
        let through = LivingHingeSpec { clip: HingeClip::RunOut, ..inputs.spec };
        let run_out = route::plan_living_hinge(&inputs.field, plate, &through, inputs.angle, inputs.anchor)?
            .slots
            .iter()
            .filter(|s| s.kind == SlotKind::RunOut)
            .count();
        if run_out > 0 {
            append_warning(
                warning,
                format!(
                    "the slots stop short of the plate's edge where {run_out} would run out: the uncut strip there keeps the plate from bending; Run out cuts through it"
                ),
            );
        }
    }
    if plan.slots.len() > SLOW_CUT_SLOTS {
        append_warning(warning, format!("{} slots: cutting more than {SLOW_CUT_SLOTS} takes a while", plan.slots.len()));
    }
    Ok(plan)
}

/// The cutting tool of `plan`: every slot a prism from `-reach` to `reach` along the normal of
/// `plane`, as one body. The slots are in the hinge frame, the sketch frame turned by `angle`.
pub(crate) fn cut(plane: &Plane, angle: f64, plan: &LivingHingePlan, slot_width: f64, reach: f64) -> Result<Vec<Traced>> {
    let frame = plane.turned(angle);
    extrude_within_reach([-reach, reach])?;
    let mut tools: Vec<Traced> = Vec::new();
    for slot in &plan.slots {
        let region = route::living_hinge_slot_region(slot, slot_width);
        tools.extend(centered_extrude(&frame, &region, -reach, reach, None, None, CapRoles::ByHeight, None)?);
    }
    // The slots lie apart: the planner keeps material between them, so the kernel's own check of
    // their boxes is not asked, as for a cell grid's cells.
    if tools.len() > 1 {
        let bodies: Vec<Body> = tools.iter().map(|t| t.body.clone()).collect();
        if let Some(one) = kernel::join_apart(&bodies)? {
            return Ok(vec![Traced::step(one, &tools.iter().collect::<Vec<_>>())]);
        }
    }
    Ok(tools)
}

/// The tool of a living hinge feature and its report: plan, checks, cut.
pub(crate) fn tools(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    resolved_targets: &[String],
    warning: &mut Option<String>,
) -> Result<(Vec<Traced>, HingeReport)> {
    if !matches!(f.kind, FeatureKind::LivingHinge { .. }) {
        return Err(DocError::Invalid("not a living hinge".into()));
    }
    // Sheet metal cuts become cut-outs of the flat pattern, which slots cut through a solid are not.
    let (_, scope) = boolean_scope(st, f, resolved_targets);
    if st.surface_sheets.iter().any(|sheet| scope.contains(&sheet.body)) {
        return Err(DocError::Invalid("not supported yet: a living hinge cannot cut sheet metal".into()));
    }
    let inputs = spec_and_field(doc, vals, f, st)?;
    let shown = targets_as_shown(st, f, resolved_targets)?;
    let plane = inputs.sketch.plane;
    let outline = plate(&shown, &plane, &scope, warning)?;
    let plan = plan(&inputs, &outline, warning)?;
    let reach = cell_grid::exact_reach(&shown, &plane, &scope)?;
    let tools = cut(&plane, inputs.angle, &plan, inputs.spec.slot_width, reach)?;
    Ok((tools, HingeReport::of(&plan)))
}
