//! The bends of a folded part and the faces each one ends on (#24180 W112): a cutout of any shape cuts a
//! bend on one face or on a row of them, whether it was drawn as a relief, edited after, or had its edges
//! broken.

use std::collections::BTreeSet;

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{ALIKE, Arm, Edges, P3, SAME, Side, Skin, TOUCH, arr, away, cross, dot, vadd, vscale, vsub, vunit};

/// Stands for the inside face of a bend that is sharp there: the sheets' insides meet in a line, its axis, with no face between.
const SHARP: u32 = u32::MAX;

/// A round face with a flat sheet tangent to it: one skin of a bend.
struct Sheeted {
    skin: Skin,
    /// Its straight edges along its axis: the way out from the axis to each, and the face beyond it.
    lines: Vec<(P3, usize)>,
    /// Those of them beyond which a flat face goes on tangent to it.
    flats: Vec<(P3, usize)>,
}

/// A part's edges, and which of them lie round each face.
struct Part<'a> {
    body: &'a Body,
    edges: &'a Edges,
    rims: Vec<Vec<usize>>,
}

fn cylinder(body: &Body, face: usize) -> Option<Skin> {
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, face) else { return None };
    Some((u32::try_from(face).ok()?, arr(origin), arr(axis.vec()), radius))
}

/// Whether a round face lies within three faces of one of `faces`: no more than a broken edge, a sheet and
/// its bend. Asked first, for most welds are on parts with none.
pub(super) fn near_round(body: &Body, edges: &Edges, faces: &[usize]) -> bool {
    let mut reached: BTreeSet<u32> = faces.iter().filter_map(|&f| u32::try_from(f).ok()).collect();
    for _ in 0..3 {
        let beside = edges.iter().filter(|(fs, _)| fs.iter().any(|f| reached.contains(f)));
        let more: Vec<u32> = beside.flat_map(|(fs, _)| fs.iter().copied()).collect();
        reached.extend(more);
    }
    reached.into_iter().any(|f| cylinder(body, f as usize).is_some())
}

/// Every bend of `body` where it ends, once for each of its ends.
pub(super) fn all_arms(body: &Body, edges: &Edges) -> Vec<Arm> {
    let round: Vec<Skin> = (0..body.face_count()).filter_map(|f| cylinder(body, f)).collect();
    if round.is_empty() {
        return Vec::new();
    }
    let mut rims: Vec<Vec<usize>> = vec![Vec::new(); body.face_count()];
    for (e, (fs, _)) in edges.iter().enumerate() {
        for &f in fs {
            if let Some(rim) = rims.get_mut(f as usize) {
                rim.push(e);
            }
        }
    }
    let part = Part { body, edges, rims };
    // (a round face with no sheet beside it is a hole's or a pin's)
    let skins: Vec<Sheeted> = round.into_iter().filter_map(|skin| part.sheeted(skin)).collect();
    let pairs = skins.iter().flat_map(|a| skins.iter().filter(move |b| one_bend(&a.skin, &b.skin)).map(move |b| [a, b]));
    let mut arms: Vec<Arm> = pairs.flat_map(|pair| part.arms(pair)).collect();
    for outside in skins.iter().filter(|b| !skins.iter().any(|a| one_bend(&a.skin, &b.skin))) {
        if let Some(inside) = part.sharp_inside(outside) {
            arms.extend(part.arms([&inside, outside]));
        }
    }
    arms
}

/// Whether `a` and `b` are a bend's inside and outside: two cylinders on one axis.
fn one_bend(a: &Skin, b: &Skin) -> bool {
    let (apart, turned) = (away(b.1, a.1, a.2), cross(a.2, b.2));
    b.3 > a.3 + TOUCH && dot(turned, turned) < ALIKE * ALIKE && dot(apart, apart) < SAME * SAME
}

