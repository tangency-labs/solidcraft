//! Z-preserving DXF reader for 3D sketches: the lines, points and polylines of a drawing keep
//! their Z, which the 2D sketch reader ([`crate::read_dxf`]) drops. Survey and scanner exports
//! (total stations, laser scanners) are 3D wireframes in this form: LINE, POINT, POLYLINE with
//! 3D vertices and LWPOLYLINE at an elevation. Only the ENTITIES section is read; block
//! contents are not expanded.

use solidcraft_kernel::dxf::wire::{self, NoArc, ObjectFrame, Placement};
use solidcraft_values::Vec3;

use crate::sketch2d::MAX_ENTITIES as MAX_ENTITIES_3D;
use crate::{ArcNotes, IoError, Result};

/// One 3D entity, in millimetres (the file's `$INSUNITS` applied).
#[derive(Clone, Debug, PartialEq)]
pub enum Geom3 {
    Point(Vec3),
    /// Two or more points joined end to end.
    Polyline(Vec<Vec3>),
    /// A circular arc by its start, a point on it and its end.
    Arc([Vec3; 3]),
}

/// A 3D entity with the layer it is on (`0` when the file names none).
#[derive(Clone, Debug, PartialEq)]
pub struct Entity3 {
    pub layer: String,
    pub geom: Geom3,
}

/// What [`read_dxf_3d_at`] read, and what it has to say of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing3 {
    pub entities: Vec<Entity3>,
    /// The entities left out: their DXF type names (`SPLINE`, `INSERT`, ...) with how many of each,
    /// sorted by name.
    pub skipped: Vec<(String, usize)>,
    /// The ARCs left out or changed, by layer, in order of first use.
    pub arcs: Vec<(String, ArcNotes)>,
}

impl Drawing3 {
    /// The layers it has something on: an entity, or an ARC with something to say of it.
    #[must_use]
    pub fn layers(&self) -> Vec<String> {
        let mut out = layers_3d(&self.entities);
        for (layer, notes) in &self.arcs {
            if *notes != ArcNotes::default() && !out.contains(layer) {
                out.push(layer.clone());
            }
        }
        out
    }

    /// Keeps the entities, and the notes of ARCs, on these layers only.
    pub fn keep_layers(&mut self, layers: &[String]) {
        self.entities.retain(|e| layers.contains(&e.layer));
        self.arcs.retain(|(layer, _)| layers.contains(layer));
    }

    /// The notes of its ARCs, all layers together.
    #[must_use]
    pub fn arc_notes(&self) -> ArcNotes {
        let mut all = ArcNotes::default();
        for (_, notes) in &self.arcs {
            all.add(notes, 1);
        }
        all
    }
}

/// The 3D wire geometry of an ASCII DXF: the points and polylines of its ENTITIES section with
/// their Z kept. Arcs, circles and the arc segments of polylines come in as arcs; splines, ellipses, text and block inserts are left out and counted.
pub fn read_dxf_3d(text: &str) -> Result<Vec<Entity3>> {
    read_dxf_3d_at(text, 1.0).map(|d| d.entities)
}

