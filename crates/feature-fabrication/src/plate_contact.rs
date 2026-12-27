//! Plate contact: where one plate's edge meets another plate's face square, the plate faces of the
//! plate whose edge it is, and that plate's thickness.
//!
//! Upstream: no counterpart. This is the shared job under Tab and Slot (and any joint built from
//! two plates meeting square, such as finger joints): every function here is plain float maths on
//! planes the caller has read from exact faces; the records and the kernel questions are asked by
//! the router.
//!
//! Words: the *tab plate* `T` meets the *slot plate* `S` on `P`, a plane of one of `S`'s outward
//! planar faces with outward unit normal `n`. A plane is held as [`Plane`]: `normal · x = offset`
//! with `normal` the face's outward unit normal.
//!
//! | Rust                   | Upstream |
//! |------------------------|----------|
//! | [`SQUARE_SLACK`]       | none     |
//! | [`Plane`]              | none     |
//! | [`Bearing`], [`bearing`] | none   |
//! | [`touch_offset`]       | none     |
//! | [`PlateFaces`], [`plate_faces`] | none |
//! | [`Contact`], [`contact`] | none   |
//! | [`Defect`], [`stretches`] | none  |
//! | [`passes_through`]     | none     |
//! | [`PairSkip`], [`PairJoint`], [`pair`] | none |
//! | [`with_swap`]          | none     |
//! | [`pair_at`]            | none     |
//! | [`corner_overlap`]     | none     |

use crate::{Refused, Result};
use cad_geom::det;
use cad_geom::det::DetMath;
use cad_values::Plane as SketchPlane;
use solidcraft_kernel::affine::{LoopPlacement, loop_holds, loop_placement, region_extent_along, segment_crossings};
use solidcraft_kernel::{Body, KernelError, extrude, faces_closest, planar_faces_on, plane_section_regions, regions_overlap};
use solidcraft_math::SliceSort as _;
use solidcraft_math::prelude::*;
use solidcraft_math::{Loop2, Region2, Seg2, Vec2, Vec3};
use std::collections::BTreeMap;

/// Two plane normals within this angle (radians) of each other are parallel; a normal within it
/// of square to another is square. Picked well under any angle a person draws on purpose and well
/// over the angle an exact planar face's normal carries after a STEP round trip.
pub const SQUARE_SLACK: f64 = 1.0e-6;

const OP: &str = "plate_contact";

/// An oriented plane: the points `x` with `normal · x = offset`, `normal` a unit vector pointing
/// out of the material of the face it was read from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    /// Outward unit normal.
    pub normal: Vec3,
    /// Signed distance of the plane from the origin along `normal`.
    pub offset: f64,
}

impl Plane {
    /// The plane through `point` with outward normal `normal` (unitized here).
    ///
    /// # Errors
    ///
    /// invalid input for a non-finite point or a normal that cannot be unitized.
    pub fn through(point: Vec3, normal: Vec3) -> Result<Self> {
        if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
            return Err(invalid("a plane's point is not finite"));
        }
        let normal = finite_unit(normal)?;
        Ok(Self { normal, offset: normal.dot(point) })
    }

    /// The plane through `origin` spanned by the in-plane axes `x` and `y`, its normal `x × y`
    /// (unitized): a planar face's frame, whose axes are ordered so the normal points out of
    /// its material.
    ///
    /// # Errors
    ///
    /// Those of [`Plane::through`]: a non-finite origin, or axes that are parallel or not finite.
    pub fn spanned(origin: Vec3, x: Vec3, y: Vec3) -> Result<Self> {
        Self::through(origin, x.cross(y))
    }
}

/// How one plane's normal stands to another's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bearing {
    /// The normals point the same way, within [`SQUARE_SLACK`].
    Same,
    /// The normals point opposite ways, within [`SQUARE_SLACK`].
    Opposite,
    /// The normals are square, within [`SQUARE_SLACK`].
    Square,
    /// Anything else; the angle between the normals in degrees, in `(0, 180)`.
    Oblique(f64),
}

/// `planes` in order, each one plane once: a plane with the same normal as one already taken
/// (dot product above 1 - 1e-9) and an offset within `tol` of it is that plane and is left out.
pub fn distinct_planes(planes: impl IntoIterator<Item = Plane>, tol: f64) -> Vec<Plane> {
    let mut out: Vec<Plane> = Vec::new();
    for p in planes {
        let same = |q: &Plane| q.normal.dot(p.normal) > 1.0 - 1e-9 && (q.offset - p.offset).abs() <= tol;
        if !out.iter().any(same) {
            out.push(p);
        }
    }
    out
}

/// How `b` stands to `a`. Both must be unit vectors (as in a [`Plane`]).
///
/// # Errors
///
/// invalid input for a non-finite or non-unit vector.
pub fn bearing(a: Vec3, b: Vec3) -> Result<Bearing> {
    check_unit(a)?;
    check_unit(b)?;
    // The angle from the cross product's length and the dot's sign: exact near 0 and 180°,
    // where `acos` of the dot loses half the digits.
    let sin = a.cross(b).length();
    let cos = a.dot(b);
    let angle = sin.det_atan2(cos);
    let slack = SQUARE_SLACK;
    if angle <= slack {
        Ok(Bearing::Same)
    } else if std::f64::consts::PI - angle <= slack {
        Ok(Bearing::Opposite)
    } else if (angle - std::f64::consts::FRAC_PI_2).abs() <= slack {
        Ok(Bearing::Square)
    } else {
        Ok(Bearing::Oblique(angle.to_degrees()))
    }
}

/// The touch test of one of `T`'s planar faces against `P`: when `face` faces `−n` (its normal
/// opposite `P`'s) and lies within `tol` of `P`, above or below it, its signed level `δ` along
/// `n` measured from `P` (`|δ| ≤ tol`); else `None`.
///
/// A planar face is the plane it lies in, so "every boundary point within `tol`" is the plane's
/// level once the normals are opposite within [`SQUARE_SLACK`]; the caller keeps the slack's
/// lever arm (the face's size times [`SQUARE_SLACK`]) under `tol` by refusing faces whose normal
/// strays further.
///
/// # Errors
///
/// invalid input for a non-finite or negative `tol`, or a plane whose normal is not
/// a unit vector.
pub fn touch_offset(face: Plane, p: Plane, tol: f64) -> Result<Option<f64>> {
    check_tol(tol)?;
    check_plane(face)?;
    check_plane(p)?;
    if bearing(p.normal, face.normal)? != Bearing::Opposite {
        return Ok(None);
    }
    // `face`: `(−n) · x = d_f`, so its level along `n` is `−d_f`.
    let delta = -face.offset - p.offset;
    Ok((delta.abs() <= tol).then_some(delta))
}

/// The two plate faces of `T` at a contact and its thickness between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateFaces {
    /// The face whose outward normal is `−m`.
    pub a: Plane,
    /// The face whose outward normal is `m`; `m` runs from `a` to `b` across the plate.
    pub b: Plane,
    /// `t_T`: `b`'s level along `m` less `a`'s.
    pub thickness: f64,
}

/// Why [`plate_faces`] found no plate faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoPlateFaces {
    /// No two candidate faces are opposite, square to `n`, and bound the strip across.
    NoPair,
    /// Two or more pairs share the least thickness (a square post): which way is across is
    /// not defined.
    NotAPlate,
}

