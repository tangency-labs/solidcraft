//! Whether a sheet holds the press-in hardware a Hole is the mounting hole of (#17752): the sheet
//! as thick as the hardware needs, and the hole's centre far enough from an edge, a cut-out or a
//! bend. Each finding is a warning on the feature, never an error: a hole is still a valid hole,
//! and a change of gauge or of a bend must not break the timeline. (`sheet.hardware` itself
//! refuses a sheet too thin when it is run.) Distances are exact, from the centre to the lines and
//! arcs of the flat, which is where a sheet's edges and bends are measured: the flat's outline and
//! cut-outs for an edge, and the boundary of a bend's zone, where the flat sheet ends and the bend
//! starts, for a bend (docs/hardware-catalogue.md, "Near a bend").

use solidcraft_kernel::affine::{loop_circle, loop_holds, same_circle, segment_distance};
use solidcraft_kernel::api::record::{Loop2, Region2, Vec2, Vec3};

use crate::hardware_catalog::{HOLE_TOLERANCE, HardwareSize, hardware_size};
use crate::sheet::SheetHardware;
use crate::{Document, Feature, FeatureKind, Hardware, SurfaceSheet};

/// How far a hole may be from a circle to be the same circle (mm).
const SAME: f64 = 1e-6;

/// The least distance from `p` to the loops, and whether a free-form edge was left unmeasured.
fn nearest<'a>(p: Vec2, loops: impl Iterator<Item = &'a Loop2>) -> (f64, bool) {
    let (mut least, mut skipped) = (f64::INFINITY, false);
    for s in loops.flat_map(|l| &l.segs) {
        match segment_distance(s, p) {
            Some(d) => least = least.min(d),
            None => skipped = true,
        }
    }
    (least, skipped)
}