/// [`read_dxf_3d`] for a drawing that will be placed at `scale`, and what it left out or changed.
/// The points are not scaled by it: it tells how wide an ARC's gap will be in the sketch, and so
/// whether the ARC is a circle its writer did not close.
pub fn read_dxf_3d_at(text: &str, scale: f64) -> Result<Drawing3> {
    let groups = groups(text);
    // Millimetres, as the 2D reader gives them: `$INSUNITS` says what the file's unit is.
    let k = crate::dxf::units_scale(&groups);
    let mut arcs: Vec<(String, ArcNotes)> = Vec::new();
    let mut skipped: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut at = 0;
    // Skip to the ENTITIES section.
    let mut found = false;
    while at < groups.len() {
        if groups[at].0 == 2 && groups[at].1 == "ENTITIES" && at > 0 && groups[at - 1].0 == 0 && groups[at - 1].1 == "SECTION" {
            found = true;
            at += 1;
            break;
        }
        at += 1;
    }
    if !found {
        return Ok(Drawing3::default());
    }
    let mut out: Vec<Entity3> = Vec::new();
    let push = |out: &mut Vec<Entity3>, g: Entity3| -> Result<()> {
        if out.len() >= MAX_ENTITIES_3D {
            return Err(IoError::Invalid("the drawing is too complex".into()));
        }
        out.push(g);
        Ok(())
    };
    while at < groups.len() {
        let (code, name) = &groups[at];
        if *code != 0 {
            at += 1;
            continue;
        }
        if name == "ENDSEC" {
            break;
        }
        let end = groups[at + 1..].iter().position(|g| g.0 == 0).map_or(groups.len(), |n| at + 1 + n);
        let body = &groups[at + 1..end];
        // A hidden entity (group 60 of 1) is no part of the drawing. A hidden polyline's vertices
        // follow it as records of their own, which are passed over below.
        if num(body, 60) == 1.0 {
            at = end;
            continue;
        }
        let layer = body.iter().find(|g| g.0 == 8).map_or_else(|| "0".to_string(), |g| g.1.clone());
        let on = |geom: Geom3| Entity3 { layer: layer.clone(), geom };
        // Paper space (group 67 of 1: a layout's border and title block) is not the model, as in a
        // flat import. A paper-space polyline's vertices are passed over below.
        if num(body, 67) == 1.0 {
            at = end;
            continue;
        }
        match name.as_str() {
            "LINE" => {
                let a = Vec3::new(num(body, 10), num(body, 20), num(body, 30));
                let b = Vec3::new(num(body, 11), num(body, 21), num(body, 31));
                if finite(a) && finite(b) && !solidcraft_math::loop_flatten::within(a, b, 1e-12) {
                    push(&mut out, on(Geom3::Polyline(vec![a, b])))?;
                }
                at = end;
            }
            "POINT" => {
                let p = Vec3::new(num(body, 10), num(body, 20), num(body, 30));
                if finite(p) {
                    push(&mut out, on(Geom3::Point(p)))?;
                }
                at = end;
            }
            "ARC" | "CIRCLE" => {
                let (c, r) = (Vec3::new(num(body, 10), num(body, 20), num(body, 30)), num(body, 40));
                let frame = ObjectFrame::new(extrusion_of(body));
                let pieces = if name == "ARC" {
                    let arc = frame.arc(c, r, [num(body, 50), num(body, 51)], k * scale).and_then(|arc| {
                        // Nothing drawn of it is an ARC left out too.
                        if arc.pieces.iter().any(|&piece| arc_entity(piece).is_some()) { Ok(arc) } else { Err(NoArc::TooSmall) }
                    });
                    let of_layer = arcs.iter().position(|(name, _)| *name == layer).unwrap_or_else(|| {
                        arcs.push((layer.clone(), ArcNotes::default()));
                        arcs.len() - 1
                    });
                    if let Some((_, notes)) = arcs.get_mut(of_layer) {
                        notes.count(&arc);
                    }
                    arc.map_or_else(|_| Vec::new(), |arc| arc.pieces)
                } else {
                    frame.circle(c, r).map_or_else(Vec::new, |halves| halves.to_vec())
                };
                for arc in pieces {
                    if let Some(g) = arc_entity(arc) {
                        push(&mut out, on(g))?;
                    }
                }
                at = end;
            }
            "LWPOLYLINE" => {
                let z = num(body, 38);
                let extrusion = extrusion_of(body);
                let closed = (num(body, 70) as i64) & 1 == 1;
                let mut verts: Vec<(Vec3, f64)> = Vec::new();
                let mut x = None;
                for (c, v) in body {
                    match *c {
                        10 => x = v.trim().parse::<f64>().ok(),
                        20 => {
                            if let (Some(px), Ok(py)) = (x.take(), v.trim().parse::<f64>()) {
                                verts.push((Vec3::new(px, py, z), 0.0));
                            }
                        }
                        // The bulge belongs to the segment that starts at the vertex before it.
                        42 => {
                            if let (Some(last), Ok(b)) = (verts.last_mut(), v.trim().parse::<f64>()) {
                                last.1 = b;
                            }
                        }
                        _ => {}
                    }
                }
                polyline_pieces(&mut out, &verts, closed, extrusion, &|o, g| push(o, on(g)))?;
                at = end;
            }
            "POLYLINE" => {
                let flags = num(body, 70) as i64;
                // Polygon and polyface meshes (16, 64) are surfaces, not wires.
                let wire = flags & (16 | 64) == 0;
                let closed = flags & 1 == 1;
                // A 2D polyline's vertices are in its object coordinate system; a 3D one's (8)
                // are world points.
                let extrusion = if flags & 8 == 0 { extrusion_of(body) } else { Vec3::new(0.0, 0.0, 1.0) };
                let mut verts: Vec<(Vec3, f64)> = Vec::new();
                at = end;
                while at < groups.len() {
                    let (c, n) = &groups[at];
                    if *c != 0 || n == "SEQEND" {
                        break;
                    }
                    let end = groups[at + 1..].iter().position(|g| g.0 == 0).map_or(groups.len(), |k| at + 1 + k);
                    if n == "VERTEX" {
                        let v = &groups[at + 1..end];
                        let vflags = num(v, 70) as i64;
                        // 16 is a spline frame control point, 128 a polyface face record.
                        if vflags & (16 | 128) == 0 {
                            let p = Vec3::new(num(v, 10), num(v, 20), num(v, 30));
                            if finite(p) {
                                // A 3D polyline (8) has no bulge: group 42 does not apply to it.
                                verts.push((p, if flags & 8 == 0 { num(v, 42) } else { 0.0 }));
                            }
                        }
                    }
                    at = end;
                }
                if wire {
                    polyline_pieces(&mut out, &verts, closed, extrusion, &|o, g| push(o, on(g)))?;
                }
            }
            other => {
                // The end marker and vertices of a polyline are part of it, not entities left out.
                if !matches!(other, "SEQEND" | "VERTEX") {
                    *skipped.entry(other.to_string()).or_insert(0) += 1;
                }
                at = end;
            }
        }
    }
    if k != 1.0 {
        for p in points_mut(&mut out) {
            *p = *p * k;
        }
    }
    Ok(Drawing3 { entities: out, skipped: skipped.into_iter().collect(), arcs })
}