/// `T`'s plate faces at `P` (normal `n`): among `candidates` (the planar faces the caller found
/// beside the contact), the pairs that are square to `n`, opposite each other, whose levels
/// along `m` are the strip's extent along `m` within `tol` (`strip_extent(m)` gives that extent as
/// `(lo, hi)`), and whose thickness is not more than the strip's width across them (its extent
/// along `n × m`) plus `tol`; the narrowest pair wins, and a tie within `tol` is
/// [`NoPlateFaces::NotAPlate`].
///
/// The width rule is what makes the pair the plate's thickness and not its length. Bounding the
/// strip is checked along `m` only, so with `T` notched under one face the strip no longer
/// reaches that face, the thin pair drops out, and the length pair (whose faces still bound the
/// strip at its ends) would be left to read as a plate as thick as `T` is long. A plate's
/// thickness is never more than how wide its strip is across it, so the length pair fails the
/// width rule and there is no pair: the contact is skipped rather than given a wrong tab. One
/// rule on the other in-plane direction is enough (a second check along `m` against both
/// directions would ask the same question twice); a square post still passes it both ways and
/// stays a tie.
///
/// # Errors
///
/// invalid input for a non-finite or negative `tol`, a non-unit normal, or an
/// extent that is not finite and ordered; and whatever `strip_extent` returns.
pub fn plate_faces(
    candidates: &[Plane],
    n: Vec3,
    tol: f64,
    strip_extent: impl Fn(Vec3) -> Result<(f64, f64)>,
) -> Result<core::result::Result<PlateFaces, NoPlateFaces>> {
    check_tol(tol)?;
    check_unit(n)?;
    for f in candidates {
        check_plane(*f)?;
    }
    let mut best: Option<PlateFaces> = None;
    let mut tied = false;
    // Every normal is a validated finite unit vector, so `bearing` cannot fail below. Opposite
    // normals sum to within `SQUARE_SLACK` of zero, far inside one grid cell: the grid only
    // pre-filters, `bearing` still decides.
    let mut grid: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
    for (j, c) in candidates.iter().enumerate() {
        grid.entry(normal_cell(c.normal)).or_default().push(j);
    }
    for (i, a) in candidates.iter().enumerate() {
        if bearing(n, a.normal)? != Bearing::Square {
            continue;
        }
        let [cx, cy, cz] = normal_cell(-a.normal);
        let mut near: Vec<usize> = Vec::new();
        for key in (-1..=1).flat_map(|x| (-1..=1).flat_map(move |y| (-1..=1).map(move |z| [cx + x, cy + y, cz + z]))) {
            near.extend(grid.get(&key).into_iter().flatten().copied().filter(|&j| j > i));
        }
        near.sort_erased();
        for b in near.into_iter().map(|j| &candidates[j]) {
            #[cfg(test)]
            PAIR_TESTS.with(|c| c.set(c.get() + 1));
            if bearing(a.normal, b.normal)? != Bearing::Opposite {
                continue;
            }
            // Outward normals opposite: the material lies between the two planes when the sum
            // of their offsets (the second's level along its normal less the first's) is
            // positive. `m` is chosen by the normals alone, so the answer does not depend on the
            // order of `candidates`.
            let (lo_face, hi_face) = if leads(b.normal) { (*a, *b) } else { (*b, *a) };
            let m = hi_face.normal;
            let lo = -lo_face.offset;
            let hi = hi_face.offset;
            let thickness = hi - lo;
            if thickness <= tol {
                continue;
            }
            let (s_lo, s_hi) = strip_extent(m)?;
            if !(s_lo.is_finite() && s_hi.is_finite() && s_lo <= s_hi) {
                return Err(invalid("the strip's extent is not finite and ordered"));
            }
            if (s_lo - lo).abs() > tol || (s_hi - hi).abs() > tol {
                continue;
            }
            let (w_lo, w_hi) = strip_extent(n.cross(m))?;
            if !(w_lo.is_finite() && w_hi.is_finite() && w_lo <= w_hi) {
                return Err(invalid("the strip's extent is not finite and ordered"));
            }
            if thickness > w_hi - w_lo + tol {
                continue;
            }
            let pair = PlateFaces { a: lo_face, b: hi_face, thickness };
            match best {
                Some(cur) if (cur.thickness - thickness).abs() <= tol => tied = true,
                Some(cur) if cur.thickness < thickness => {}
                _ => {
                    best = Some(pair);
                    tied = false;
                }
            }
        }
    }
    Ok(match best {
        None => Err(NoPlateFaces::NoPair),
        Some(_) if tied => Err(NoPlateFaces::NotAPlate),
        Some(p) => Ok(p),
    })
}

/// The grid cell of a unit normal, cells 1e-4 wide: a component difference under `SQUARE_SLACK`
/// moves a normal at most one cell.
fn normal_cell(v: Vec3) -> [i64; 3] {
    [v.x, v.y, v.z].map(|c| (c * 1.0e4).floor() as i64)
}

#[cfg(test)]
thread_local! {
    /// Pairs `plate_faces` tested with `bearing` (test counter).
    static PAIR_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "plate_contact_grid_tests.rs"]
mod grid_tests;

/// How far the strip `Σ` reaches along `m`, `Σ` being a region placed on `frame` (P's plane):
/// `(lo, hi)`, the levels `m · X` of its outer loop's lowest and highest points. This is the
/// `strip_extent` that [`plate_faces`] asks for: `m` lies in P's plane (square to `n`), so
/// `m · (O + u·x_axis + v·y_axis) = m · O + u·(m · x_axis) + v·(m · y_axis)`: the region's 2D
/// extent along `(m · x_axis, m · y_axis)`, shifted by `m · O`.
///
/// # Errors
///
/// `m` not finite and unit, not in the frame's plane (its in-plane part's length further than
/// [`SQUARE_SLACK`] from 1), or a region whose extent cannot be found within `eps`.
pub fn strip_extent(sigma: &Region2, frame: &SketchPlane, m: Vec3, eps: f64) -> Result<(f64, f64)> {
    check_unit(m)?;
    let d = Vec2::new(m.dot(frame.x), m.dot(frame.y));
    let off = (d.length() - 1.0).abs();
    if off.is_nan() || off > SQUARE_SLACK {
        return Err(invalid("the direction does not lie in the strip's plane"));
    }
    let d = d.unitized().ok_or_else(|| invalid("the direction does not lie in the strip's plane"))?;
    let (lo, hi) = region_extent_along(sigma, d, eps).ok_or_else(|| invalid("the strip's extent could not be found"))?;
    let base = m.dot(frame.origin);
    Ok((base + lo, base + hi))
}

/// How `T` meets a candidate plane `P` of `S`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Contact {
    /// A planar face of `T` facing `−n` lies within `tol` of `P` over an area of `S`'s face:
    /// `δ` its signed level along `n` from `P` (`|δ| ≤ tol`). The strip is that face's part.
    Touch {
        /// The face's level along `n`, measured from `P`.
        delta: f64,
    },
    /// No touch, but `T`'s material crosses `P` by more than `tol` over an area of `S`'s face.
    /// The strip is `T`'s section there.
    Overlap,
    /// Neither, with the bodies within `tol` of each other: `T` meets `S` but not on a flat end.
    EndNotFlat,
    /// Neither, with the bodies further apart than `tol`: the distance between them.
    NoContact {
        /// Their exact distance.
        distance: f64,
    },
}

