//! Multi-trim (#4003 `frame.multi_trim`): a tube cut by the shapes of other tubes — end cuts, copes, notches in a
//! tube's middle, overlaps and fits to earlier frames.
//!
//! A tube end is cut to the tubes it meets, as a fabricator fits it. The tool is the other tube with its hole filled
//! and its corner radii squared off, built from its section ([`squared_outline`]): a fitted end stops flat on a flat
//! side, and is an exact fishmouth on a round tube. A Coped frame (#17854) cuts to the other tube's real shape
//! instead, its radii kept ([`coped_tool`]). A weld gap grows the tool, so the end stands off by it. Exact geometry
//! only, never a mesh.

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{self as kernel, BoolOp, PointClass};

use crate::frame_corners::Cut;
use crate::lineage::{Lineage, Traced, numbered_tool};
use crate::{DocError, Result};

/// The section's outer outlines as they are, radii kept; holes dropped: the tube filled.
pub fn filled_outline(regions: &[Region2]) -> Vec<Region2> {
    regions.iter().map(|r| Region2 { outer: r.outer.clone(), holes: Vec::new() }).collect()
}

/// The section's outer outlines with every outside corner arc that sits between two straight sides replaced by the
/// corner they meet at (an inside corner's fillet kept); holes dropped. A round section (no straight sides) keeps its arcs.
pub fn squared_outline(regions: &[Region2]) -> Vec<Region2> {
    regions.iter().map(|r| Region2 { outer: squared(&r.outer), holes: Vec::new() }).collect()
}

/// `outline` with each outside corner's arc between two lines replaced by the point where the lines meet ([`cornered`]).
/// Only an outside corner's: squaring an inside corner's (an angle's or a channel's root fillet) would cut into the
/// member's material.
fn squared(outline: &Loop2) -> Loop2 {
    cornered(outline, |inside, _| !inside)
}

/// `outline` with each inside corner's fillet of radius at most `gap` between two lines replaced by the point where the
/// lines meet ([`cornered`]). Grown by `gap`, such a fillet would turn inside out; grown by `gap`, the sharp corner gives
/// exactly the same outline: every point of the fillet's fill lies at least `gap` from where the grown lines meet once
/// `gap` reaches its radius, so the fill adds nothing to the grown shape. A radius within the kernel's offset tolerance
/// (1e-6) above the gap counts too: its grown arc would be no bigger than that, and the kernel refuses it.
fn sharpened(outline: &Loop2, gap: f64) -> Loop2 {
    cornered(outline, |inside, radius| inside && radius <= gap + 1e-6)
}

/// `outline` with each arc between two lines that `which` picks (from whether it is an inside corner's and its radius)
/// replaced by the point where the lines meet. An outside corner's is replaced only when that point lies within twice
/// the arc's radius of both its ends: lines nearly parallel round an arc meet far out, and that corner would stand out
/// of the section and cut ends nowhere near the tube, so the arc stays (claude_fusion `fill.squared` keeps the shape
/// when a squared corner stands out of its radius). An inside corner's point lies in the material the fillet fills, so
/// it never stands out, however sharp the corner.
fn cornered(outline: &Loop2, which: impl Fn(bool, f64) -> bool) -> Loop2 {
    let segs = &outline.segs;
    let n = segs.len();
    let line = |k: usize| match segs.get(k.checked_rem(n)?) {
        Some(Seg2::Line { a, b }) => Some((*a, *b)),
        _ => None,
    };
    let inside = solidcraft_kernel::planar::inside_corner_arcs(outline);
    // The corner replacing segment k, when it is a picked arc between two lines that meet near it.
    let corner = |k: usize| {
        let at = k.checked_rem(n)?;
        let arc = segs.get(at)?;
        let Seg2::Arc { radius, .. } = *arc else { return None };
        let inside = inside.get(at).copied().unwrap_or(false);
        if !which(inside, radius.abs()) {
            return None;
        }
        let at = meet(line(k + n - 1)?, line(k + 1)?)?;
        (inside || at.dist(arc.start()).max(at.dist(arc.end())) <= 2.0 * radius.abs()).then_some(at)
    };
    let segs = segs
        .iter()
        .enumerate()
        .filter_map(|(k, seg)| match *seg {
            Seg2::Line { a, b } => Some(Seg2::Line { a: corner(k + n - 1).unwrap_or(a), b: corner(k + 1).unwrap_or(b) }),
            Seg2::Arc { .. } if corner(k).is_some() => None,
            _ => Some(*seg),
        })
        .collect();
    Loop2 { segs }
}