/// An entity's extrusion direction (groups 210, 220, 230), (0, 0, 1) when it has none.
fn extrusion_of(body: &[(i32, String)]) -> Vec3 {
    if [210, 220, 230].iter().any(|c| body.iter().any(|g| g.0 == *c)) {
        Vec3::new(num(body, 210), num(body, 220), num(body, 230))
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    }
}

/// A polyline's vertices (object coordinates, with the bulge of the segment that starts at each)
/// as entities. Without bulges it is one polyline, closed on its first point when `closed`. With
/// bulges each curved segment is an arc and the straight runs between them are polylines.
fn polyline_pieces(
    out: &mut Vec<Entity3>,
    verts: &[(Vec3, f64)],
    closed: bool,
    extrusion: Vec3,
    push: &dyn Fn(&mut Vec<Entity3>, Geom3) -> Result<()>,
) -> Result<()> {
    let frame = ObjectFrame::new(extrusion);
    let world = |p: Vec3| frame.to_world(p);
    if verts.iter().all(|(_, b)| *b == 0.0 || !b.is_finite()) {
        return finish_polyline(out, verts.iter().map(|(p, _)| world(*p)).collect(), closed, push);
    }
    let mut run: Vec<Vec3> = Vec::new();
    let flush = |out: &mut Vec<Entity3>, run: &mut Vec<Vec3>| -> Result<()> {
        let mut pts = std::mem::take(run);
        pts.dedup_by(|a, b| solidcraft_math::loop_flatten::within(*a, *b, 1e-12));
        if pts.len() >= 2 { push(out, Geom3::Polyline(pts)) } else { Ok(()) }
    };
    let segments = if closed { verts.len() } else { verts.len().saturating_sub(1) };
    for (i, (from, bulge)) in verts.iter().enumerate().take(segments) {
        let Some((to, _)) = verts.get((i + 1) % verts.len()) else { continue };
        let (a, b) = (world(*from), world(*to));
        match bulge {
            b0 if *b0 != 0.0 && b0.is_finite() => {
                flush(out, &mut run)?;
                if let Some(m) = frame.bulge_middle(*from, *to, *b0)
                    && !solidcraft_math::loop_flatten::within(a, b, 1e-12)
                    && let Some(g) = arc_entity([a, m, b])
                {
                    push(out, g)?;
                }
            }
            _ => {
                if run.last().is_none_or(|l| !solidcraft_math::loop_flatten::within(*l, a, 1e-12)) {
                    run.push(a);
                }
                run.push(b);
            }
        }
    }
    flush(out, &mut run)
}

/// An arc through three points; its chord when they are collinear (an arc of huge radius, which the
/// 3D sketch cannot hold as an arc); nothing when its ends coincide.
fn arc_entity(arc: [Vec3; 3]) -> Option<Geom3> {
    let [from, _, to] = arc;
    if wire::is_arc(arc) {
        Some(Geom3::Arc(arc))
    } else if !solidcraft_math::loop_flatten::within(from, to, 1e-12) {
        Some(Geom3::Polyline(vec![from, to]))
    } else {
        None
    }
}

fn finish_polyline(out: &mut Vec<Entity3>, mut pts: Vec<Vec3>, closed: bool, push: &dyn Fn(&mut Vec<Entity3>, Geom3) -> Result<()>) -> Result<()> {
    pts.dedup_by(|a, b| solidcraft_math::loop_flatten::within(*a, *b, 1e-12));
    if closed && let Some(first) = pts.first().copied() {
        // A closed loop ends on its first point exactly, so it is found as a loop.
        match pts.last_mut() {
            Some(last) if solidcraft_math::loop_flatten::within(*last, first, 1e-12) => *last = first,
            _ => pts.push(first),
        }
    }
    if pts.len() >= 2 { push(out, Geom3::Polyline(pts)) } else { Ok(()) }
}