/// The contact of `T` with `P` (design 5.3), from what the caller read: whether `T`'s faces on
/// `P` cover an area of `S`'s face (`on_has_area`), the touch level of such a face
/// ([`touch_offset`]), whether `T`'s section by `P` covers an area of it (`across_has_area`),
/// and, only when neither holds, the bodies' distance (`distance`, asked for then and only then).
///
/// # Errors
///
/// invalid input for a non-finite or negative `tol` or distance, or a touch level
/// outside `±tol`; and whatever `distance` returns.
pub fn contact(on_has_area: bool, touch: Option<f64>, across_has_area: bool, tol: f64, distance: impl FnOnce() -> Result<f64>) -> Result<Contact> {
    check_tol(tol)?;
    if let Some(delta) = touch {
        if delta.is_nan() || delta.abs() > tol {
            return Err(invalid("a touch level lies outside the tolerance"));
        }
        if on_has_area {
            return Ok(Contact::Touch { delta });
        }
    }
    if across_has_area {
        return Ok(Contact::Overlap);
    }
    let distance = distance()?;
    if !(distance.is_finite() && distance >= 0.0) {
        return Err(invalid("the bodies' distance is not finite and non-negative"));
    }
    Ok(if distance <= tol { Contact::EndNotFlat } else { Contact::NoContact { distance } })
}

/// One defect of `Band − Σ` (design 5.5): its extent along the strip (`u`) and its width across
/// the strip (along `w`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Defect {
    /// Its least and greatest `u`.
    pub along: (f64, f64),
    /// Its extent along `w`.
    pub across: f64,
}

/// The stretches of a strip (design 5.5, v2's sliver rule): `band`, `Σ`'s extent along `u`, less
/// the `u`-extent of every defect wider across the strip than `tol`; the closed intervals left
/// that are longer than `tol`, in increasing `u`.
///
/// # Errors
///
/// invalid input for a non-finite or negative `tol`, or a band or defect whose
/// numbers are not finite and ordered.
pub fn stretches(band: (f64, f64), defects: &[Defect], tol: f64) -> Result<Vec<(f64, f64)>> {
    check_tol(tol)?;
    let ordered = |(a, b): (f64, f64)| a.is_finite() && b.is_finite() && a <= b;
    if !ordered(band) {
        return Err(invalid("the strip's extent is not finite and ordered"));
    }
    let mut cuts = Vec::new();
    for d in defects {
        if !(ordered(d.along) && d.across.is_finite() && d.across >= 0.0) {
            return Err(invalid("a defect's extent is not finite and ordered"));
        }
        if d.across > tol {
            cuts.push(d.along);
        }
    }
    cuts.sort_by_erased(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut from = band.0;
    for (a, b) in cuts {
        let to = a.min(band.1);
        if to - from > tol {
            out.push((from, to));
        }
        from = from.max(b);
    }
    if band.1 - from > tol {
        out.push((from, band.1));
    }
    Ok(out)
}

/// The band and defects of a strip Σ (design 5.5) for [`stretches`], in Σ's 2D frame with the
/// strip running along the unit `d`: the band `Σ`'s extent along `d` (`u`), and one [`Defect`]
/// per hole of Σ and per run of Σ's outer loop off the band's boundary (a notch, a chamfered
/// end), each with its extent along `u` and across (along `d` turned a quarter left). A segment
/// lies on the boundary when its whole extent across that side (its extent along `u` or across,
/// read as [`region_extent_along`] reads it) is
/// within `tol` of the side, so a curve that only touches the side at its ends and middle is a
/// defect; a run's extent is its segments' extents (exact for lines and arcs, within `tol` for
/// curves).
///
/// # Errors
///
/// invalid input for a `tol` not positive and finite, a `d` not unit, or a Σ
/// whose extent cannot be found.
pub fn strip_defects(sigma: &Region2, d: Vec2, tol: f64) -> Result<((f64, f64), Vec<Defect>)> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    if !(d.x.is_finite() && d.y.is_finite() && ((d.x * d.x + d.y * d.y).sqrt() - 1.0).abs() <= 1e-9) {
        return Err(invalid("the strip's direction is not unit"));
    }
    let w = Vec2::new(-d.y, d.x);
    let extent = |r: &Region2, v: Vec2| region_extent_along(r, v, tol).ok_or_else(|| invalid("the strip's extent could not be found"));
    let band = extent(sigma, d)?;
    let across = extent(sigma, w)?;
    let mut out = Vec::new();
    for h in &sigma.holes {
        let r = Region2 { outer: h.clone(), holes: Vec::new() };
        let (a, b) = extent(&r, w)?;
        out.push(Defect { along: extent(&r, d)?, across: b - a });
    }
    // Each segment's whole extent along `u` and across (not samples of it): a curve whose ends
    // and middle lie on a side but which reaches into the strip between them is off the side.
    let reach = |s: &Seg2| {
        let r = Region2 { outer: Loop2 { segs: vec![*s] }, holes: Vec::new() };
        Ok::<_, Refused>((extent(&r, d)?, extent(&r, w)?))
    };
    let segs = &sigma.outer.segs;
    let reaches = segs.iter().map(reach).collect::<Result<Vec<_>>>()?;
    let near = |(lo, hi): (f64, f64), to: f64| (lo - to).abs() <= tol && (hi - to).abs() <= tol;
    let on_side = |&(u, v): &((f64, f64), (f64, f64))| near(u, band.0) || near(u, band.1) || near(v, across.0) || near(v, across.1);
    let off: Vec<bool> = reaches.iter().map(|r| !on_side(r)).collect();
    let n = segs.len();
    // Start the walk just after a segment on the boundary, so no run wraps around.
    if let Some(first) = off.iter().position(|o| !o) {
        let mut run: Option<((f64, f64), (f64, f64))> = None;
        for (&(u, v), &is_off) in reaches.iter().zip(&off).cycle().skip(first + 1).take(n) {
            if is_off {
                let ((ul, uh), (vl, vh)) = run.unwrap_or((u, v));
                run = Some(((ul.min(u.0), uh.max(u.1)), (vl.min(v.0), vh.max(v.1))));
            } else if let Some((along, (vl, vh))) = run.take() {
                out.push(Defect { along, across: vh - vl });
            }
        }
    }
    Ok((band, out))
}

/// The `on` half of T's footprint on P (design v2 5.3): the regions, in `frame` (P's plane, its
/// normal `n` = x × y), of T's planar faces that lie in P and face `−n`. A face lies in P when
/// every vertex of it is within `tol` of P; it faces `−n` when its outward normal is within
/// [`SQUARE_SLACK`] of `−n`. Faces on other surfaces, facing elsewhere or at another level are
/// left out; T itself is not changed.
///
/// # Errors
///
/// Invalid input for a `tol` that is not positive and finite; those of the face reads.
pub fn footprint_on(t: &Body, frame: &SketchPlane, tol: f64) -> Result<Vec<Region2>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    let n = frame.normal();
    let facing_down = -SQUARE_SLACK.det_cos();
    Ok(planar_faces_on(t, frame, tol).map_err(kernel)?.into_iter().filter(|f| f.outward.dot(n) <= facing_down).flat_map(|f| f.regions).collect())
}

/// The `across` half of design v2 5.3: T's section by P (the frame's plane), as regions of the
/// frame.
///
/// # Errors
///
/// Invalid input for `tol` not positive and finite; those of the section.
pub fn footprint_across(t: &Body, frame: &SketchPlane, tol: f64) -> Result<Vec<Region2>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    plane_section_regions(t, frame, tol).map_err(kernel)
}