/// A length for a message: millimetres to two places.
fn mm(v: f64) -> String {
    let t = format!("{v:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// What `after`, the sheet a Hole with `hardware` was cut from, lacks for that hardware: one
/// note for a sheet too thin, one for each new hole out of the hardware's size, then one for each new hole too near an edge or a bend. The holes are
/// the whole circles in `after`'s flat that `before` (the sheet as the feature found it) lacks.
pub(crate) fn findings(before: Option<&SurfaceSheet>, after: &SurfaceSheet, hardware: &Hardware) -> Vec<String> {
    let Some(size) = hardware_size(hardware.kind, &hardware.thread) else {
        return vec![format!("{} {} is not a size in the hardware table", hardware.thread, hardware.kind.label())];
    };
    let what = format!("an {} {}", hardware.thread, hardware.kind.label());
    let mut out = Vec::new();
    if after.thickness + 1e-9 < size.min_sheet {
        out.push(format!("{} is {} mm thick: {what} is made for a sheet of at least {} mm", after.body, mm(after.thickness), mm(size.min_sheet)));
    }
    // The mounting hole's size is checked when `sheet.hardware` cuts it; a parameter changed later
    // (a `drill` expression) can take it out of the makers' tolerance, which only warns.
    for (_, _, (center, radius)) in new_circles(before, after) {
        let (low, high) = (size.hole, size.hole + HOLE_TOLERANCE);
        let d = 2.0 * radius;
        if !(d >= low - SAME && d <= high + SAME) {
            out.push(format!(
                "The hole at ({}, {}) is {} mm across: {what} takes a hole of {} to {} mm",
                mm(center.x),
                mm(-center.y),
                mm(d),
                mm(low),
                mm(high)
            ));
        }
    }
    out.extend(distances(before, after, &size, &what));
    out
}

/// The whole circles in `after`'s flat that `before` lacks, with the loop of each.
fn new_circles<'a>(before: Option<&SurfaceSheet>, after: &'a SurfaceSheet) -> Vec<(&'a Region2, &'a Loop2, (Vec2, f64))> {
    let known: Vec<(Vec2, f64)> = before.map(|b| b.regions.iter().flat_map(|r| &r.holes).filter_map(loop_circle).collect()).unwrap_or_default();
    let new = |c: &(Vec2, f64)| !known.iter().any(|k| same_circle(*k, *c, SAME));
    after
        .regions
        .iter()
        .flat_map(|r| r.holes.iter().map(move |h| (r, h)))
        .filter_map(|(r, h)| loop_circle(h).filter(new).map(|c| (r, h, c)))
        .collect()
}

/// Whose mounting holes a feature cuts (see [`hardware_source`]).
#[derive(Debug, PartialEq)]
pub(crate) enum Source<'a> {
    /// No hole of press-in hardware: a plain hole, or a feature that is no hole.
    None,
    /// Only holes of this one hardware.
    One(&'a Hardware),
    /// Holes of different hardware, or hardware holes among plain ones: what a hole is for cannot be
    /// said of each copy, so none is recorded as hardware.
    Mixed,
}

/// The hardware a feature cuts mounting holes for: a Hole's own, or the one the holes a Pattern or
/// Mirror copies are all for, through nested patterns. A copy is a hardware hole only when the hole
/// it copies is, so a pattern of a nut's hole and a plain hole is [`Source::Mixed`], not a nut's.
pub(crate) fn hardware_source<'a>(doc: &'a Document, f: &'a Feature, depth: usize) -> Source<'a> {
    match &f.kind {
        FeatureKind::Hole { hardware: Some(h), .. } => Source::One(h),
        FeatureKind::Pattern { features, bodies, .. } | FeatureKind::Mirror { features, bodies, .. } if bodies.is_empty() && depth < 8 => {
            let mut found: Option<&Hardware> = None;
            let mut plain = false;
            for g in features.iter().filter_map(|id| doc.feature(id.0)).filter(|g| !g.suppressed) {
                match hardware_source(doc, g, depth + 1) {
                    Source::Mixed => return Source::Mixed,
                    Source::None => plain = true,
                    Source::One(h) => match found {
                        // Display choices do not change the mounting hole or the purchased item.
                        Some(other) if other.kind != h.kind || other.thread != h.thread || other.length != h.length || other.part != h.part => {
                            return Source::Mixed;
                        }
                        _ => found = Some(h),
                    },
                }
            }
            match found {
                Some(_) if plain => Source::Mixed,
                Some(h) => Source::One(h),
                None => Source::None,
            }
        }
        _ => Source::None,
    }
}

/// The mounting holes `after`'s flat has that `before`'s lacks, as the hardware's: for the
/// feature `feature`, a stud's or standoff's `length` (mm) evaluated.
pub(crate) fn marks(
    before: Option<&SurfaceSheet>,
    after: &SurfaceSheet,
    feature: u64,
    hardware: &Hardware,
    length: Option<f64>,
) -> Vec<SheetHardware> {
    let part = hardware_size(hardware.kind, &hardware.thread).map(|s| s.part()).unwrap_or_else(|| hardware.part.clone());
    new_circles(before, after)
        .into_iter()
        .map(|(_, _, (center, radius))| SheetHardware {
            feature,
            top: false,
            kind: hardware.kind,
            thread: hardware.thread.clone(),
            length,
            part: part.clone(),
            center,
            radius,
        })
        .collect()
}

impl SurfaceSheet {
    /// The press-in hardware whose mounting hole the flat still has, in the order they were cut. A
    /// later feature may have cut the hole away; then the hardware is not listed.
    pub fn hardware_holes(&self) -> Vec<&SheetHardware> {
        let circles: Vec<(Vec2, f64)> = self.regions.iter().flat_map(|r| &r.holes).filter_map(loop_circle).collect();
        self.hardware.iter().filter(|h| circles.iter().any(|c| same_circle(*c, (h.center, h.radius), SAME))).collect()
    }

    /// The holes [`Self::hardware_holes`] lists, in its order, each with its copy: its place (from 0) among
    /// all its feature's hardware as cut. A later cut that removes another of the feature's holes doesn't
    /// change it, so a callout that names a hole keeps naming that hole, and is lost when that hole goes.
    pub fn hardware_copies(&self) -> Vec<(&SheetHardware, u32)> {
        let present = self.hardware_holes();
        let mut seen: Vec<u64> = Vec::new();
        self.hardware
            .iter()
            .filter_map(|h| {
                let copy = u32::try_from(seen.iter().filter(|f| **f == h.feature).count()).unwrap_or(u32::MAX);
                seen.push(h.feature);
                present.iter().any(|p| std::ptr::eq(*p, h)).then_some((h, copy))
            })
            .collect()
    }
}

impl SurfaceSheet {
    /// For each hole [`Self::hardware_holes`] lists, in its order, a point on the circular edge the hole
    /// has on each face of its panel, in the body's frame as the sheet is folded: the panel's frame
    /// carries the hole's circle from the flat, and a hole in no flat panel (in a bend, or the sheet
    /// can't be laid out) has none. Edges are then named from these points as any picked edge is. A sheet
    /// with no such hole is not laid out at all, and one that has some is laid out once.
    pub fn hardware_edge_points(&self) -> Vec<Option<[Vec3; 2]>> {
        self.hardware_points(true)
    }

    /// Centres on both material faces, in the same panel frame used to name the hole edges.
    fn hardware_centres(&self) -> Vec<Option<[Vec3; 2]>> {
        self.hardware_points(false)
    }

    fn hardware_points(&self, edge: bool) -> Vec<Option<[Vec3; 2]>> {
        let holes = self.hardware_holes();
        if holes.is_empty() {
            return Vec::new();
        }
        let Ok(dev) = self.develop() else { return vec![None; holes.len()] };
        let Some((panels, _)) = self.pieces_in_space_of(&dev) else { return vec![None; holes.len()] };
        let placements = dev.placements;
        holes
            .iter()
            .map(|h| {
                panels.iter().find_map(|(i, frame, own)| {
                    let local = placements.get(*i).copied().flatten()?.inverse().point(h.center);
                    let there = own.holes.iter().filter_map(loop_circle).any(|c| same_circle(c, (local, h.radius), SAME));
                    // A quarter turn round from the circle's start: a hole's edge may be two half circles
                    // meeting at 0 and 180 degrees, and a point where they meet is on both.
                    let on = |z: f64| frame.point(Vec3::new(local.x, local.y + if edge { h.radius } else { 0.0 }, z));
                    there.then(|| [on(0.0), on(self.thickness)])
                })
            })
            .collect()
    }
}

fn distances(before: Option<&SurfaceSheet>, after: &SurfaceSheet, size: &HardwareSize, what: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (region, hole, c) in new_circles(before, after) {
        // Seen as the flat pattern is read: the flat's y runs the other way.
        let at = format!("({}, {})", mm(c.0.x), mm(-c.0.y));
        let (edge, free_form) = nearest(c.0, region.loops().filter(|l| !std::ptr::eq(*l, hole)));
        let (bend, bend_free_form) = nearest(c.0, after.bends.iter().flat_map(|b| b.zone.loops()));
        if edge + 1e-9 < size.edge {
            out.push(format!("The hole at {at} is {} mm from the nearest edge, cut-out or other hole: {what} needs {} mm", mm(edge), mm(size.edge)));
        }
        // A centre inside a bend's zone is in the bend, however wide the zone: its distance to the
        // zone's boundary says nothing of it (a wide bend's middle is farther from both sides than the minimum).
        if after.bends.iter().any(|b| loop_holds(&b.zone.outer, c.0) == Some(true)) {
            out.push(format!("The hole at {at} is in a bend: {what} needs its centre {} mm from where a bend starts", mm(size.edge)));
        } else if bend + 1e-9 < size.edge {
            out.push(format!("The hole at {at} is {} mm from a bend (to where the bend starts): {what} needs {} mm", mm(bend), mm(size.edge)));
        }
        if free_form || bend_free_form {
            out.push(format!("The hole at {at}: its distance to a free-form edge was not checked"));
        }
    }
    out
}

/// Record a picked material side once; folding changes frames, never that side. Copies carry
/// the source hole's outward direction through the feature's own transforms.
pub(crate) fn place_sides(
    before: &crate::ModelState,
    after: &SurfaceSheet,
    marks: &mut [SheetHardware],
    direction: Option<Vec3>,
    copies: &[crate::Mat],
    other_side: bool,
) {
    let mut trial = after.clone();
    trial.hardware = marks.to_vec();
    let centres = trial.hardware_centres();
    for (mark, at) in marks.iter_mut().zip(centres) {
        let Some(at) = at else { continue };
        if let Some(direction) = direction {
            mark.top = cad_geom::cylinder::enters_top(at, direction) != other_side;
            continue;
        }
        mark.top = before
            .surface_sheets
            .iter()
            .filter(|s| s.body == after.body)
            .find_map(|sheet| {
                sheet.hardware_holes().into_iter().zip(sheet.hardware_centres()).find_map(|(source, points)| {
                    let points = points?;
                    copies.iter().find_map(|m| cad_geom::cylinder::copied_insert_side(points, source.top, m, at))
                })
            })
            .unwrap_or(false);
    }
}

/// A copier can share physical hardware while its seeds have different visibility choices.
/// Without seed provenance the flat records cannot say which seed supplied each new circle.
/// Keep the mounting records and BOM unchanged, but never guess a copied part's visibility.
fn uniform_part_choice<'a>(doc: &'a Document, f: &'a Feature, depth: usize) -> Option<&'a Hardware> {
    let Source::One(choice) = hardware_source(doc, f, depth) else { return None };
    if let FeatureKind::Pattern { features, bodies, .. } | FeatureKind::Mirror { features, bodies, .. } = &f.kind
        && bodies.is_empty()
    {
        if depth >= 8 {
            return None;
        }
        for seed in features.iter().filter_map(|id| doc.feature(id.0)).filter(|g| !g.suppressed) {
            let other = uniform_part_choice(doc, seed, depth + 1)?;
            if other.show_part != choice.show_part {
                return None;
            }
        }
    }
    Some(choice)
}

/// The sole interface between mounting-hole storage and purchased-part placement. When the
/// mounting record becomes a hole attribute, only this lookup and side capture need to move.
struct MountingHole<'a> {
    options: Option<&'a Hardware>,
    feature: u64,
    copy: u32,
    kind: crate::hardware_catalog::HardwareKind,
    thread: &'a str,
    length: Option<f64>,
    faces: Option<[Vec3; 2]>,
    radius: f64,
    top: bool,
}