/// Where the lines through (a, b) and (c, d) meet; `None` for parallel lines.
fn meet((a, b): (Vec2, Vec2), (c, d): (Vec2, Vec2)) -> Option<Vec2> {
    let (u, v) = (b - a, d - c);
    let across = u.cross(v);
    if across.abs() <= 1e-12 * u.len() * v.len() {
        return None;
    }
    Some(a + u * ((c - a).cross(v) / across))
}

/// Whether the section is open, like an angle, a channel or a beam: some corner of an outer outline turns inward
/// (a line meeting the next at an inside corner, or an inside corner's fillet). A tube's or a bar's never does.
pub fn is_open(regions: &[Region2]) -> bool {
    regions.iter().any(|r| solidcraft_kernel::planar::is_open(&r.outer))
}

/// The corners of the rectangle round each of the section's outer outlines (an arc's whole circle's box, a curve's
/// control points'): what bounds the section, however open.
pub fn box_corners(regions: &[Region2]) -> Vec<Vec2> {
    regions
        .iter()
        .flat_map(|r| {
            let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
            let mut add = |p: Vec2| {
                if p.x.is_finite() && p.y.is_finite() {
                    lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
                    hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
                }
            };
            for g in &r.outer.segs {
                match *g {
                    Seg2::Arc { center, radius, .. } => {
                        let r = radius.abs();
                        add(Vec2::new(center.x - r, center.y - r));
                        add(Vec2::new(center.x + r, center.y + r));
                    }
                    // A Bézier piece lies inside its control points' hull, so their box bounds it.
                    Seg2::Line { a, b } => [a, b].into_iter().for_each(&mut add),
                    Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].into_iter().for_each(&mut add),
                    Seg2::Conic { a, apex, b, .. } => [a, apex, b].into_iter().for_each(&mut add),
                    Seg2::Bezier { n, p } | Seg2::Rational { n, p, .. } => p.iter().take(usize::from(n) + 1).copied().for_each(&mut add),
                }
            }
            if lo.x > hi.x { Vec::new() } else { vec![lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)] }
        })
        .collect()
}

/// A tube's cutting tool: the squared outline extruded on `plane` from `start` to `end` (as the tube is), then
/// the same plane cuts as the tube (stage 1 Cut list), traced as a numbered tool. A weld gap `gap` (mm) grows it by
/// that much all round ([`tool`]).
pub fn fit_tool(plane: &Plane, regions: &[Region2], start: f64, end: f64, cuts: &[Cut], gap: f64) -> Result<Traced> {
    tool(plane, &squared_outline(regions), start, end, cuts, gap)
}

/// [`fit_tool`] of the tube's real shape ([`filled_outline`]): what a Coped frame (#17854) cuts a tube to.
pub fn coped_tool(plane: &Plane, regions: &[Region2], start: f64, end: f64, cuts: &[Cut], gap: f64) -> Result<Traced> {
    tool(plane, &filled_outline(regions), start, end, cuts, gap)
}