/// Whether T runs through S (design v2 5.3 [m22], skip `passes_through`): some far face of S, a
/// planar face facing `−n` below P (the frame's plane, normal `n`), shares area with T's section
/// just past that face's plane (by `tol`, so a T flush with the face is accepted;
/// [`footprint_across`]). Pure 2D: the face is read as regions of the frame moved down to its
/// level and compared with [`regions_overlap`] (`eps = tol`); no boolean runs and neither plate
/// is changed. A face only touching the section along an edge or at a corner is not passed
/// through.
///
/// # Errors
///
/// Invalid input for `tol` not positive and finite; unsupported for a section and face whose
/// overlap is not decided; those of the reads and the section.
pub fn passes_through(s: &Body, t: &Body, frame: &SketchPlane, tol: f64) -> Result<bool> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    let n = frame.normal();
    let facing_down = -SQUARE_SLACK.det_cos();
    let far: Vec<(usize, f64)> = read_faces(s, frame)?
        .into_iter()
        .filter(|f| f.plane.is_some_and(|q| q.normal.dot(n) <= facing_down) && f.start_low.is_finite() && f.start_low < -tol)
        .map(|f| (f.face, f.start_low))
        .collect();
    for (face, level) in far {
        let at = raised(frame, n, level);
        // T's section just past the far face (by `tol`): a T flush with the face (its end in
        // the face's plane) has none there and is accepted (design v2 5.3).
        let past = raised(frame, n, level - tol);
        let section = footprint_across(t, &past, tol)?;
        if section.is_empty() {
            continue;
        }
        let read: Vec<Region2> =
            planar_faces_on(s, &at, tol).map_err(kernel)?.into_iter().filter(|f| f.face == face).flat_map(|f| f.regions).collect();
        for a in &section {
            for b in &read {
                match regions_overlap(a, b, tol) {
                    Some(true) => return Ok(true),
                    Some(false) => {}
                    None => return Err(Refused::unsupported(OP, "whether the tab plate runs through a far face is not decided")),
                }
            }
        }
    }
    Ok(false)
}

/// Why a pair of plates (T, S) at P gives no joint, as far as [`pair`] and [`with_swap`] decide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PairSkip {
    /// T meets P neither touching nor overlapping (`end_not_flat`, `no_contact`).
    Contact(Contact),
    /// T has no plate faces at the contact ([`plate_faces`]).
    NoPlateFaces(NoPlateFaces),
    /// T is not at 90° to P: the angle between `n` and a side face of T, in degrees; `None` when
    /// T lies face to face on S.
    NotSquare(Option<f64>),
    /// The reverse pair (S as tab plate, T as slot plate) is a plate joint [m10].
    Swapped,
    /// T overlaps S and runs out through a far face of S ([`passes_through`], design v2 5.3
    /// [m22]).
    PassesThrough,
    /// T meets S in several planes and no face pick (`near`) chooses one (design v2 4.2, 5.3).
    SeveralContacts,
    /// T and S overlap edge to edge at a corner ([`corner_overlap`], #24937): each ends inside
    /// the other's thickness, so a slot would open S's edge. That corner is a finger joint's.
    CornerOverlap,
}

impl PairSkip {
    /// The skip's reason id of design v2 11.3 (pair level): `no_contact`, `end_not_flat`,
    /// `not_a_plate`, `not_square`, `swapped`, `passes_through`, `several_contacts` or
    /// `corner_overlap`. A touch or
    /// an overlap, which [`pair`] never gives as a skip, reads `not_a_plate`.
    #[must_use]
    pub const fn reason_id(&self) -> &'static str {
        match self {
            Self::Contact(Contact::NoContact { .. }) => "no_contact",
            Self::Contact(Contact::EndNotFlat) => "end_not_flat",
            Self::Contact(Contact::Touch { .. } | Contact::Overlap) | Self::NoPlateFaces(_) => "not_a_plate",
            Self::NotSquare(_) => "not_square",
            Self::Swapped => "swapped",
            Self::PassesThrough => "passes_through",
            Self::SeveralContacts => "several_contacts",
            Self::CornerOverlap => "corner_overlap",
        }
    }
}

/// A plate joint of T on P: how T meets P and T's plate faces there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairJoint {
    /// The contact, [`Contact::Touch`] or [`Contact::Overlap`].
    pub contact: Contact,
    /// T's plate faces and thickness.
    pub faces: PlateFaces,
}

/// The pair-level decision of design v2 5.3 and 5.4 for T on P (normal `n`): the contact first
/// (only a touch or an overlap goes on), then T's plate faces among `candidates` (its planar
/// faces beside the contact, [`plate_faces`] with `strip_extent`). When no pair qualifies, a
/// candidate at an angle to `n` other than square names T's tilt (`not_square`, the angle
/// [`bearing`] gives). A pair whose thickness is not less than `rise` (T's extent along `n` from
/// P) less `tol` is T lying face to face on S: `not_square` with no angle, never a plate as thick
/// as T is wide.
///
/// # Errors
///
/// Those of [`plate_faces`] and [`bearing`]; invalid input for a `rise` that is
/// not finite.
pub fn pair(
    contact: Contact,
    candidates: &[Plane],
    n: Vec3,
    rise: f64,
    tol: f64,
    strip_extent: impl Fn(Vec3) -> Result<(f64, f64)>,
) -> Result<core::result::Result<PairJoint, PairSkip>> {
    check_tol(tol)?;
    if !rise.is_finite() {
        return Err(invalid("the tab plate's rise is not finite"));
    }
    if !matches!(contact, Contact::Touch { .. } | Contact::Overlap) {
        return Ok(Err(PairSkip::Contact(contact)));
    }
    match plate_faces(candidates, n, tol, strip_extent)? {
        Ok(faces) if faces.thickness >= rise - tol => Ok(Err(PairSkip::NotSquare(None))),
        Ok(faces) => Ok(Ok(PairJoint { contact, faces })),
        Err(NoPlateFaces::NoPair) => {
            for f in candidates {
                if let Bearing::Oblique(deg) = bearing(n, f.normal)? {
                    return Ok(Err(PairSkip::NotSquare(Some(deg))));
                }
            }
            Ok(Err(PairSkip::NoPlateFaces(NoPlateFaces::NoPair)))
        }
        Err(why) => Ok(Err(PairSkip::NoPlateFaces(why))),
    }
}

/// Swapped [m10]: `forward` is the pair (T, S); when it is skipped for want of T's plate faces or
/// because T lies face to face on S, `reverse` (S as tab plate, T as slot plate) is tried, and a
/// joint there makes the skip [`PairSkip::Swapped`]; otherwise the first reason stands. Any
/// other outcome of `forward` is returned as it is and `reverse` is not asked.
///
/// # Errors
///
/// Those of `forward` and `reverse`.
pub fn with_swap<J>(
    forward: impl FnOnce() -> Result<core::result::Result<J, PairSkip>>,
    reverse: impl FnOnce() -> Result<core::result::Result<J, PairSkip>>,
) -> Result<core::result::Result<J, PairSkip>> {
    match forward()? {
        Err(skip @ (PairSkip::NoPlateFaces(_) | PairSkip::NotSquare(None))) => Ok(Err(match reverse()? {
            Ok(_) => PairSkip::Swapped,
            Err(_) => skip,
        })),
        other => Ok(other),
    }
}

/// One face as [`pair_at`] reads it over a frame: its outward plane when it is planar, the
/// greatest height of its vertices, and the least height of its edges' start vertices.
#[derive(Clone, Copy, Debug)]
struct FaceRead {
    face: usize,
    plane: Option<Plane>,
    high: f64,
    start_low: f64,
}