impl SurfaceSheet {
    /// Surviving mounting holes: both material-face centres, radius and installed side. Options
    /// always come from the Hole's feature record, through feature copies; never from flat data.
    fn mounting_holes<'a>(&'a self, doc: &'a Document) -> Vec<MountingHole<'a>> {
        self.hardware_copies()
            .into_iter()
            .zip(self.hardware_centres())
            .filter_map(|((h, copy), faces)| {
                let f = doc.feature(h.feature)?;
                let Source::One(_) = hardware_source(doc, f, 0) else { return None };
                let options = uniform_part_choice(doc, f, 0);
                Some(MountingHole {
                    options,
                    feature: h.feature,
                    copy,
                    kind: h.kind,
                    thread: &h.thread,
                    length: h.length,
                    faces,
                    radius: h.radius,
                    top: h.top,
                })
            })
            .collect()
    }
}

/// Place reusable local parts after the timeline has finished. No shape or size is chosen here.
/// Later modelling never sees them as operands; a failed part only warns on its mounting hole.
pub(crate) fn add_parts(doc: &Document, state: &mut crate::ModelState) -> Vec<(u64, String)> {
    use crate::eval::{HardwareBody, ModelBody};
    use solidcraft_kernel as kernel;

    let mut notes = Vec::new();
    let mut bodies = Vec::new();
    let mut threads = Vec::new();
    for sheet in &state.surface_sheets {
        let Some(parent) = state.bodies.iter().find(|b| b.name == sheet.body) else { continue };
        for mounting in sheet.mounting_holes(doc) {
            let Some(options) = mounting.options else {
                let note = (
                    mounting.feature,
                    "the pattern or mirror copies hardware with different Show the part choices: no copied parts; pattern each choice separately"
                        .to_string(),
                );
                if !notes.contains(&note) {
                    notes.push(note);
                }
                continue;
            };
            if !options.show_part {
                continue;
            }
            let result = (|| -> crate::Result<(ModelBody, crate::ThreadInfo)> {
                let faces = mounting
                    .faces
                    .ok_or_else(|| crate::DocError::Invalid("the mounting hole is in a bend or has no flat panel: no hardware part".into()))?;
                let placement = cad_geom::cylinder::insert_placement(faces, mounting.top)
                    .ok_or_else(|| crate::DocError::Invalid("the mounting hole has no finite panel frame".into()))?;
                let part = crate::hardware_part::hardware_part(mounting.kind, mounting.thread, mounting.length, sheet.thickness)?;
                if part.shank_radius > mounting.radius + SAME {
                    return Err(crate::DocError::Invalid("the mounting hole is smaller than the shank: no hardware part".into()));
                }
                let body = kernel::place_matrix(&part.body, placement)?;
                // the sheet, what it is, and its hole's number, with the copy's own after the first
                let mut name = format!("{} {} {}", sheet.body, mounting.kind.label(), mounting.feature);
                if mounting.copy > 0 {
                    name.push_str(&format!(" ({})", mounting.copy.saturating_add(1)));
                }
                while state.bodies.iter().any(|b| b.name == name) {
                    name.push('\'');
                }
                let mut made = ModelBody::new(name.clone(), body, mounting.feature);
                made.hardware = Some(HardwareBody { sheet: sheet.body.clone(), feature: mounting.feature, copy: mounting.copy });
                made.component = parent.component;
                made.transferred = parent.transferred;
                let thread = part.thread;
                let axis = cad_geom::values::UnitVec3::new(thread.cylinder.axis)
                    .ok_or_else(|| crate::DocError::Invalid("hardware part has no axis".into()))?;
                let info = crate::ThreadInfo {
                    feature: mounting.feature,
                    body: name,
                    designation: thread.size.designation,
                    major_diameter: thread.size.major_diameter,
                    radius: thread.cylinder.radius,
                    pitch: thread.size.pitch,
                    internal: thread.internal,
                    axis_point: thread.cylinder.base,
                    axis,
                    start: 0.0,
                    end: thread.cylinder.length,
                    series: thread.size.series,
                    class: None,
                    hand: Default::default(),
                    starts: 1,
                }
                .moved(&placement)
                .ok_or_else(|| crate::DocError::Invalid("hardware thread has no finite placement".into()))?;
                Ok((made, info))
            })();
            match result {
                Ok((body, thread)) => {
                    bodies.push(body);
                    threads.push(thread);
                }
                Err(error) => notes.push((mounting.feature, error.to_string())),
            }
        }
    }
    state.bodies.extend(bodies);
    state.threads.extend(threads);
    notes
}