fn finite(p: Vec3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

/// The first number in `code` of an entity's groups, 0 when it has none.
fn num(body: &[(i32, String)], code: i32) -> f64 {
    body.iter().find(|g| g.0 == code).and_then(|g| g.1.trim().parse::<f64>().ok()).unwrap_or(0.0)
}

fn groups(text: &str) -> Vec<(i32, String)> {
    let mut lines = crate::text_lines(crate::dxf::without_byte_order_mark(text));
    let mut out = Vec::new();
    while let (Some(c), Some(v)) = (lines.next(), lines.next()) {
        if let Ok(code) = c.trim().parse::<i32>() {
            out.push((code, v.trim().to_string()));
        }
    }
    out
}

fn points_mut(geom: &mut [Entity3]) -> impl Iterator<Item = &mut Vec3> {
    geom.iter_mut().flat_map(|e| match &mut e.geom {
        Geom3::Point(p) => std::slice::from_mut(p).iter_mut(),
        Geom3::Polyline(v) => v.iter_mut(),
        Geom3::Arc(a) => a.iter_mut(),
    })
}

/// The box of every point, as `(min, max)`, each `[x, y, z]`; `None` when there are none.
pub fn bounds_3d(geom: &[Entity3]) -> Option<([f64; 3], [f64; 3])> {
    // An arc counts by its extent, not by the three points that define it.
    let mut pts: Vec<Vec3> = Vec::new();
    for e in geom {
        match &e.geom {
            Geom3::Point(p) => pts.push(*p),
            Geom3::Polyline(v) => pts.extend(v.iter().copied()),
            Geom3::Arc(arc) => pts.extend(arc_box(arc)),
        }
    }
    let [lo, hi] = wire::extent(pts)?;
    Some(([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]))
}

/// The least and greatest corners of an arc's box; its own points where they are no arc.
fn arc_box(arc: &[Vec3; 3]) -> Vec<Vec3> {
    wire::arc_extent(*arc).map_or_else(|| arc.to_vec(), |corners| corners.to_vec())
}

/// Place the drawing: move `pivot` to the origin, turn by `degrees` about Z, scale by `k`, then
/// move by `offset`.
///
/// # Errors
/// A value that is not finite, or a scale not above 0.
pub fn place_entities(geom: &mut [Entity3], pivot: [f64; 3], k: f64, degrees: f64, offset: [f64; 3]) -> Result<()> {
    let placement = Placement::new(pivot, degrees, k, offset)
        .ok_or_else(|| IoError::Invalid("the drawing's place, turn or scale is not a usable number".into()))?;
    for p in points_mut(geom) {
        *p = placement.point(*p);
    }
    Ok(())
}

/// Snap each closed polyline (first point = last) that is flat within `tol` onto a plane, so
/// SolidCraft finds it as a planar loop: scanner and survey corners are measured, never exactly
/// coplanar, and a planar loop needs its points on one plane to 1e-5 mm. Each loop's plane goes
/// through its centroid with the normal of Newell's method. The loops are flattened together: a
/// corner two loops share (same coordinates) stays one point and settles where its loops' planes
/// meet, by repeatedly projecting every corner onto each of its loops' planes and averaging. A
/// loop that deviates more than `tol`, or has no area, is left as measured, though a corner it
/// shares with a flattened loop moves with it. Returns how many loops were flattened and how many
/// were left.
pub fn flatten_closed_loops(geom: &mut [Entity3], tol: f64) -> (usize, usize) {
    let mut polys: Vec<&mut Vec<Vec3>> = geom
        .iter_mut()
        .filter_map(|g| match &mut g.geom {
            Geom3::Polyline(v) => Some(v),
            Geom3::Point(_) | Geom3::Arc(_) => None,
        })
        .collect();
    solidcraft_math::loop_flatten::flatten_closed_loops(&mut polys, tol)
}

/// The layer names of a drawing's 3D entities, in order of first use.
pub fn layers_3d(geom: &[Entity3]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for g in geom {
        if !out.contains(&g.layer) {
            out.push(g.layer.clone());
        }
    }
    out
}

/// Whether the drawing leaves one plane: its Z spread is over `tol` (file units).
pub fn spans_z(geom: &[Entity3], tol: f64) -> bool {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for g in geom {
        let arc_pts;
        let pts: &[Vec3] = match &g.geom {
            Geom3::Point(p) => std::slice::from_ref(p),
            Geom3::Polyline(v) => v,
            Geom3::Arc(arc) => {
                arc_pts = arc_box(arc);
                &arc_pts
            }
        };
        for p in pts {
            lo = lo.min(p.z);
            hi = hi.max(p.z);
        }
    }
    hi - lo > tol
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dxf(entities: &str) -> String {
        format!("0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n")
    }

    fn points_of(g: &Geom3) -> Vec<(f64, f64, f64)> {
        match g {
            Geom3::Point(p) => vec![(p.x, p.y, p.z)],
            Geom3::Polyline(v) => v.iter().map(|p| (p.x, p.y, p.z)).collect(),
            Geom3::Arc(a) => a.iter().map(|p| (p.x, p.y, p.z)).collect(),
        }
    }

    fn near(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9
    }

    #[test]
    fn the_files_units_are_applied_so_the_points_are_in_millimetres() {
        let text = format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n1\n0\nENDSEC\n{}", dxf("0\nLINE\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n1\n"));
        let pts = points_of(&read_dxf_3d(&text).unwrap()[0].geom);
        assert!(near(pts[1], (25.4, 0.0, 25.4)), "{pts:?}");
    }

    /// An entity whose group 60 is 1 is hidden, a polyline with its vertices: it is neither drawn nor
    /// counted as left out.
    #[test]
    fn hidden_entities_are_not_drawn() {
        let hidden = "0\nLINE\n60\n1\n10\n0\n20\n3\n30\n0\n11\n9\n21\n3\n31\n0\n0\nSPLINE\n60\n1\n0\nPOLYLINE\n60\n1\n66\n1\n70\n8\n0\nVERTEX\n10\n5\n20\n5\n30\n5\n0\nVERTEX\n10\n6\n20\n5\n30\n5\n0\nSEQEND\n";
        let shown = "0\nLINE\n60\n0\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n";
        let Drawing3 { entities, skipped: left_out, .. } = read_dxf_3d_at(&dxf(&format!("{hidden}{shown}")), 1.0).unwrap();
        assert_eq!(left_out, []);
        assert_eq!(entities.iter().map(|e| points_of(&e.geom)).collect::<Vec<_>>(), [vec![(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]]);
    }

    #[test]
    fn a_polyline_in_a_flipped_object_system_is_read_in_world_coordinates() {
        // Extrusion (0, 0, -1), elevation 5: the vertex (1, 2) is the world point (-1, 2, -5).
        let e = "0\nLWPOLYLINE\n90\n2\n70\n0\n38\n5\n210\n0\n220\n0\n230\n-1\n10\n1\n20\n2\n10\n3\n20\n2\n";
        let pts = points_of(&read_dxf_3d(&dxf(e)).unwrap()[0].geom);
        assert!(near(pts[0], (-1.0, 2.0, -5.0)) && near(pts[1], (-3.0, 2.0, -5.0)), "{pts:?}");
    }

    #[test]
    fn a_closed_polyline_ends_exactly_on_its_first_point() {
        // The last vertex is within 1e-12 of the first but not equal to it.
        let e = "0\nLWPOLYLINE\n90\n4\n70\n1\n10\n0\n20\n0\n10\n1\n20\n0\n10\n1\n20\n1\n10\n0\n20\n5e-13\n";
        let pts = points_of(&read_dxf_3d(&dxf(e)).unwrap()[0].geom);
        assert_eq!(pts.len(), 4, "{pts:?}");
        assert_eq!(pts.first(), pts.last(), "{pts:?}");
    }

    #[test]
    fn what_is_left_out_is_counted_by_type() {
        let e = "0\nSPLINE\n10\n0\n20\n0\n0\nTEXT\n10\n0\n20\n0\n1\nA\n0\nTEXT\n10\n5\n20\n0\n1\nB\n\
                 0\nINSERT\n2\nB\n10\n0\n20\n0\n0\nLINE\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n";
        let read = read_dxf_3d_at(&dxf(e), 1.0).unwrap();
        assert_eq!(read.entities.len(), 1);
        assert_eq!(read.skipped, vec![("INSERT".to_string(), 1), ("SPLINE".to_string(), 1), ("TEXT".to_string(), 2)]);
    }

    /// An entity whose group 67 is 1 is in paper space (a title block, a border), not in the model:
    /// it is neither drawn nor counted, and a paper-space polyline takes its vertices with it.
    #[test]
    fn paper_space_is_no_part_of_the_model() {
        let border = "0\nLINE\n67\n1\n10\n0\n20\n0\n11\n420\n21\n297\n0\nTEXT\n67\n1\n10\n0\n20\n0\n1\nTITLE\n";
        let frame = "0\nPOLYLINE\n67\n1\n66\n1\n70\n1\n0\nVERTEX\n67\n1\n10\n0\n20\n0\n0\nVERTEX\n67\n1\n10\n420\n20\n0\n0\nSEQEND\n67\n1\n";
        let model = "0\nLINE\n67\n0\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n5\n";
        let Drawing3 { entities: read, skipped, .. } = read_dxf_3d_at(&dxf(&format!("{border}{frame}{model}")), 1.0).unwrap();
        assert_eq!(read.iter().map(|e| points_of(&e.geom)).collect::<Vec<_>>(), [vec![(0.0, 0.0, 0.0), (1.0, 0.0, 5.0)]]);
        assert!(skipped.is_empty(), "{skipped:?}");
    }

    #[test]
    fn a_3d_polyline_ignores_a_bulge_and_a_repeated_corner_does_not_break_a_run() {
        // POLYLINE flag 8 (3D): group 42 does not apply, so the segment stays straight.
        let e = "0\nPOLYLINE\n70\n8\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n42\n1\n0\nVERTEX\n10\n2\n20\n0\n30\n0\n0\nSEQEND\n";
        let read = read_dxf_3d(&dxf(e)).unwrap();
        assert_eq!(read.len(), 1);
        assert!(matches!(read[0].geom, Geom3::Polyline(_)), "{:?}", read[0].geom);
        // A 2D polyline with a bulge and a repeated corner after it: the straight run has no repeat.
        let e = "0\nLWPOLYLINE\n90\n4\n70\n0\n10\n0\n20\n0\n42\n1\n10\n2\n20\n0\n10\n2\n20\n0\n10\n3\n20\n0\n";
        let read = read_dxf_3d(&dxf(e)).unwrap();
        assert!(read.iter().any(|g| matches!(g.geom, Geom3::Arc(_))));
        for g in &read {
            if let Geom3::Polyline(v) = &g.geom {
                assert!(v.windows(2).all(|w| w[0] != w[1]), "{v:?}");
            }
        }
    }

    #[test]
    fn a_bulge_too_small_to_curve_comes_in_as_a_line_and_arcs_are_sized_by_their_extent() {
        let e = "0\nLWPOLYLINE\n90\n2\n70\n0\n10\n0\n20\n0\n42\n1e-15\n10\n2\n20\n0\n";
        let read = read_dxf_3d(&dxf(e)).unwrap();
        assert!(read.iter().all(|g| !matches!(g.geom, Geom3::Arc(_))), "{read:?}");
        assert_eq!(read.len(), 1);
        // A 270 degree arc of radius 10 is 20 wide and 20 tall, not the width of its three points.
        let arc = "0\nARC\n10\n0\n20\n0\n40\n10\n50\n0\n51\n270\n";
        let read = read_dxf_3d(&dxf(arc)).unwrap();
        let (lo, hi) = bounds_3d(&read).unwrap();
        assert!((hi[0] - lo[0] - 20.0).abs() < 1e-9 && (hi[1] - lo[1] - 20.0).abs() < 1e-9, "{lo:?} {hi:?}");
    }

    /// Two equal angles draw nothing, as in AutoCAD; 0 to 360 is a circle.
    #[test]
    fn an_arc_of_no_length_is_left_out_and_counted_and_a_whole_turn_is_a_circle() {
        let arc = |from: &str, to: &str| format!("0\nARC\n10\n0\n20\n0\n40\n3\n50\n{from}\n51\n{to}\n");
        let read = read_dxf_3d_at(&dxf(&arc("40", "40")), 1.0).unwrap();
        assert_eq!((read.entities.len(), read.arc_notes().without_length), (0, 1));
        for (from, to) in [("0", "360"), ("360", "0"), ("30", "390"), ("0", "720")] {
            let read = read_dxf_3d_at(&dxf(&arc(from, to)), 1.0).unwrap();
            assert_eq!((read.entities.len(), read.arc_notes().without_length, read.arc_notes().closed), (2, 0, 0), "{from} {to}");
            assert_eq!(points_of(&read.entities[0].geom)[2], points_of(&read.entities[1].geom)[0]);
            assert_eq!(points_of(&read.entities[1].geom)[2], points_of(&read.entities[0].geom)[0]);
        }
    }

    /// On a radius of 100, 1e-4 degrees left out is a gap of 200 sin(0.00005 deg) = 1.745e-4 mm, under the
    /// 0.001 mm that closes a nearly whole arc. Imported 10 times as large it is 1.745e-3 mm, and is kept.
    #[test]
    fn a_nearly_whole_arc_is_closed_by_its_gap_in_the_sketch() {
        let text = dxf("0\nARC\n10\n0\n20\n0\n40\n100\n50\n0\n51\n359.9999\n");
        let read = read_dxf_3d_at(&text, 1.0).unwrap();
        assert_eq!((read.entities.len(), read.arc_notes().closed), (2, 1));
        assert!((read.arc_notes().widest_gap - 1.745_329e-4).abs() < 1e-9, "{}", read.arc_notes().widest_gap);
        let ends = |d: &Drawing3| (points_of(&d.entities[0].geom)[0], points_of(&d.entities.last().unwrap().geom)[2]);
        let (a, b) = ends(&read);
        assert_eq!(a, b);
        let read = read_dxf_3d_at(&text, 10.0).unwrap();
        assert_eq!((read.arc_notes().closed, read.arc_notes().widest_gap), (0, 0.0));
        let (a, b) = ends(&read);
        assert!(((a.1 - b.1).abs() - 1.745_329e-4).abs() < 1e-9, "{a:?} {b:?}");
    }

    #[test]
    fn notes_of_arcs_go_with_their_layer() {
        let arc = |layer: &str, to: &str| format!("0\nARC\n8\n{layer}\n10\n0\n20\n0\n40\n3\n50\n40\n51\n{to}\n");
        let text = dxf(&[arc("A", "40"), arc("B", "90"), arc("C", "40"), arc("C", "40")].concat());
        let mut read = read_dxf_3d_at(&text, 1.0).unwrap();
        assert_eq!((read.layers(), read.arc_notes().without_length), (vec!["B".to_string(), "A".into(), "C".into()], 3));
        read.keep_layers(&["A".into(), "B".into()]);
        assert_eq!((read.entities.len(), read.arc_notes().without_length), (1, 1));
        read.keep_layers(&["B".into()]);
        assert_eq!((read.entities.len(), read.arc_notes()), (1, ArcNotes::default()));
    }

    /// Beside a good LINE, and on a layer of its own: a radius of 0, one below 0 and an angle past any
    /// number; and arcs whose points are one, by their distance from the origin (a step there is 2 mm)
    /// or by their radius. Their angles differ, so none is called an arc from an angle to itself.
    #[test]
    fn an_arc_that_draws_nothing_is_counted_by_its_reason() {
        let arc = |at: &str, r: &str, to: &str| format!("0\nARC\n8\nA\n10\n{at}\n20\n{at}\n40\n{r}\n50\n0\n51\n{to}\n");
        let line = "0\nLINE\n8\nL\n10\n0\n20\n0\n11\n1\n21\n0\n".to_string();
        let bad = [arc("0", "0", "90"), arc("0", "-3", "90"), arc("0", "3", "1e999")].concat();
        let small = [arc("1e16", "0.1", "90"), arc("0", "1e-13", "90")].concat();
        for (arcs, want) in [(bad, ArcNotes { bad_values: 3, ..ArcNotes::default() }), (small, ArcNotes { too_small: 2, ..ArcNotes::default() })] {
            let mut read = read_dxf_3d_at(&dxf(&[line.clone(), arcs].concat()), 1.0).unwrap();
            assert_eq!((read.entities.len(), read.arc_notes()), (1, want));
            assert_eq!(read.layers(), ["L", "A"]);
            read.keep_layers(&["L".into()]);
            assert_eq!((read.entities.len(), read.arc_notes()), (1, ArcNotes::default()));
        }
    }

    /// The angles are compared as written: 40 to 40 is one angle; 405 to 45.00000000000001 is an arc
    /// of 7e-15 degrees, too small to draw; 405 to 45 is a circle.
    #[test]
    fn two_angles_a_turn_apart_are_not_the_same_angle() {
        let arc = |from: &str, to: &str| format!("0\nARC\n10\n0\n20\n0\n40\n1\n50\n{from}\n51\n{to}\n");
        let read = |arcs: &[String]| read_dxf_3d_at(&dxf(&arcs.concat()), 1.0).unwrap();
        let left_out = read(&[arc("405", "45.00000000000001"), arc("40", "40")]);
        assert_eq!((left_out.entities.len(), left_out.arc_notes()), (0, ArcNotes { without_length: 1, too_small: 1, ..ArcNotes::default() }));
        let whole = read(&[arc("405", "45")]);
        assert_eq!((whole.entities.len(), whole.arc_notes()), (2, ArcNotes::default()));
    }

    #[test]
    fn a_drawing_is_placed_about_its_pivot_exactly_at_a_quarter_turn() {
        let mut g = vec![Entity3 { layer: "0".into(), geom: Geom3::Point(Vec3::new(3.0, 1.0, 5.0)) }];
        place_entities(&mut g, [1.0, 1.0, 1.0], 2.0, 90.0, [10.0, 20.0, 30.0]).unwrap();
        assert_eq!(g[0].geom, Geom3::Point(Vec3::new(10.0, 24.0, 38.0)));
        assert!(place_entities(&mut g, [0.0; 3], 0.0, 0.0, [0.0; 3]).is_err());
    }

    #[test]
    fn a_3d_polyline_keeps_its_z() {
        let t = dxf("0\nPOLYLINE\n8\nL1\n70\n8\n0\nVERTEX\n10\n0\n20\n0\n30\n5\n70\n32\n0\nVERTEX\n10\n10\n20\n0\n30\n-5\n70\n32\n0\nSEQEND\n");
        let g = read_dxf_3d(&t).unwrap();
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].layer, "L1");
        assert_eq!(g[0].geom, Geom3::Polyline(vec![Vec3::new(0.0, 0.0, 5.0), Vec3::new(10.0, 0.0, -5.0)]));
        assert!(spans_z(&g, 1e-6));
    }

    #[test]
    fn lines_points_and_a_closed_polyline() {
        let t = dxf("0\nLINE\n10\n0\n20\n0\n30\n1\n11\n1\n21\n1\n31\n2\n0\nPOINT\n10\n3\n20\n4\n30\n5\n\
             0\nPOLYLINE\n70\n9\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n0\nVERTEX\n10\n1\n20\n0\n30\n0\n0\nVERTEX\n10\n1\n20\n1\n30\n0\n0\nSEQEND\n");
        let g = read_dxf_3d(&t).unwrap();
        assert_eq!(g.len(), 3);
        assert_eq!(g[1].geom, Geom3::Point(Vec3::new(3.0, 4.0, 5.0)));
        let Geom3::Polyline(p) = &g[2].geom else { panic!("polyline") };
        assert_eq!(p.len(), 4);
        assert_eq!(p.first(), p.last());
    }

    #[test]
    fn a_nearly_flat_loop_is_snapped_to_its_plane_only_within_the_tolerance() {
        let t = dxf(
            "0\nPOLYLINE\n70\n9\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n0\nVERTEX\n10\n10\n20\n0\n30\n0.4\n0\nVERTEX\n10\n10\n20\n10\n30\n0\n0\nVERTEX\n10\n0\n20\n10\n30\n0.4\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n0\nSEQEND\n",
        );
        let mut g = read_dxf_3d(&t).unwrap();
        assert_eq!(flatten_closed_loops(&mut g, 2.0), (1, 0));
        let Geom3::Polyline(v) = &g[0].geom else { panic!("polyline") };
        assert!(v.iter().all(|p| (p.z - v[0].z).abs() < 1e-9), "{v:?}");
        // Over the tolerance, or with none given: left as measured.
        let mut g = read_dxf_3d(&t).unwrap();
        assert_eq!(flatten_closed_loops(&mut g, 0.1), (0, 1));
        let mut g = read_dxf_3d(&t).unwrap();
        assert_eq!(flatten_closed_loops(&mut g, 0.0), (0, 0));
        assert_eq!(g, read_dxf_3d(&t).unwrap());
    }

    #[test]
    fn loops_that_share_corners_are_flattened_together_and_stay_joined() {
        // A floor (z = 0, one corner 0.3 high) and a wall (y = 0, one corner 0.2 off) sharing the
        // edge (0,0,0)-(10,0,0.3): flattening each alone would pull the shared corners apart.
        let t = dxf(
            "0\nPOLYLINE\n70\n9\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n0\nVERTEX\n10\n10\n20\n0\n30\n0.3\n0\nVERTEX\n10\n10\n20\n10\n30\n0\n0\nVERTEX\n10\n0\n20\n10\n30\n0\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n0\nSEQEND\n\
             0\nPOLYLINE\n70\n9\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n0\nVERTEX\n10\n10\n20\n0\n30\n0.3\n0\nVERTEX\n10\n10\n20\n0.2\n30\n10\n0\nVERTEX\n10\n0\n20\n0\n30\n10\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n0\nSEQEND\n",
        );
        let mut g = read_dxf_3d(&t).unwrap();
        assert_eq!(flatten_closed_loops(&mut g, 2.0), (2, 0));
        let (Geom3::Polyline(a), Geom3::Polyline(b)) = (&g[0].geom, &g[1].geom) else { panic!("polylines") };
        assert_eq!(a[0], b[0]);
        assert_eq!(a[1], b[1]);
        for v in [a, b] {
            let ring = &v[..4];
            let (p, q, r) = (ring[0], ring[1], ring[2]);
            let (u, w) = ([q.x - p.x, q.y - p.y, q.z - p.z], [r.x - p.x, r.y - p.y, r.z - p.z]);
            let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let off = (ring[3].x - p.x) * n[0] / nl + (ring[3].y - p.y) * n[1] / nl + (ring[3].z - p.z) * n[2] / nl;
            assert!(off.abs() < 1e-6, "{off}");
        }
    }

    #[test]
    fn a_flat_drawing_does_not_span_z() {
        let t = dxf("0\nLINE\n10\n0\n20\n0\n30\n0\n11\n1\n21\n1\n31\n0\n");
        assert!(!spans_z(&read_dxf_3d(&t).unwrap(), 1e-6));
    }

    #[test]
    fn a_3d_dxf_with_carriage_return_line_ends_reads_like_one_with_line_feeds() {
        let text = dxf("0\nLINE\n10\n0\n20\n0\n30\n0\n11\n1\n21\n2\n31\n3\n").replace('\n', "\r");
        let pts = points_of(&read_dxf_3d(&text).unwrap()[0].geom);
        assert!(near(pts[0], (0.0, 0.0, 0.0)) && near(pts[1], (1.0, 2.0, 3.0)), "{pts:?}");
    }
}