/// Every face of `b` read over `frame` ([`FaceRead`]) from the body's topology and vertex points
/// ([`Body::topology`], [`Body::vertex_point`]); nothing is changed and no region is built.
fn read_faces(b: &Body, frame: &SketchPlane) -> Result<Vec<FaceRead>> {
    let topology = b.topology();
    let mut out = Vec::with_capacity(topology.face_count());
    for index in 0..topology.face_count() {
        let (mut high, mut start_low, mut at) = (f64::NEG_INFINITY, f64::INFINITY, None);
        for edges in topology.face_edge_loops(index).unwrap_or_default() {
            for (edge, _) in edges {
                let Some(vertices) = topology.edge_vertices(edge as usize) else {
                    continue;
                };
                for (end, v) in vertices.iter().enumerate() {
                    let Some(q) = b.vertex_point(*v as usize) else {
                        continue;
                    };
                    let h = frame.height(q);
                    high = high.max(h);
                    if end == 0 {
                        start_low = start_low.min(h);
                    }
                    at.get_or_insert(q);
                }
            }
        }
        let plane = match (b.planar_face(index), at) {
            (Some(pf), Some(at)) => Some(Plane::through(at, pf.x.cross(pf.y))?),
            _ => None,
        };
        out.push(FaceRead { face: index, plane, high, start_low });
    }
    Ok(out)
}

/// The frame of `p`: its origin the foot of the perpendicular from the world origin, its x axis
/// the world axis least along `n` made square to `n`, its y axis `n × x` (so `x × y = n`).
fn frame_of(p: Plane) -> Result<SketchPlane> {
    let n = p.normal;
    let (ax, ay, az) = (n.x.abs(), n.y.abs(), n.z.abs());
    let e = if ax <= ay && ax <= az {
        Vec3::X
    } else if ay <= az {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let x = finite_unit(e - n * e.dot(n))?;
    let y = n.cross(x);
    Ok(SketchPlane { origin: n * p.offset, x, y })
}

/// `frame` moved `level` along `n`.
fn raised(frame: &SketchPlane, n: Vec3, level: f64) -> SketchPlane {
    SketchPlane { origin: frame.origin + n * level, x: frame.x, y: frame.y }
}

/// The router's error `e` as this module's.
fn kernel(e: KernelError) -> Refused {
    Refused::from_kernel(OP, e)
}

/// The regions of the planar faces of `s` in `frame` that face `n` (cosine at least `up`).
fn face_regions_in(s: &Body, n: Vec3, frame: &SketchPlane, tol: f64) -> Result<Vec<Region2>> {
    let up = SQUARE_SLACK.det_cos();
    Ok(planar_faces_on(s, frame, tol).map_err(kernel)?.into_iter().filter(|f| f.outward.dot(n) >= up).flat_map(|f| f.regions).collect())
}

/// S's faces in `p` (design 7.4's face region): the regions, in the frame of `p` ([`pair_at`]'s
/// `(u, w)` plane: x the world axis least along `n` made square to `n`, y `n × x`), of S's planar
/// faces facing `n` with every vertex within `tol` of `p`, holes included. Empty when S has no
/// face there. S is not changed.
///
/// # Errors
///
/// Invalid input for `tol` not positive and finite or a bad plane; those of the face reads.
pub fn slot_face(s: &Body, p: Plane, tol: f64) -> Result<Vec<Region2>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    check_plane(p)?;
    let frame = frame_of(p)?;
    face_regions_in(s, p.normal, &frame, tol)
}

/// The strip Σ of the pair (T, S) at `p` (design 5.5's input), as [`pair_at`] chooses it: the
/// first region of T's footprint on `p` ([`footprint_on`]) sharing an area with S's faces in `p`
/// ([`slot_face`]), or, when that is no touch over an area of S's face, the first such region of
/// T's section by `p` ([`footprint_across`]). In the frame of `p` ([`slot_face`]'s `(u, w)`
/// plane). `None` when T meets no area of S's face there. Neither body is changed.
///
/// # Errors
///
/// Invalid input for `tol` not positive and finite or a bad plane; unsupported for an overlap not
/// decided; those of the reads and the section.
pub fn strip(t: &Body, s: &Body, p: Plane, tol: f64) -> Result<Option<Region2>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    check_plane(p)?;
    let frame = frame_of(p)?;
    let t_faces = read_faces(t, &frame)?;
    let touch = first_touch(&t_faces, p, tol)?;
    Ok(sigma_of(t, s, p, &frame, touch, tol)?.0)
}

/// The direction the strip of a joint runs in, in the frame of `p` ([`slot_face`]'s `(u, w)`
/// plane), for [`strip_defects`]: the plate face `a`'s outward normal projected into that frame
/// and turned a quarter left, so the strip runs along the plate, square to its thickness. A
/// unit vector.
///
/// # Errors
///
/// Invalid input for a bad `p`, or an `a` whose normal has no part in `p`'s plane (a face
/// parallel to `p` is no plate face of a joint at `p`).
pub fn strip_direction(p: Plane, a: Plane) -> Result<Vec2> {
    check_plane(p)?;
    let frame = frame_of(p)?;
    let m = a.normal;
    let (mu, mw) = (m.dot(frame.x), m.dot(frame.y));
    let len = mu.det_hypot(mw);
    if !(len.is_finite() && len > SQUARE_SLACK.det_sin()) {
        return Err(invalid("the plate face's normal has no part in p's plane"));
    }
    Ok(Vec2::new(-mw / len, mu / len))
}

/// The strip's width: `Σ`'s extent across its run `d`, along `w`, a quarter turn left of `d` (as
/// [`strip_defects`] reads it); for a tab plate standing on `p` these are the levels of its faces
/// A and B the slots span.
///
/// # Errors
///
/// Invalid input for a `tol` not positive and finite, a `d` that is not a finite unit vector, or
/// a strip whose extent cannot be found.
pub fn strip_across(sigma: &Region2, d: Vec2, tol: f64) -> Result<(f64, f64)> {
    check_tol(tol)?;
    if !(d.x.is_finite() && d.y.is_finite() && (d.x.det_hypot(d.y) - 1.0).abs() <= 1e-9) {
        return Err(invalid("the strip's direction is not unit"));
    }
    region_extent_along(sigma, Vec2::new(-d.y, d.x), tol).ok_or_else(|| invalid("the strip's extent could not be found"))
}

/// S's thickness under `p` (design 6.1's `t_S`): how far below `p` the nearest of S's planar
/// faces facing away from `n` lies (its highest vertex's depth). `None` when S has no such face
/// below `p`. S is not changed.
///
/// # Errors
///
/// Invalid input for `tol` not positive and finite or a bad plane; those of the face reads.
pub fn slot_thickness(s: &Body, p: Plane, tol: f64) -> Result<Option<f64>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    check_plane(p)?;
    let frame = frame_of(p)?;
    let down = -SQUARE_SLACK.det_cos();
    Ok(read_faces(s, &frame)?
        .into_iter()
        .filter(|f| f.plane.is_some_and(|q| q.normal.dot(p.normal) <= down) && f.high < -tol)
        .map(|f| -f.high)
        .min_by(f64::total_cmp))
}

/// S's far side under one slot (design 5.6): the thickness `t_S,k` there, or why the tab is
/// skipped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FarSide {
    /// The nearest far face not `Outside` the slot holds it: `t_S,k`, its depth below P.
    Thickness(f64),
    /// `uneven_far_side`: that face's outline or one of its holes crosses the slot (S steps, or a
    /// pocket edge runs under the slot).
    Uneven,
    /// `no_far_side`: no far face of S lies under the slot.
    Missing,
}