impl Part<'_> {
    /// The edges round `face`.
    fn round(&self, face: usize) -> impl Iterator<Item = &(Vec<u32>, Vec<Vec3>)> {
        self.rims.get(face).into_iter().flatten().filter_map(|&e| self.edges.get(e))
    }

    fn sheeted(&self, skin: Skin) -> Option<Sheeted> {
        let (c, origin, axis, _) = skin;
        let (mut lines, mut flats) = (Vec::new(), Vec::new());
        for (fs, ps) in self.round(c as usize) {
            let [Some(p), Some(q)] = [ps.first(), ps.last()].map(|p| p.copied().map(arr)) else { continue };
            let out = away(p, origin, axis);
            let on_line = |x: &Vec3| {
                let off = vsub(away(arr(*x), origin, axis), out);
                dot(off, off) < SAME * SAME
            };
            let Some(way) = vunit(out).filter(|_| dot(vsub(q, p), axis).abs() > TOUCH && ps.iter().all(on_line)) else { continue };
            for g in fs.iter().filter(|&&g| g != c).map(|&g| g as usize) {
                lines.push((way, g));
                // (its way out is its plane's: a folded part's bends stop a hair off their angle, and read off their edges the bases of two
                // bends lay 1e-10 askew, which the kernel refused to join, SM10 and SM11)
                if let Some(FaceSurface::Plane { normal, .. }) = face_surface(self.body, g) {
                    let normal = arr(normal.vec());
                    let along = dot(normal, way);
                    if along.abs() > 1.0 - ALIKE {
                        flats.push((vscale(normal, along.signum()), g));
                    }
                }
            }
        }
        (!flats.is_empty()).then_some(Sheeted { skin, lines, flats })
    }

    /// The inside of the bend that `outside` is the outside of, where that is sharp (radius 0): the sheets' insides meet in its axis.
    fn sharp_inside(&self, outside: &Sheeted) -> Option<Sheeted> {
        let (_, origin, axis, _) = outside.skin;
        let on_axis = |p: &Vec3| {
            let off = away(arr(*p), origin, axis);
            dot(off, off) < SAME * SAME
        };
        let along = self.edges.iter().filter(|(_, ps)| ps.len() > 1 && ps.iter().all(on_axis));
        let mut flats: Vec<(P3, usize)> = Vec::new();
        for g in along.flat_map(|(fs, _)| fs.iter().map(|&g| g as usize)) {
            let Some(FaceSurface::Plane { normal, .. }) = face_surface(self.body, g) else { continue };
            let way = outside.flats.iter().map(|line| line.0).find(|way| dot(arr(normal.vec()), *way).abs() > 1.0 - ALIKE);
            if let Some(way) = way.filter(|_| flats.iter().all(|line| line.1 != g)) {
                flats.push((way, g));
            }
        }
        (!flats.is_empty()).then(|| Sheeted { skin: (SHARP, origin, axis, 0.0), lines: flats.clone(), flats })
    }

    /// The two sheets the bend between `inside` and `outside` joins. One with no wall on it, a lip, ends at
    /// its last straight edge: its wall is one of no height.
    fn sides(inside: &Sheeted, outside: &Sheeted) -> Option<[Side; 2]> {
        let mut sides: Vec<Side> = Vec::new();
        for &(way, g) in &outside.flats {
            match sides.iter_mut().find(|s| dot(s.out, way) > 1.0 - ALIKE) {
                Some(side) => side.outer.push(g),
                None => sides.push(Side {
                    out: way,
                    outer: vec![g],
                    inner: inside.flats.iter().filter(|(w, _)| dot(*w, way) > 1.0 - ALIKE).map(|(_, g)| *g).collect(),
                }),
            }
        }
        if let [one] = &sides[..] {
            let near = |line: &(P3, usize)| dot(line.0, one.out);
            let last = outside.lines.iter().min_by(|a, b| near(a).total_cmp(&near(b)))?;
            sides.push(Side { out: last.0, outer: Vec::new(), inner: Vec::new() });
        }
        let sides: [Side; 2] = sides.try_into().ok()?;
        // (a hem's two sheets lie on each other: no corner)
        let turned = cross(sides[0].out, sides[1].out);
        (dot(turned, turned) >= SAME * SAME).then_some(sides)
    }

    /// The bend between `inside` and `outside`, once for each of its ends: the faces that cut it, one beside
    /// the other, from the one sheet to the other. A hole in the bend, or a notch that leaves a strip of it, is no end.
    fn arms(&self, [inside, outside]: [&Sheeted; 2]) -> Vec<Arm> {
        let Some(sides) = Self::sides(inside, outside) else { return Vec::new() };
        let (origin, axis, [r, big]) = (outside.skin.1, outside.skin.2, [inside.skin.3, outside.skin.3]);
        let skins = [inside.skin.0 as usize, outside.skin.0 as usize];
        let along_it = |line: &&(P3, usize)| sides.iter().any(|s| dot(s.out, line.0) > 1.0 - ALIKE);
        let sheets: BTreeSet<usize> = inside.lines.iter().chain(&outside.lines).filter(along_it).map(|line| line.1).chain(skins).collect();
        // an edge that runs through the bend's metal, from its one sheet to the other at most: that of a broken edge
        let Some(middle) = vunit(vadd(sides[0].out, sides[1].out)) else { return Vec::new() };
        let half = dot(middle, sides[0].out);
        let in_metal = |ps: &[Vec3]| {
            let round = |p: &Vec3| vunit(away(arr(*p), origin, axis)).map_or(-1.0, |out| dot(out, middle));
            let through = |p: &Vec3| {
                let off = away(arr(*p), origin, axis);
                let far = dot(off, off).sqrt();
                far > r + SAME && far < big - SAME && round(p) > half - ALIKE
            };
            ps.iter().all(through) && ps.iter().any(|p| round(p) > half + ALIKE)
        };
        let mut left: Vec<usize> = Vec::new();
        for g in [outside, inside].iter().flat_map(|s| self.round(s.skin.0 as usize)).flat_map(|(fs, _)| fs.iter().map(|&g| g as usize)) {
            if !sheets.contains(&g) && !left.contains(&g) {
                left.push(g);
            }
        }
        let mut arms = Vec::new();
        while let Some(first) = left.pop() {
            let mut group = vec![first];
            let mut k = 0;
            while let Some(&f) = group.get(k) {
                for (fs, ps) in self.round(f) {
                    for g in fs.iter().map(|&g| g as usize) {
                        if sheets.contains(&g) || group.contains(&g) {
                            continue;
                        }
                        let beside = left.iter().position(|&l| l == g);
                        if let Some(at) = beside {
                            left.remove(at);
                        }
                        if beside.is_some() || in_metal(ps) {
                            group.push(g);
                        }
                    }
                }
                k += 1;
            }
            arms.extend(self.arm(group, [&inside.skin, &outside.skin], &sides));
        }
        arms
    }

    /// The bend between the skins `inside` and `outside` as it ends on `faces`.
    fn arm(&self, mut faces: Vec<usize>, [inside, outside]: [&Skin; 2], sides: &[Side; 2]) -> Option<Arm> {
        let (origin, axis) = (outside.1, outside.2);
        let on_axis = |p: &P3| {
            let off = away(*p, origin, axis);
            dot(off, off) < SAME * SAME
        };
        // (a sharp inside is the axis itself)
        let rim = |f: usize, c: u32| -> Vec<P3> {
            let on = self.round(f).filter(|(fs, _)| c == SHARP || fs.contains(&c)).flat_map(|(_, ps)| ps.iter().copied().map(arr));
            on.filter(|p| c != SHARP || on_axis(p)).collect()
        };
        // (first a face both skins run up to: a pick stands for it by its first point)
        faces.sort_by_key(|&f| (rim(f, outside.0).is_empty(), rim(f, inside.0).is_empty(), f));
        let end: Vec<P3> = faces.iter().flat_map(|&f| [rim(f, outside.0), rim(f, inside.0)].concat()).collect();
        let reaches = |s: &Side| end.iter().any(|&e| vunit(away(e, origin, axis)).is_some_and(|out| dot(out, s.out) > 1.0 - ALIKE));
        let ends = |c: u32| faces.iter().any(|&f| !rim(f, c).is_empty());
        if !sides.iter().all(reaches) || !ends(inside.0) || !ends(outside.0) {
            return None;
        }
        let face = *faces.first()?;
        // into the corner: from halfway along the bend to its end
        let ts = self.round(outside.0 as usize).flat_map(|(_, ps)| ps.iter().map(move |p| dot(arr(*p), axis)));
        let [low, high] = ts.fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], t| [low.min(t), high.max(t)]);
        let at = end.iter().map(|e| dot(*e, axis)).sum::<f64>() / end.len() as f64;
        let w = vscale(axis, (at - f64::midpoint(low, high)).signum());
        let flat = match face_surface(self.body, face) {
            Some(FaceSurface::Plane { normal, .. }) if faces.len() == 1 => Some(arr(normal.vec())),
            _ => None,
        };
        // (a sharp one has the flat inside of a sheet for it)
        let inner = if inside.0 == SHARP { *sides.iter().flat_map(|s| &s.inner).next()? } else { inside.0 as usize };
        let skins = [inner, outside.0 as usize];
        Some(Arm { face, faces, flat, end, origin, w, radii: [inside.3, outside.3], skins, sides: sides.clone() })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::weld_build::tests::{SM10, SM11, bent_a_hair_off};

    /// The bends of SM10 and SM11 stop 1.5e-11 and 7.8e-11 off their angle: each sheet's way out is still its plane's own, to the last digits.
    #[test]
    fn a_sheet_s_way_out_is_its_plane_s_where_its_bend_stops_a_hair_off_sm11() {
        for tray in [&SM10, &SM11] {
            let part = bent_a_hair_off(tray);
            let arms = all_arms(&part, &part.edge_faces_and_points());
            assert!(arms.len() >= 2, "{}", arms.len());
            for side in arms.iter().flat_map(|arm| &arm.sides) {
                assert!(!side.outer.is_empty());
                for &face in &side.outer {
                    let Some(FaceSurface::Plane { normal, .. }) = face_surface(&part, face) else { panic!("face {face} is not flat") };
                    let off = cross(arr(normal.vec()), side.out);
                    assert!(dot(off, off).sqrt() < 1e-13, "face {face}: {off:?}");
                }
            }
        }
    }
}