/// `outline` extruded on `plane` from `start` to `end`, then cut by `cuts`, traced as a numbered tool. A weld gap
/// `gap` (mm) grows the outline outward by it and moves each cut out by it, built out far enough to reach the moved
/// cut, so the tool stands `gap` clear of the tube everywhere, its own cut ends included; at 0 the tube as it is.
fn tool(plane: &Plane, outline: &[Region2], start: f64, end: f64, cuts: &[Cut], gap: f64) -> Result<Traced> {
    if gap > 0.0 {
        // The kernel's message speaks of a taper: say what the gap needs.
        let refuse = |_| {
            DocError::Invalid(format!(
                "not supported yet: a weld gap of {gap} mm round this member profile, whose outline can't grow by it (an inside \
                 corner's rounding it can't grow round, an arc meeting a side at a sharp corner, or a side the gap \
                 swallows)"
            ))
        };
        let grown = outline
            .iter()
            .map(|r| {
                let ccw = if r.outer.is_ccw() { r.outer.clone() } else { r.outer.reversed() };
                // An inside corner's fillet no bigger than the gap grows to the same shape as its sharp corner, which
                // can grow: a beam's or a channel's root radius smaller than the gap.
                let ccw = sharpened(&ccw, gap);
                Ok(Region2 {
                    outer: Loop2 { segs: kernel::offset_loop(&ccw, gap).map_err(refuse)?.into_iter().flatten().collect() },
                    holes: Vec::new(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // A cut keeping the tool's far side (its normal along the extrusion) trims its start. Moved out by the gap, it
        // meets the grown section up to twice the gap over its slope further out.
        let (mut start, mut end) = (start, end);
        let z = plane.normal();
        for c in cuts {
            let along = c.normal.dot(z);
            if along.abs() > 1e-9 {
                let more = 2.0 * gap / along.abs();
                if along > 0.0 { start -= more } else { end += more }
            }
        }
        let moved: Vec<Cut> = cuts.iter().map(|c| Cut { origin: c.origin - c.normal * gap, normal: c.normal }).collect();
        return tool(plane, &grown, start, end, &moved, 0.0);
    }
    let mut bodies = kernel::extrude(plane, outline, start, end)?;
    let (Some(mut body), true) = (bodies.pop(), bodies.is_empty()) else {
        return Err(DocError::Invalid("a tube's fitting tool is not one solid".into()));
    };
    for cut in cuts {
        let _span = solidcraft_profile::span("doc", "fit_tool_cut");
        let plane = Plane::from_normal(cut.origin, cut.normal).ok_or_else(|| DocError::Invalid("a tube's corner cut has no plane".into()))?;
        body =
            kernel::half_space_part(&body, &plane, true)?.ok_or_else(|| DocError::Invalid("a tube's fitting tool was cut away completely".into()))?;
    }
    Ok(numbered_tool(body))
}

/// `member` with its end at `end_point` (its line's end, `toward` pointing out of the member) fitted to `tools`:
/// only tools whose exact bounds come within `w` of the end (the member's section diagonal) and that meet the end
/// zone ([`zone`], never deeper than a quarter of the member) take part, each cut only within a zone deep enough to
/// hold its whole crossing, so a tool crossing the member mid-span leaves it whole there (claude_fusion `cope_end`);
/// the piece holding `middle` (a point inside the member's material near its line's middle) is kept, or where fitting
/// took the middle away, the piece reaching farthest from the end ([`fit_piece_end`]); unchanged when no tool reaches
/// the end. The tools stand `gap` off the tubes they are made from (grown by it); nothing is kept past those tubes'
/// own far side. `by_place`: of two pieces equally far from the end the same one is kept whichever way the member
/// runs (`Feature::equal_piece_by_place`, #44401).
pub fn fit_end(
    member: &Traced,
    end_point: Vec3,
    toward: Vec3,
    middle: Vec3,
    tools: &[&Traced],
    (gap, by_place): (f64, bool),
    id: &str,
) -> Result<Traced> {
    fitted(member, (end_point, toward, middle), tools, gap, id, (false, false, by_place))?.ok_or_else(|| gone(id))
}

/// [`fit_end`] to tubes of the member's own frame that share its point, at a corner or a crossing: it ends at each of
/// them, however far its profile is offset from its line, so a piece sticking out past one goes (as a butt cuts it) and
/// is not taken for what lies past a crossing (#41021). The piece kept is the one reaching farthest from the end, not
/// the one holding `middle`: a tube offset past the middle leaves that one on the end's side. `None` when nothing is
/// left.
pub fn fit_corner_end(
    member: &Traced,
    end_point: Vec3,
    toward: Vec3,
    middle: Vec3,
    tools: &[&Traced],
    (gap, by_place): (f64, bool),
    id: &str,
) -> Result<Option<Traced>> {
    fitted(member, (end_point, toward, middle), tools, gap, id, (true, true, by_place))
}

/// [`fit_end`] for a piece of a line cut where tubes cross (#4003 stage 3, ruling C4): the piece kept is the one
/// reaching farthest from the end (its centre of mass farthest along the member, away from the end), so a short
/// piece past a crossing keeps what lies past the face of the tube it crosses, though its middle lies inside that
/// tube; `None` when nothing of it is left (it lies wholly inside the tubes it is fitted to).
pub fn fit_piece_end(
    member: &Traced,
    end_point: Vec3,
    toward: Vec3,
    middle: Vec3,
    tools: &[&Traced],
    (gap, by_place): (f64, bool),
    id: &str,
) -> Result<Option<Traced>> {
    fitted(member, (end_point, toward, middle), tools, gap, id, (true, false, by_place))
}

pub fn gone(id: &str) -> DocError {
    DocError::Invalid(format!("the member on line `{id}` was cut away completely"))
}

/// [`fit_end`], keeping the farthest piece (`far`, [`fit_piece_end`]) or the one holding `middle`, else the farthest;
/// `None` when nothing is kept. `corner`: it ends at every tool ([`fit_corner_end`]).
fn fitted(
    member: &Traced,
    (end_point, toward, middle): (Vec3, Vec3, Vec3),
    tools: &[&Traced],
    gap: f64,
    id: &str,
    (far, corner, by_place): (bool, bool, bool),
) -> Result<Option<Traced>> {
    let toward = toward.normalized().ok_or_else(|| DocError::Invalid(format!("the member on line `{id}` has no direction")))?;
    let w = diagonal(&member.body, end_point, toward, middle);
    // The zone runs `w` past the member's own end: an end built past its line's end (an open section fitted at an
    // angle) is cut over the whole crossing it reaches, and every tool that far off is looked at.
    let end = Plane::from_normal(end_point, toward).ok_or_else(|| DocError::Invalid(format!("the member on line `{id}` has no end plane")))?;
    // Its box's reach is enough here (never less than its own): a zone run on too far only meets tools that cut
    // nothing of the member, and those are passed over.
    let out = w + if EXACT_REACH.with(std::cell::Cell::get) {
        kernel::reach_past(&member.body, end_point, toward)?
    } else {
        kernel::box_levels(&member.body, &end)?[1].max(0.0)
    };
    let half = end_point.dist(middle);
    // The tools that reach the end zone, each with how deep its crossing may run: the section plus the tool's
    // own size.
    let mut reach = Vec::new();
    for &tool in tools {
        let b = tool.body.exact_bounds()?;
        // A tool reaches this end when its box comes within `out` of it. One farther off crosses the member
        // somewhere else (where the crossings cut it), not at this end, though it may lie inside the deeper zone
        // its crossing is cut over. Fails closed on a non-finite distance.
        let off = end_point.dist(end_point.max(b.min).min(b.max));
        let size = b.max - b.min;
        let depth = w + size.x.min(size.y).min(size.z);
        if corner && off.is_finite() {
            reach.push((tool, depth + off));
            continue;
        }
        if !(off <= out) {
            continue;
        }
        let _span = solidcraft_profile::span("doc", "fit_gate");
        let gate = zone(end_point, toward, (w, out), depth.min(half / 2.0))?;
        if kernel::boolean(&tool.body, &gate, BoolOp::Intersect)?.is_none() {
            continue;
        }
        // One that comes near the end without reaching past it may cross the member short of its end, leaving a
        // piece between it and the end: a crossing too, which keeps that piece.
        let past = zone(end_point, toward, (w, out), 0.0)?;
        if kernel::boolean(&tool.body, &past, BoolOp::Intersect)?.is_none() && crosses_short(&member.body, &tool.body, &end, middle)? {
            continue;
        }
        reach.push((tool, depth));
    }
    if reach.is_empty() {
        return Ok(Some(member.clone()));
    }
    // A tool that reaches the end is cut over its whole crossing, an oblique brace's included, and nowhere else.
    // Its faces are named for the zone, apart from the member's own `face:<k>`, where it leaves one on the member.
    let clip = zone(end_point, toward, (w, out), 2.0 * reach.iter().map(|r| r.1).fold(0.0, f64::max))?;
    let roles = (0..clip.face_count()).map(|k| vec![format!("fit_zone:{k}")]).collect();
    let clip = Traced::made(clip, Some(roles));
    let mut fitted: Option<Traced> = None;
    // The tools that cut the member, each with its part in the zone.
    let mut cutting: Vec<(&Traced, kernel::Body)> = Vec::new();
    // Each tool's part in the zone, all at once: they don't depend on each other.
    // ponytail: every tool is clipped, even one wholly inside the zone; skip those if the boolean shows.
    let parts = kernel::map_on_threads(&reach, PART_THREADS, |&(tool, _)| {
        let _span = solidcraft_profile::span("doc", "fit_part");
        kernel::boolean(&tool.body, &clip.body, BoolOp::Intersect)
    });
    for (&(tool, _), part) in reach.iter().zip(parts) {
        let _span = solidcraft_profile::span("doc", "fit_cut");
        let Some(part) = part.ok_or_else(|| DocError::Invalid(format!("fitting the member on line `{id}` failed")))?? else { continue };
        let traced = Traced::step(part.clone(), &[tool, &clip]);
        let from = fitted.as_ref().unwrap_or(member);
        let Some(cut) = kernel::boolean(&from.body, &traced.body, BoolOp::Cut)? else { return Ok(None) };
        // Only a tool that cuts the member is one it ends at (one beside it may lie in the zone too).
        if !cut.same_shape(&from.body) {
            cutting.push((tool, part));
        }
        fitted = Some(Traced::step(cut, &[from, &traced]));
    }
    let Some(fitted) = fitted else { return Ok(Some(member.clone())) };
    // Nothing is kept past the far side of the tools it ends at (those whose part reaches back to its end, else the
    // nearest past it): a member deeper than a tube it ends at (a 120 mm tube on a 100 mm beam) isn't cut through by
    // it, and is notched over it rather than run on past it, through what lies beyond: it ends at their outer faces.
    // Whether a part reaches back to the member's end: some of it lies at or behind the end plane.
    let back = end.flipped(false);
    let mut at_end: Vec<&(&Traced, kernel::Body)> = Vec::with_capacity(cutting.len());
    for c in &cutting {
        if kernel::reaches_past_plane(&c.1, &back, -1e-6)? {
            at_end.push(c);
        }
    }
    if at_end.is_empty() {
        let mut nearest: Option<(f64, &(&Traced, kernel::Body))> = None;
        for c in &cutting {
            let level = kernel::levels_along(&c.1, &end)?[0];
            if nearest.is_none_or(|(l, _)| level < l) {
                nearest = Some((level, c));
            }
        }
        at_end.extend(nearest.map(|n| n.1));
    }
    let mut sides = Vec::new();
    for &(tool, ref part) in at_end.iter().copied() {
        let others: Vec<&kernel::Body> = at_end.iter().filter(|c| !std::ptr::eq(c.0, tool)).map(|c| &c.1).collect();
        let faces = far_faces(&tool.body, part, &others, toward, gap)?;
        if faces.is_empty() {
            // The tools stand `gap` off the tubes: the tube's own far side is `gap` nearer.
            let hi = kernel::levels_along(part, &end)?[1];
            sides.extend(Plane::from_normal(end_point + toward * (hi - gap), toward));
        } else {
            sides.extend(faces);
        }
    }
    // The piece kept is chosen first, then cut at the sides: what lay past the tools in pieces of its own is gone
    // already, and nothing is cut where it lies flush with a side.
    let Some(mut kept) = chosen(fitted, (end_point, toward, middle), (far, by_place), &reach)? else { return Ok(None) };
    let mut split = false;
    {
        let _span = solidcraft_profile::span("doc", "far_side_cut");
        // One boolean for all the sides, none where its box lies behind them: what reaches past is cut off. A cut the
        // kernel can't make is tried a hair further out, then passed over.
        // ponytail: sides passed over leave what reaches past them; report it if one shows.
        // Only the sides something of it lies past (by more than a micron): a side it lies flush with would leave
        // edges barely apart, which later booleans can't imprint.
        let mut past = Vec::with_capacity(sides.len());
        for side in sides {
            if kernel::reaches_past_plane(&kept.body, &side, 1e-3)? {
                past.push(side);
            }
        }
        let sides = past;
        let further: Vec<Plane> = sides.iter().map(|side| side.offset(1e-4)).collect();
        if sides.is_empty() {
        } else if let Ok((part, region)) = kernel::behind_planes(&kept.body, &sides).or_else(|_| kernel::behind_planes(&kept.body, &further)) {
            let Some(part) = part else { return Ok(None) };
            if let Some(region) = region {
                split = part.lumps()?.len() > 1;
                kept = Traced::step(part, &[&kept, &numbered_tool(region)]);
            }
        }
    }
    if split {
        return chosen(kept, (end_point, toward, middle), (far, by_place), &reach);
    }
    Ok(Some(kept))
}

/// The piece of `fitted` (a member fitted at its end at `end_point`, `toward` out of it, with `reach` its tools) that
/// is kept: the one holding `middle`, else (or with `far`, [`fit_piece_end`]) the one reaching farthest from the end,
/// dropped when it lies wholly inside the tools. `by_place`: of pieces reaching equally far, the one lying highest,
/// then farthest along +Y, then +X, whichever of them holds `middle` (#44401); without it, rounding tells them apart.
fn chosen(
    fitted: Traced,
    (end_point, toward, middle): (Vec3, Vec3, Vec3),
    (far, by_place): (bool, bool),
    reach: &[(&Traced, f64)],
) -> Result<Option<Traced>> {
    let lumps = fitted.body.lumps()?;
    let lineages = Lineage::lumps(&fitted.body, fitted.lineage.as_ref(), &lumps);
    let mut pieces: Vec<Traced> = lumps.into_iter().zip(lineages).map(|(body, lineage)| Traced { body, lineage, recipe: None }).collect();
    if !far {
        let mut holding = None;
        for (k, piece) in pieces.iter().enumerate() {
            if piece.body.classify_point(middle)? != PointClass::Outside {
                holding = Some(k);
                break;
            }
        }
        if let Some(k) = holding {
            let k = if by_place { highest_equal(&pieces, k, end_point, toward)? } else { k };
            return Ok(pieces.into_iter().nth(k));
        }
    }
    let far_piece = if pieces.len() == 1 {
        pieces.pop()
    } else {
        let end = Plane::from_normal(end_point, toward).ok_or_else(|| DocError::Invalid("a member's end has no direction".into()))?;
        let mut best: Option<(f64, usize)> = None;
        for (k, piece) in pieces.iter().enumerate() {
            let along = -end.height(kernel::measure_mass(&piece.body)?.centroid);
            if best.is_none_or(|(most, _)| along > most) {
                best = Some((along, k));
            }
        }
        match best {
            Some((_, k)) => {
                let k = if by_place { highest_equal(&pieces, k, end_point, toward)? } else { k };
                pieces.into_iter().nth(k)
            }
            None => None,
        }
    };
    if far {
        return Ok(far_piece);
    }
    let Some(piece) = far_piece else { return Ok(None) };
    // Fitting took the middle away, which lies inside the tools: the piece reaching farthest from the end is kept
    // when it comes out of them, and dropped when it lies wholly inside them (ruling C4).
    // ponytail: a coplanar cut's sliver counts as sticking out and keeps the piece; measure what is left if one shows.
    let mut rest = Some(piece.body.clone());
    for &(tool, _) in reach {
        let Some(b) = rest else { break };
        rest = kernel::boolean(&b, &tool.body, BoolOp::Cut)?;
    }
    Ok(rest.map(|_| piece))
}

/// Of `pieces`, the one kept in the place of piece `k`: of those as large as it and as far from the end at
/// `end_point` (`toward` out of the member), the one whose centre of mass lies highest, then farthest along +Y, then
/// +X. All within a micron, far above what rounding makes of two equal pieces.
fn highest_equal(pieces: &[Traced], k: usize, end_point: Vec3, toward: Vec3) -> Result<usize> {
    const NEAR: f64 = 1e-3;
    if pieces.len() < 2 {
        return Ok(k);
    }
    let end = Plane::from_normal(end_point, toward).ok_or_else(|| DocError::Invalid("a member's end has no direction".into()))?;
    let masses = pieces.iter().map(|p| kernel::measure_mass(&p.body)).collect::<std::result::Result<Vec<_>, _>>()?;
    let Some(of) = masses.get(k) else { return Ok(k) };
    let mut best = (k, of.centroid);
    for (other, mass) in masses.iter().enumerate() {
        let as_far = (end.height(mass.centroid) - end.height(of.centroid)).abs() <= NEAR;
        if !as_far || (mass.volume - of.volume).abs() > 1e-6 * of.volume.abs() {
            continue;
        }
        let (c, b) = (mass.centroid, best.1);
        let higher = [(c.z, b.z), (c.y, b.y), (c.x, b.x)].into_iter().find(|(c, b)| (c - b).abs() > NEAR).is_some_and(|(c, b)| c > b);
        if higher {
            best = (other, c);
        }
    }
    Ok(best.0)
}

thread_local! {
    /// Whether [`fitted`] measures how far the member reaches past its end exactly ([`with_exact_reach`]).
    static EXACT_REACH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `f` with fitting measuring how far each member reaches past its end exactly, where it otherwise takes its box's
/// reach (never less, and far cheaper: the zone a tool is clipped to only runs on further, where it cuts nothing).
/// For a fit that failed: the kernel's booleans can fail on one zone and not on the other.
pub(crate) fn with_exact_reach<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            EXACT_REACH.with(|c| c.set(self.0));
        }
    }
    let _reset = Reset(EXACT_REACH.with(|c| c.replace(true)));
    f()
}

/// The most threads one end's tools are clipped to its zone on at once.
const PART_THREADS: usize = 4;

/// The outer faces of `tool` (grown by `gap`) that a member running into it along unit `toward` must not pass: its
/// flat faces facing within 60° of `toward` that its part at the member's end (`part`) lies wholly behind, and none of
/// `others` (the other tools' parts the member ends at) reaches past, each `gap` back to the tube's own face, its
/// normal out of the tube. None for a tube with no such face (a round tube across the member).
fn far_faces(tool: &kernel::Body, part: &kernel::Body, others: &[&kernel::Body], toward: Vec3, gap: f64) -> Result<Vec<Plane>> {
    let mut faces = Vec::new();
    for k in 0..tool.face_count() {
        let Some(face) = tool.planar_face(k) else { continue };
        if !cad_geom::vector::directions_aligned(face.normal().into(), toward.into(), 0.5, false) || kernel::reaches_past_plane(part, &face, 1e-6)? {
            continue;
        }
        let mut past = false;
        for o in others {
            if kernel::reaches_past_plane(o, &face, 1e-6)? {
                past = true;
                break;
            }
        }
        if !past {
            faces.extend(Plane::from_normal(face.origin - face.normal() * gap, face.normal()));
        }
    }
    Ok(faces)
}

/// Whether `tool` cuts `member` short of its end (`end`, its normal out of the member): a piece of what is left,
/// without `middle`, reaches back from the end towards it, past where the tool meets the member. A piece within that
/// span (in a channel's open side or a closed tube's bore, the end on the tool's far face) is no crossing.
fn crosses_short(member: &kernel::Body, tool: &kernel::Body, end: &Plane, middle: Vec3) -> Result<bool> {
    let _span = solidcraft_profile::span("doc", "crosses_short");
    let Some(cut) = kernel::boolean(member, tool, BoolOp::Cut)? else { return Ok(false) };
    // The span along the member of where the tool meets it, worked out once a piece needs it. A piece before the end
    // that lies within that span lies inside the tool's outline: in an open section's open side (a channel whose web
    // faces the member, its flanges reaching the end) or in a closed tube's bore (the end on its far face). The end
    // then lies in the tool, which it is fitted to; the tool crosses the member short of its end only where a piece
    // lies past where they meet.
    let mut met: Option<[f64; 2]> = None;
    for lump in cut.lumps()? {
        if lump.classify_point(middle)? != PointClass::Outside {
            continue;
        }
        let Some(before) = kernel::half_space_part(&lump, end, false)? else { continue };
        let [tool_lo, tool_hi] = match met {
            Some(span) => span,
            None => {
                let span = match kernel::boolean(member, tool, BoolOp::Intersect)? {
                    Some(meeting) => kernel::levels_along(&meeting, end)?,
                    None => [f64::INFINITY, f64::NEG_INFINITY],
                };
                *met.insert(span)
            }
        };
        let [lo, hi] = kernel::levels_along(&before, end)?;
        // Within the frame's tolerance of the span is within it: an end a hair past the far side (a line drawn to it
        // that lands a fraction of a micron off) is fitted as the end flush with it is, not cut off as a crossing.
        let tol = crate::frame_corners::CORNER_TOL;
        if lo < tool_lo - tol || hi > tool_hi + tol {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The end zone: a box `w` out from the member's line each way, from `out` past `end` (its line's end; `out` is `w`
/// past as far as the member is built past it) back `depth` into the member, `toward` pointing out of it.
fn zone(end: Vec3, toward: Vec3, (w, out): (f64, f64), depth: f64) -> Result<kernel::Body> {
    let u = toward.any_perp();
    // x × y = u × (-toward × u) = -toward: the box runs back into the member.
    let plane = Plane::new(end + toward * out, u, (-toward).cross(u)).ok_or_else(|| DocError::Invalid("a tube end has no zone".into()))?;
    let square = [Vec2::new(-w, -w), Vec2::new(w, -w), Vec2::new(w, w), Vec2::new(-w, w)];
    let mut bodies = kernel::extrude(&plane, &[Region2 { outer: Loop2::polygon(&square), holes: Vec::new() }], 0.0, depth + out)?;
    match (bodies.pop(), bodies.is_empty()) {
        (Some(body), true) => Ok(body),
        _ => Err(DocError::Invalid("a tube end's zone is not one solid".into())),
    }
}

/// The member's section diagonal at its end: twice its farthest vertex from the line through `end` along unit
/// `toward`, of the vertices nearer the end than `middle` is (all of them when none is).
fn diagonal(body: &kernel::Body, end: Vec3, toward: Vec3, middle: Vec3) -> f64 {
    let half = end.dist(middle);
    let points: Vec<Vec3> = (0..body.vertex_count()).filter_map(|v| body.vertex_point(v)).collect();
    let off = |p: &Vec3| {
        let d = *p - end;
        (d - toward * d.dot(toward)).len()
    };
    let near = points.iter().filter(|p| p.dist(end) < half).map(off).fold(f64::NEG_INFINITY, f64::max);
    2.0 * if near.is_finite() { near } else { points.iter().map(off).fold(0.0, f64::max) }
}

#[cfg(test)]
#[path = "frame_multi_trim_tests.rs"]
mod tests;