/// Design 5.6 for one slot: S's planar faces facing away from `p`'s normal below `p`, nearest
/// first, against `outline` (the slot's footprint in `p`'s frame, [`slot_face`]'s `(u, w)`
/// plane); the first whose region is not `Outside` the outline decides ([`FarSide`]). S is not
/// changed.
///
/// # Errors
///
/// Invalid input for `tol` not positive and finite, a bad plane or loops the placement cannot
/// decide; those of the face reads.
pub fn slot_thickness_under(s: &Body, p: Plane, outline: &Loop2, tol: f64) -> Result<FarSide> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    check_plane(p)?;
    let frame = frame_of(p)?;
    let down = -SQUARE_SLACK.det_cos();
    let mut far: Vec<_> =
        read_faces(s, &frame)?.into_iter().filter(|f| f.plane.is_some_and(|q| q.normal.dot(p.normal) <= down) && f.high < -tol).collect();
    far.sort_by_erased(|a, b| b.high.total_cmp(&a.high));
    let undecided = || invalid("the slot's place over S's far face cannot be decided");
    for f in far {
        let at = raised(&frame, p.normal, f.high);
        let regions = planar_faces_on(s, &at, tol).map_err(kernel)?.into_iter().find(|g| g.face == f.face).map(|g| g.regions).unwrap_or_default();
        'region: for region in &regions {
            // A face proven away from the slot is passed before the placement, which a trim
            // it cannot decide (a cubic) would refuse.
            if boxes_apart(outline, &region.outer, tol) {
                continue;
            }
            match loop_placement(outline, &region.outer, tol).ok_or_else(undecided)? {
                LoopPlacement::Outside => continue,
                LoopPlacement::Inside => {}
                _ => return Ok(FarSide::Uneven),
            }
            for hole in &region.holes {
                if boxes_apart(outline, hole, tol) {
                    continue;
                }
                match loop_placement(outline, hole, tol).ok_or_else(undecided)? {
                    LoopPlacement::Outside => {}
                    LoopPlacement::Inside => continue 'region,
                    _ => return Ok(FarSide::Uneven),
                }
                let probe = hole.segs.first().ok_or_else(undecided)?.start();
                if loop_holds(outline, probe).ok_or_else(undecided)? {
                    return Ok(FarSide::Uneven);
                }
            }
            return Ok(FarSide::Thickness(-f.high));
        }
    }
    Ok(FarSide::Missing)
}

/// Whether the bounding boxes of loops `a` and `b` are more than `tol` apart along x or y, which
/// proves the loops disjoint whatever their curves. `false` when an extent cannot be read.
fn boxes_apart(a: &Loop2, b: &Loop2, tol: f64) -> bool {
    let region = |l: &Loop2| Region2 { outer: l.clone(), holes: Vec::new() };
    let (a, b) = (region(a), region(b));
    [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)].into_iter().any(|d| match (region_extent_along(&a, d, tol), region_extent_along(&b, d, tol)) {
        (Some((alo, ahi)), Some((blo, bhi))) => ahi + tol < blo || bhi + tol < alo,
        _ => false,
    })
}

/// The one body of an extrusion of one region.
fn one_body(bodies: Vec<Body>) -> Result<Body> {
    let [body] = <[Body; 1]>::try_from(bodies).map_err(|_| invalid("the extrusion is not one body"))?;
    Ok(body)
}

/// Slot `k`'s prism (design 7.2): its outline in `p`'s frame ([`slot_face`]'s `(u, w)` plane)
/// extruded along `n` from `−t_S − over` to `+over`, `over` the overshoot past S's two faces.
///
/// # Errors
///
/// Invalid input for a bad plane, a `t_s` not finite and positive or an `over` not finite and
/// non-negative; those of the extrusion.
pub fn slot_prism(p: Plane, outline: &Region2, t_s: f64, over: f64) -> Result<Body> {
    check_plane(p)?;
    if !(t_s.is_finite() && t_s > 0.0 && over.is_finite() && over >= 0.0) {
        return Err(invalid("the slot plate's thickness must be positive and the overshoot non-negative"));
    }
    let frame = frame_of(p)?;
    one_body(extrude(&frame, std::slice::from_ref(outline), -t_s - over, over).map_err(kernel)?)
}

/// Tab `k`'s prism (design 7.1): its outline in T's `(u, z)` plane (`u` along the strip's run
/// `d` in `p`'s frame, `z` along `n`, from `p`'s frame origin) extruded across the plate from
/// `w_A` to `w_B` (`faces`, the levels along `w`, a quarter turn left of `d`).
///
/// # Errors
///
/// Invalid input for a bad plane, a `d` that is not a finite unit vector, or faces that are not
/// finite and ordered; those of the extrusion.
pub fn tab_prism(p: Plane, d: Vec2, outline: &Region2, faces: (f64, f64)) -> Result<Body> {
    check_plane(p)?;
    if !(d.x.is_finite() && d.y.is_finite() && (d.x.det_hypot(d.y) - 1.0).abs() <= 1e-9) {
        return Err(invalid("the strip's direction is not unit"));
    }
    let (wa, wb) = faces;
    if !(wa.is_finite() && wb.is_finite() && wa < wb) {
        return Err(invalid("the tab plate's faces must be finite and ordered"));
    }
    let pf = frame_of(p)?;
    let u = pf.x * d.x + pf.y * d.y;
    // The frame (u, n) has normal u × n = −w, so w ∈ [w_A, w_B] is the level span [−w_B, −w_A].
    let frame = SketchPlane { origin: pf.origin, x: u, y: p.normal };
    one_body(extrude(&frame, std::slice::from_ref(outline), -wb, -wa).map_err(kernel)?)
}

/// The touch level of T's first planar face within `tol` of `p` ([`touch_offset`]).
fn first_touch(t_faces: &[FaceRead], p: Plane, tol: f64) -> Result<Option<f64>> {
    for q in t_faces.iter().filter_map(|f| f.plane) {
        if let Some(delta) = touch_offset(q, p, tol)? {
            return Ok(Some(delta));
        }
    }
    Ok(None)
}

/// Σ as [`pair_at`] chooses it, with whether it came from T's faces on `p` (`on_has_area`) or
/// from T's section by `p` (`across_has_area`); `frame` is `p`'s, already checked.
fn sigma_of(t: &Body, s: &Body, p: Plane, frame: &SketchPlane, touch: Option<f64>, tol: f64) -> Result<(Option<Region2>, bool, bool)> {
    let s_regions = face_regions_in(s, p.normal, frame, tol)?;
    let on_s = |a: &Region2| -> Result<bool> {
        for b in &s_regions {
            match regions_overlap(a, b, tol) {
                Some(true) => return Ok(true),
                Some(false) => {}
                None => return Err(Refused::unsupported(OP, "whether the tab plate meets the slot plate's face is not decided")),
            }
        }
        Ok(false)
    };
    let mut sigma = None;
    for r in footprint_on(t, frame, tol)? {
        if on_s(&r)? {
            sigma = Some(r);
            break;
        }
    }
    let on_has_area = sigma.is_some();
    let mut across_has_area = false;
    if !(on_has_area && touch.is_some()) {
        for r in footprint_across(t, frame, tol)? {
            if on_s(&r)? {
                sigma = Some(r);
                across_has_area = true;
                break;
            }
        }
    }
    Ok((sigma, on_has_area, across_has_area))
}

/// The distance between the plates' exact faces: 0 where they meet or cross.
pub(crate) fn plates_distance(t: &Body, s: &Body) -> Result<f64> {
    let (a, b): (Vec<usize>, Vec<usize>) = ((0..t.face_count()).collect(), (0..s.face_count()).collect());
    let nearest = faces_closest(t, &a, s, &b).map_err(kernel)?;
    nearest.map(|n| n.distance).ok_or_else(|| Refused::unsupported(OP, "the plates' distance is not decided"))
}

/// The pair (T, S) at `p` read from the two bodies and decided by [`pair`] (design v2 5.3, 5.4):
/// S's faces in `p` facing `n` (every vertex within `tol` of it), T's footprint on `p`
/// ([`footprint_on`]) and the touch level of T's first planar face facing `−n` within `tol`
/// ([`touch_offset`]); T's section by `p` ([`footprint_across`]) only when that is no touch over
/// an area of S's face; the bodies' exact distance only when neither holds. The
/// strip Σ is the first footprint region sharing an area with S's faces (its extent stands for
/// the strip's: no boolean runs); the candidates are T's planar faces; the rise is the greatest
/// height of T's vertices over `p`. An overlap whose T runs out through a far face of S
/// ([`passes_through`]) is skipped `passes_through` before the plate faces are read. Neither
/// body is changed.
///
/// # Errors
///
/// Invalid input for `tol` not positive and finite or a bad plane; unsupported for an overlap or a
/// distance not decided; those of the reads, the section and [`pair`].
pub fn pair_at(t: &Body, s: &Body, p: Plane, tol: f64) -> Result<core::result::Result<PairJoint, PairSkip>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    check_plane(p)?;
    let n = p.normal;
    let frame = frame_of(p)?;
    let t_faces = read_faces(t, &frame)?;
    let touch = first_touch(&t_faces, p, tol)?;
    let (sigma, on_has_area, across_has_area) = sigma_of(t, s, p, &frame, touch, tol)?;
    let how = contact(on_has_area, touch, across_has_area, tol, || plates_distance(t, s))?;
    if how == Contact::Overlap && passes_through(s, t, &frame, tol)? {
        return Ok(Err(PairSkip::PassesThrough));
    }
    let candidates: Vec<Plane> = t_faces.iter().filter_map(|f| f.plane).collect();
    let rise = t_faces.iter().map(|f| f.high).fold(f64::NEG_INFINITY, f64::max);
    pair(how, &candidates, n, rise, tol, |m| match &sigma {
        Some(r) => strip_extent(r, &frame, m, tol),
        None => Err(invalid("there is no strip")),
    })
}

/// The gap between two exact axis-aligned boxes, each least corner then greatest, when it is
/// more than `tol` (design v2 5.2 quick reject, [m18]): such a pair is `no_contact` before any
/// plate reading. `None` when the boxes are within `tol` of each other.
#[must_use]
pub fn boxes_gap(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3]), tol: f64) -> Option<f64> {
    let gap = a.0.iter().zip(&a.1).zip(b.0.iter().zip(&b.1)).map(|((al, ah), (bl, bh))| (bl - ah).max(al - bh).max(0.0)).fold(0.0_f64, det::hypot);
    (gap > tol).then_some(gap)
}

/// Whether two plates' exact boxes (`t` the tab plate's, `s` the slot plate's, each least corner
/// then greatest) overlap edge to edge at a corner (#24937): they share a volume (more than `tol`
/// along every axis), and along one axis the overlap is all of T while S ends in it and runs on
/// past its other side, and along another axis the overlap is all of S while T ends in it and
/// runs on past its other side. Each plate's end then lies inside the other's thickness, as two
/// walls meet at a box's corner, and a slot would open S's edge. A plate through the middle of
/// the other (S runs on past both sides), a butt or a plate beside the other (no shared volume)
/// is not such a corner.
#[must_use]
pub fn corner_overlap(t: ([f64; 3], [f64; 3]), s: ([f64; 3], [f64; 3]), tol: f64) -> bool {
    let lo = [0, 1, 2].map(|i| t.0[i].max(s.0[i]));
    let hi = [0, 1, 2].map(|i| t.1[i].min(s.1[i]));
    if (0..3).any(|i| hi[i] - lo[i] <= tol) {
        return false;
    }
    // Along axis `i` the overlap is all of `a`, and `b` ends at one side of it and runs on past
    // the other.
    let spans_and_ends = |a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3]), i: usize| {
        let all_of_a = (a.0[i] - lo[i]).abs() <= tol && (a.1[i] - hi[i]).abs() <= tol;
        let b_ends_low = (b.0[i] - lo[i]).abs() <= tol && b.1[i] > hi[i] + tol;
        let b_ends_high = (b.1[i] - hi[i]).abs() <= tol && b.0[i] < lo[i] - tol;
        all_of_a && (b_ends_low || b_ends_high)
    };
    (0..3).any(|i| spans_and_ends(t, s, i) && (0..3).any(|j| j != i && spans_and_ends(s, t, j)))
}

/// Which of several contacts a face pick `near` chooses (design v2 4.2): `distances` are each
/// contact's distance to `near` ([`contact_distance`]). One contact is taken as it is; of
/// several, the nearest when it is nearer than every other by more than `tol`; else `None`
/// (`several_contacts`). `None` too for no contacts.
#[must_use]
pub fn choose_contact(distances: &[f64], tol: f64) -> Option<usize> {
    match distances {
        [] => None,
        [_] => Some(0),
        _ => {
            let (i, best) = distances.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
            let clear = distances.iter().enumerate().all(|(j, &d)| j == i || d - best > tol);
            clear.then_some(i)
        }
    }
}

/// The distance from `q` to segment `seg` of a region's loop: exact for lines and arcs; other
/// segments are measured at their ends.
fn seg_distance(seg: &Seg2, q: Vec2) -> f64 {
    let d = |a: Vec2| (a.x - q.x).det_hypot(a.y - q.y);
    match *seg {
        Seg2::Line { a, b } => {
            let (ex, ey) = (b.x - a.x, b.y - a.y);
            let l2 = ex * ex + ey * ey;
            let s = if l2 > 0.0 { (((q.x - a.x) * ex + (q.y - a.y) * ey) / l2).clamp(0.0, 1.0) } else { 0.0 };
            (a.x + s * ex - q.x).det_hypot(a.y + s * ey - q.y)
        }
        Seg2::Arc { center, radius, start, sweep } => {
            let at = |t: f64| Vec2::new(center.x + radius * t.det_cos(), center.y + radius * t.det_sin());
            let ang = (q.y - center.y).det_atan2(q.x - center.x);
            let rel = if sweep >= 0.0 { (ang - start).rem_euclid(core::f64::consts::TAU) } else { (start - ang).rem_euclid(core::f64::consts::TAU) };
            if rel <= sweep.abs() { (d(center) - radius).abs() } else { d(at(start)).min(d(at(start + sweep))) }
        }
        Seg2::Cubic { p0, p3, .. } => d(p0).min(d(p3)),
        Seg2::Conic { a, b, .. } => d(a).min(d(b)),
        Seg2::Bezier { n, p } => p
            .iter()
            .take(usize::from(n) + 1)
            .enumerate()
            .filter(|&(i, _)| i == 0 || i == usize::from(n))
            .map(|(_, &a)| d(a))
            .fold(f64::INFINITY, f64::min),
    }
}

/// The distance from `near` to T's contact with S on `p` (design v2 4.2): from the point to the
/// strip Σ ([`strip`]) clipped to S's face ([`slot_face`]) in its plane, the height over `p` and
/// the distance within it (0 inside Σ ∩ S's face, else to its nearest boundary) taken together.
/// `None` when T meets no area of S's face on `p`.
/// Neither body is changed.
///
/// # Errors
///
/// Those of [`strip`]; invalid input for a `near` that is not finite.
pub fn contact_distance(t: &Body, s: &Body, p: Plane, near: Vec3, tol: f64) -> Result<Option<f64>> {
    if !(near.x.is_finite() && near.y.is_finite() && near.z.is_finite()) {
        return Err(invalid("the face pick is not finite"));
    }
    let Some(sigma) = strip(t, s, p, tol)? else {
        return Ok(None);
    };
    let f = frame_of(p)?;
    let v = Vec3::new(near.x - f.origin.x, near.y - f.origin.y, near.z - f.origin.z);
    let q = Vec2::new(v.dot(f.x), v.dot(f.y));
    let height = v.dot(p.normal);
    let faces = face_regions_in(s, p.normal, &f, tol)?;
    let within = faces.iter().map(|r| clipped_distance(&sigma, r, q)).fold(f64::INFINITY, f64::min);
    Ok(within.is_finite().then(|| height.det_hypot(within)))
}

/// Whether `q` lies in the closed region `r` (its boundary counts as in).
fn closed_holds(r: &Region2, q: Vec2) -> bool {
    loop_holds(&r.outer, q) != Some(false) && r.holes.iter().all(|h| loop_holds(h, q) != Some(true))
}

/// The distance from `q` to `a ∩ b`: 0 inside both, else to the nearest piece of either's
/// boundary lying in the other. Lines and arcs are split where they cross the lines or circles
/// carrying the other's lines and arcs, and only the pieces whose middle lies in the other are
/// measured; other segments are kept whole when an end lies in the other. Infinite when they
/// share nothing.
fn clipped_distance(a: &Region2, b: &Region2, q: Vec2) -> f64 {
    if closed_holds(a, q) && closed_holds(b, q) {
        return 0.0;
    }
    let pieces = |x: &Region2, y: &Region2| {
        let mut best = f64::INFINITY;
        for g in x.loops().flat_map(|l| l.segs.iter()) {
            if !matches!(g, Seg2::Line { .. } | Seg2::Arc { .. }) {
                let (s0, s1) = (g.start(), g.end());
                if closed_holds(y, s0) || closed_holds(y, s1) {
                    best = best.min(seg_distance(g, q));
                }
                continue;
            }
            let mut ts = vec![0.0, 1.0];
            for h in y.loops().flat_map(|l| l.segs.iter()) {
                ts.extend(seg_crossings(g, h).into_iter().filter_map(|c| param_on(g, c)).filter(|t| (0.0..=1.0).contains(t)));
            }
            solidcraft_math::sort_f64(&mut ts);
            for (&t0, &t1) in ts.iter().zip(ts.iter().skip(1)) {
                if t1 > t0 && closed_holds(y, g.point_at(0.5 * (t0 + t1))) {
                    best = best.min(seg_distance(&sub_seg(g, t0, t1), q));
                }
            }
        }
        best
    };
    pieces(a, b).min(pieces(b, a))
}

/// The parameter of `c` on the line or arc `g` (as [`Seg2::point_at`] reads it): its projection
/// on a line, its angle from the start over the sweep on an arc. `None` for a degenerate line or
/// arc, or another segment.
///
fn param_on(g: &Seg2, c: Vec2) -> Option<f64> {
    match *g {
        Seg2::Line { a, b } => {
            let (ex, ey) = (b.x - a.x, b.y - a.y);
            let l2 = ex * ex + ey * ey;
            (l2 > 0.0).then(|| ((c.x - a.x) * ex + (c.y - a.y) * ey) / l2)
        }
        Seg2::Arc { center, start, sweep, .. } => {
            let ang = (c.y - center.y).det_atan2(c.x - center.x);
            let rel = if sweep >= 0.0 { (ang - start).rem_euclid(core::f64::consts::TAU) } else { (start - ang).rem_euclid(core::f64::consts::TAU) };
            (sweep != 0.0).then(|| rel / sweep.abs())
        }
        _ => None,
    }
}

/// The piece of the line or arc `g` from parameter `t0` to `t1` (`g` itself for another segment).
fn sub_seg(g: &Seg2, t0: f64, t1: f64) -> Seg2 {
    match *g {
        Seg2::Line { .. } => Seg2::Line { a: g.point_at(t0), b: g.point_at(t1) },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep * t0, sweep: sweep * (t1 - t0) },
        _ => *g,
    }
}

/// A face bounding the strip Σ across it (along `w`), as [`eased_edge`] reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StripBound {
    /// A planar face: its unit normal and its extent along `n` (how tall it stands over P).
    Plane {
        /// The face's unit normal.
        normal: Vec3,
        /// Its extent along `n`, mm.
        height: f64,
    },
    /// A cylindrical face: its unit axis.
    Cylinder {
        /// The cylinder's unit axis.
        axis: Vec3,
    },
    /// A face on any other surface.
    Other,
}

/// Whether T's edge at S is eased (design v2 5.4, [m11]): a face bounding Σ across the strip is a
/// planar face at an angle to `n` (neither square to it nor parallel, by [`bearing`]) narrower
/// along `n` than `t` by more than `tol` (a chamfer), or a cylindrical face whose axis runs along
/// the strip `along` (a round). The pair is then skipped `eased_edge`, not `not_square`.
///
/// # Errors
///
/// invalid input for a non-unit `n`, `along`, normal or axis, a non-finite
/// height, or `t` or `tol` not positive and finite.
pub fn eased_edge(bounds: &[StripBound], n: Vec3, along: Vec3, t: f64, tol: f64) -> Result<bool> {
    if !(t.is_finite() && t > 0.0 && tol.is_finite() && tol > 0.0) {
        return Err(invalid("thickness and tol must be positive and finite"));
    }
    check_unit(n)?;
    check_unit(along)?;
    let mut eased = false;
    for b in bounds {
        eased |= match *b {
            StripBound::Plane { normal, height } => {
                if !height.is_finite() {
                    return Err(invalid("a bound's height must be finite"));
                }
                matches!(bearing(n, normal)?, Bearing::Oblique(_)) && height < t - tol
            }
            StripBound::Cylinder { axis } => {
                matches!(bearing(along, axis)?, Bearing::Same | Bearing::Opposite)
            }
            StripBound::Other => false,
        };
    }
    Ok(eased)
}

/// Of two opposite unit normals, whether `v` is the one taken as `m`: the first of its components
/// larger in size than [`SQUARE_SLACK`] is positive. A unit vector has a component of at least
/// `1/√3`, so one always qualifies.
fn leads(v: Vec3) -> bool {
    [v.x, v.y, v.z].into_iter().find(|c| c.abs() > SQUARE_SLACK).is_some_and(|c| c > 0.0)
}

fn invalid(reason: &'static str) -> Refused {
    Refused::invalid(OP, reason)
}

/// How far a unit vector's squared length may stray from 1 (a few ulps of the sum of three
/// squares).
const UNIT_SLACK: f64 = 8.0 * f64::EPSILON;

fn check_unit(v: Vec3) -> Result<()> {
    if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
        return Err(invalid("a normal is not finite"));
    }
    if (v.len2() - 1.0).abs() > UNIT_SLACK {
        return Err(invalid("a normal is not a unit vector"));
    }
    Ok(())
}

fn finite_unit(v: Vec3) -> Result<Vec3> {
    if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
        return Err(invalid("a normal is not finite"));
    }
    v.unitized().ok_or_else(|| invalid("a normal has no direction"))
}

fn check_plane(p: Plane) -> Result<()> {
    check_unit(p.normal)?;
    if !p.offset.is_finite() {
        return Err(invalid("a plane's offset is not finite"));
    }
    Ok(())
}

fn check_tol(tol: f64) -> Result<()> {
    if !(tol.is_finite() && tol >= 0.0) {
        return Err(invalid("the tolerance is not finite and non-negative"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;

/// The points where the lines or circles carrying `a` and `b` cross.
fn seg_crossings(a: &Seg2, b: &Seg2) -> Vec<Vec2> {
    segment_crossings(a, b)
}
