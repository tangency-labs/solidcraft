//! Whether a closed shell of a mesh crosses another one.
//!
//! One point of a shell speaks for all of it only when its surface crosses no other: then every
//! point of it off the other surface is on one side. That is how a cavity is put into the solid
//! that holds it, and how the body check proves it inside. Where two shells cross, some points
//! are inside and some outside, and such an answer is the chosen point's, not the shell's.
//!
//! **What decides.** Walking on a shell from a place inside another shell to one outside it, the
//! way goes over a line where the two surfaces meet (points alone do not part a closed surface).
//! So the shells cross exactly when, beside the lines where they meet, the first surface is
//! somewhere inside the other shell and somewhere outside it. [`beside`] reads that for one facet
//! of each. Surfaces that only touch, at points, along edges or on whole facets, are on one side
//! only beside the contact, or lie on each other, and do not cross.
//!
//! Whether two facets meet, and on which side one is, are exact signs on the coordinates as given
//! ([`super::collision`]'s predicates). A pair whose signs are past the predicates' range (a
//! coordinate below about 1e-100 that is not 0) says nothing.
//!
//! **Rounding.** A cavity that touched a slanted wall before its corners were rounded passes
//! through that wall by as much, and still only touches it. So a pair counts only when it stays
//! as it is however the rounding the caller names for that pair moved its corners. Two facets that did not pass
//! through each other had a plane between them; the rounding lets them pass it by no more than it
//! moved both, so a move that short takes them apart again ([`pass_deeper`]).
//!
//! Deviations: no upstream counterpart. No recursion here; the index bounds its own.

use std::collections::BTreeMap;

use super::collision::{orient2, orient3, Bounds, Bvh};
use super::{check_cancel, invariant, Result};
use crate::math::Vec3;

type Point = [f64; 3];
type Triangle = [Point; 3];

/// A facet of a closed shell, its corners seen counter-clockwise from outside, and for each side
/// (from corner `i` to the next) the far corner of the facet across it.
#[derive(Clone, Copy)]
struct Facet {
    corners: Triangle,
    across: [Option<Point>; 3],
}

/// Where a surface is beside the lines where it meets a shell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Beside {
    /// Some of it is inside the shell.
    pub inside: bool,
    /// Some of it is outside the shell.
    pub outside: bool,
}

impl Beside {
    /// Whether the surface crosses the shell. One that does not, and is beside it at all, is
    /// whole on the one side.
    #[must_use]
    pub fn crosses(self) -> bool {
        self.inside && self.outside
    }

    fn add(&mut self, other: Self) {
        self.inside |= other.inside;
        self.outside |= other.outside;
    }
}

/// For each shell of `from`, the shells of `others` it is inside or outside of beside the lines
/// where they meet, by more than the `rounding` of each pair of facets (a wall's corners, then
/// the facet's). `shells` lists each shell's triangles; each shell is closed and consistently
/// wound.
///
/// Each facet of the shells of `from` is tested against the facets its box meets, found in one
/// index of the facets of `others`.
///
/// # Errors
/// When `cancel` returns true, or a shell, triangle or corner is not there.
pub fn met_shells(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    shells: &[Vec<usize>],
    from: &[usize],
    others: &[usize],
    rounding: impl Fn(&Triangle, &Triangle) -> f64,
    cancel: impl FnMut() -> bool,
) -> Result<Vec<BTreeMap<usize, Beside>>> {
    let facets = Facets {
        positions,
        triangles,
        joined: triangles,
    };
    met_shells_of(facets, shells, from, others, rounding, cancel)
}

/// The facets of shells whose corners may have been joined to close them.
#[derive(Clone, Copy)]
pub struct Facets<'a> {
    /// The corners.
    pub positions: &'a [Vec3],
    /// Each facet where it is.
    pub triangles: &'a [[u32; 3]],
    /// The same facets over their joined corners, which say what facet is across a side. Facets
    /// past its end were folded away by the joining and are across none.
    pub joined: &'a [[u32; 3]],
}

/// [`met_shells`] of facets that close their shells over joined corners only, and are where their own
/// corners are (#38132 review): without the facet across a side, a wall met along that side would say
/// nothing.
///
/// # Errors
/// Those of [`met_shells`].
pub fn met_shells_of(
    facets: Facets<'_>,
    shells: &[Vec<usize>],
    from: &[usize],
    others: &[usize],
    rounding: impl Fn(&Triangle, &Triangle) -> f64,
    mut cancel: impl FnMut() -> bool,
) -> Result<Vec<BTreeMap<usize, Beside>>> {
    let Facets {
        positions,
        triangles,
        joined,
    } = facets;
    if from.is_empty() || others.is_empty() {
        return Ok(vec![BTreeMap::new(); from.len()]);
    }
    let missing = || invariant("missing shell facet");
    let corner = |i: u32| positions.get(i as usize).map(|p| p.to_array());
    let corners = |id: usize| -> Option<Triangle> {
        let [a, b, c] = triangles.get(id)?.map(corner);
        Some([a?, b?, c?])
    };
    // The facets in the index, with their shells, and their shells' directed sides with the third
    // corner: the facet across a side runs it backwards.
    let (mut walls, mut sides) = (Vec::new(), Vec::new());
    for &shell in others {
        for &id in shells.get(shell).ok_or_else(missing)? {
            let &[far_a, far_b, far_c] = triangles.get(id).ok_or_else(missing)?;
            // A facet without its corners would have no box in the index and never be met.
            corners(id).ok_or_else(missing)?;
            walls.push((id, shell));
            if let Some(&[a, b, c]) = joined.get(id) {
                sides.extend([
                    ((shell, a, b), far_c),
                    ((shell, b, c), far_a),
                    ((shell, c, a), far_b),
                ]);
            }
        }
    }
    sides.sort_unstable();
    let across = |shell: usize, a: u32, b: u32| -> Option<Point> {
        let key = (shell, b, a);
        let at = sides.binary_search_by_key(&key, |side| side.0).ok()?;
        sides.get(at).and_then(|&(_, far)| corner(far))
    };
    check_cancel(&mut cancel)?;
    let wall = |at: usize| walls.get(at).and_then(|&(id, _)| corners(id));
    let index = Bvh::new_with_cancel(walls.len(), wall, &mut cancel)?;
    let mut all = Vec::new();
    for &shell in from {
        let mut met = BTreeMap::<usize, Beside>::new();
        for &id in shells.get(shell).ok_or_else(missing)? {
            let facet = corners(id).ok_or_else(missing)?;
            index.any_overlapping_bounds(
                Bounds::triangle(facet),
                0.,
                |at| {
                    let &(id, other) = walls.get(at).ok_or_else(missing)?;
                    let seen = met.entry(other).or_default();
                    if other != shell && !seen.crosses() {
                        let wall = Facet {
                            corners: corners(id).ok_or_else(missing)?,
                            across: joined.get(id).map_or([None; 3], |&[a, b, c]| {
                                [
                                    across(other, a, b),
                                    across(other, b, c),
                                    across(other, c, a),
                                ]
                            }),
                        };
                        let rounding = rounding(&wall.corners, &facet);
                        seen.add(beside(&wall, facet, rounding).unwrap_or_default());
                    }
                    Ok(false)
                },
                &mut cancel,
            )?;
        }
        met.retain(|_, seen| *seen != Beside::default());
        all.push(met);
    }
    Ok(all)
}

/// Where `facet` is beside the line where it meets `wall`: inside `wall`'s shell, outside it, or
/// neither (they meet in points at most, or it runs on along the shell). `None` where a sign
/// cannot be told.
fn beside(wall: &Facet, facet: Triangle, rounding: f64) -> Option<Beside> {
    #[cfg(test)]
    PAIRS.with(|c| c.set(c.get() + 1));
    let w = wall.corners;
    let mut found = Beside::default();
    let wall_sides = signs(|p| orient3(facet[0], facet[1], facet[2], p), w)?;
    if one_side(wall_sides) {
        return Some(found);
    }
    let facet_sides = signs(|p| orient3(w[0], w[1], w[2], p), facet)?;
    if one_side(facet_sides) {
        return Some(found);
    }
    // The facet's plane runs through the inside of the wall: there the shell is the wall's plane.
    if both_sides(wall_sides) {
        if let Some(ends) = ends_in_plane(facet_sides) {
            if passes_through(w, facet, ends)?
                && pass_deeper(w, run_on(facet, facet_sides), rounding)
            {
                found.inside = facet_sides.contains(&-1);
                found.outside = facet_sides.contains(&1);
            }
        }
        return Some(found);
    }
    // The wall stands on the facet's plane with one side: there the shell is the two facets of
    // that side. A wall in that plane says nothing that those across its sides do not.
    let i = match wall_sides {
        [0, 0, _] => 0,
        [_, 0, 0] => 1,
        [0, _, 0] => 2,
        _ => return Some(found),
    };
    let (j, top) = ((i + 1) % 3, (i + 2) % 3);
    if *wall_sides.get(top)? == 0 {
        return Some(found);
    }
    let side = [*w.get(i)?, *w.get(j)?];
    let axis = projection(facet)?;
    let turns = signs(|p| orient2(side[0], side[1], p, axis), facet)?;
    let meets = if both_sides(turns) {
        passes_through(facet, w, [End::Corner(i), End::Corner(j)])?
            && pass_deeper(facet, run_on(w, wall_sides), rounding)
    } else {
        shared_length(side, facet, turns)? > rounding
    };
    let (Some(next), true) = (*wall.across.get(i)?, meets) else {
        return Some(found);
    };
    // The facet across the side, wound as its shell is: it runs the side backwards.
    let across = [side[1], side[0], next];
    let fold = orient3(w[0], w[1], w[2], next)?;
    // Two facets on one side of an edge lie on each other when the far corner of either is
    // within the rounding of the other.
    let clear = |t: Triangle, far: Point, p: Point| {
        if height(facet, far)? <= rounding || height(t, p)? <= rounding {
            return Some(0);
        }
        orient3(t[0], t[1], t[2], p)
    };
    for (&p, _) in facet.iter().zip(turns).filter(|(_, turn)| *turn != 0) {
        let here = clear(w, *w.get(top)?, p)?;
        found.add(between(fold, here, clear(across, next, p)?));
    }
    Some(found)
}

/// Where the half-plane from an edge of a shell through a point is, from the point's sides of the
/// planes of the edge's two facets (positive outside) and one facet's far corner's side of the
/// other (`fold`, negative at a ridge and positive in a valley). Two facets folded flat onto
/// each other leave it open.
fn between(fold: i8, here: i8, there: i8) -> Beside {
    let both = |s: i8| here == s && there == s;
    let any = |s: i8| here == s || there == s;
    match fold {
        -1 => Beside {
            inside: both(-1),
            outside: any(1),
        },
        1 => Beside {
            inside: any(-1),
            outside: both(1),
        },
        _ => Beside {
            inside: both(-1),
            outside: both(1),
        },
    }
}

/// The signs `of` gives for a triangle's corners.
fn signs(of: impl Fn(Point) -> Option<i8>, [a, b, c]: Triangle) -> Option<[i8; 3]> {
    Some([of(a)?, of(b)?, of(c)?])
}

/// Whether all three corners are strictly on one side.
fn one_side(s: [i8; 3]) -> bool {
    s == [1; 3] || s == [-1; 3]
}

/// Whether some corner is strictly on either side.
fn both_sides(s: [i8; 3]) -> bool {
    s.contains(&1) && s.contains(&-1)
}

/// How far `p` is from the plane of `t`.
fn height(t: Triangle, p: Point) -> Option<f64> {
    let [a, b, c] = t.map(Vec3::from);
    let (_, normal) = (b - a).cross(c - a).length_and_unit()?;
    Some(normal.dot(Vec3::from(p) - a).abs())
}

/// A triangle that stands on a plane with one side, taken twice as long, through the plane: it
/// then passes through what it stood on. Any other triangle as it is.
fn run_on(t: Triangle, sides: [i8; 3]) -> Triangle {
    let top = match sides {
        [top, 0, 0] if top != 0 => t[0],
        [0, top, 0] if top != 0 => t[1],
        [0, 0, top] if top != 0 => t[2],
        _ => return t,
    };
    let far = Vec3::from(top);
    t.map(|p| {
        if p == top {
            p
        } else {
            (Vec3::from(p) * 2. - far).to_array()
        }
    })
}

/// How long the segment `side` runs along the side of `facet` on its line, the one between the
/// two corners whose `turns` from it are 0. Nought without such a side.
fn shared_length(side: [Point; 2], facet: Triangle, turns: [i8; 3]) -> Option<f64> {
    let on: [Point; 2] = match turns {
        [0, 0, _] => [facet[0], facet[1]],
        [_, 0, 0] => [facet[1], facet[2]],
        [0, _, 0] => [facet[2], facet[0]],
        _ => return Some(0.),
    };
    let [from, to] = side.map(Vec3::from);
    let (length, along) = (to - from).length_and_unit()?;
    let [a, b] = on.map(|p| along.dot(Vec3::from(p) - from));
    Some(a.max(b).min(length) - a.min(b).max(0.))
}

/// Whether no move as short as `rounding` takes two facets that meet apart. The shortest that
/// does is along a facet's normal or square to a side of each, as those are the normals of the
/// faces of the two triangles' difference; along any other direction it is only longer.
fn pass_deeper(a: Triangle, b: Triangle, rounding: f64) -> bool {
    let [a, b] = [a, b].map(|t| t.map(Vec3::from));
    let sides = |[p, q, r]: [Vec3; 3]| [q - p, r - q, p - r];
    let [first, second] = [a, b].map(sides);
    let normals = [first, second].map(|[u, v, _]| u.cross(v));
    let square = first
        .iter()
        .flat_map(|&u| second.iter().map(move |&v| u.cross(v)));
    normals.into_iter().chain(square).all(|way| {
        let Some((_, way)) = way.length_and_unit() else {
            return true;
        };
        let span = |t: [Vec3; 3]| {
            let [p, q, r] = t.map(|p| way.dot(p - a[0]));
            [p.min(q).min(r), p.max(q).max(r)]
        };
        let ([a_low, a_high], [b_low, b_high]) = (span(a), span(b));
        (a_high - b_low).min(b_high - a_low) > rounding
    })
}

/// An end of the piece a plane cuts from a triangle.
#[derive(Clone, Copy)]
enum End {
    /// A corner in the plane.
    Corner(usize),
    /// Where the side from a corner above to one below passes the plane.
    Side(usize, usize),
}

/// The two ends of the piece a plane cuts from a triangle, from its corners' sides of the plane.
/// `None` where it cuts a point at most, or the triangle lies in it.
fn ends_in_plane(s: [i8; 3]) -> Option<[End; 2]> {
    if s == [0; 3] {
        return None;
    }
    let mut ends = [None; 2];
    let mut add = |end: End| match &mut ends {
        [first @ None, _] => *first = Some(end),
        [_, second] => *second = Some(end),
    };
    for (i, &at) in s.iter().enumerate() {
        let j = (i + 1) % 3;
        let next = *s.get(j)?;
        match (at, next) {
            (0, _) => add(End::Corner(i)),
            (1, -1) => add(End::Side(i, j)),
            (-1, 1) => add(End::Side(j, i)),
            _ => {}
        }
    }
    let [first, second] = ends;
    Some([first?, second?])
}

/// Whether the piece of `facet` between `ends`, in the plane of `wall`, runs through the inside
/// of `wall`. Its line must do so: then the piece misses it exactly when both ends are on or past
/// one and the same side of `wall`.
fn passes_through(wall: Triangle, facet: Triangle, ends: [End; 2]) -> Option<bool> {
    let axis = projection(wall)?;
    let turn = orient2(wall[0], wall[1], wall[2], axis)?;
    for i in 0..3 {
        let (a, b) = (*wall.get(i)?, *wall.get((i + 1) % 3)?);
        let within = |end: End| -> Option<bool> {
            Some(match end {
                End::Corner(k) => orient2(a, b, *facet.get(k)?, axis)? == turn,
                End::Side(above, below) => {
                    orient3(*facet.get(above)?, *facet.get(below)?, a, b)? == -1
                }
            })
        };
        if !within(ends[0])? && !within(ends[1])? {
            return Some(false);
        }
    }
    Some(true)
}

/// A coordinate axis along which the triangle keeps its area.
fn projection([a, b, c]: Triangle) -> Option<usize> {
    for axis in 0..3 {
        if orient2(a, b, c, axis)? != 0 {
            return Some(axis);
        }
    }
    None
}

#[cfg(test)]
thread_local! {
    /// The pairs of facets of two shells [`beside`] was asked on this thread, for the count test.
    static PAIRS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    /// A mesh of closed shells, each looking out but for the cavities, which look in.
    #[derive(Clone, Default)]
    struct Solids {
        positions: Vec<Vec3>,
        triangles: Vec<[u32; 3]>,
        shells: Vec<Vec<usize>>,
        cavities: Vec<usize>,
    }

    impl Solids {
        fn add(&mut self, points: &[[f64; 3]], facets: &[[u32; 3]], cavity: bool) {
            let base = u32::try_from(self.positions.len()).unwrap();
            let first = self.triangles.len();
            self.positions.extend(points.iter().map(|&p| Vec3::from(p)));
            self.triangles.extend(facets.iter().map(|&[a, b, c]| {
                let [b, c] = if cavity { [c, b] } else { [b, c] };
                [a + base, b + base, c + base]
            }));
            if cavity {
                self.cavities.push(self.shells.len());
            }
            self.shells
                .push((first..self.triangles.len()).collect::<Vec<_>>());
        }

        /// The straight prism on a polygon of `ring`, capped by `caps`.
        fn prism(&mut self, ring: &[[f64; 2]], caps: &[[u32; 3]], z: [f64; 2], cavity: bool) {
            let n = u32::try_from(ring.len()).unwrap();
            let points: Vec<_> = z
                .iter()
                .flat_map(|&z| ring.iter().map(move |&[x, y]| [x, y, z]))
                .collect();
            let mut facets = Vec::new();
            for &[a, b, c] in caps {
                facets.extend([[a, c, b], [a + n, b + n, c + n]]);
            }
            for i in 0..n {
                let j = (i + 1) % n;
                facets.extend([[i, j, j + n], [i, j + n, i + n]]);
            }
            self.add(&points, &facets, cavity);
        }

        fn cuboid(&mut self, lo: [f64; 3], hi: [f64; 3], cavity: bool) {
            let ring = [
                [lo[0], lo[1]],
                [hi[0], lo[1]],
                [hi[0], hi[1]],
                [lo[0], hi[1]],
            ];
            self.prism(&ring, &[[0, 1, 2], [0, 2, 3]], [lo[2], hi[2]], cavity);
        }

        /// The prism of 10 x 10 x 10 with a 6 x 6 notch.
        fn notched(&mut self) {
            let ring = [
                [0., 0.],
                [10., 0.],
                [10., 4.],
                [4., 4.],
                [4., 10.],
                [0., 10.],
            ];
            let caps = [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5]];
            self.prism(&ring, &caps, [0., 10.], false);
        }

        /// The shells each cavity crosses, of all but the cavities.
        fn crossed(&self, rounding: f64) -> Vec<Vec<usize>> {
            let solids: Vec<_> = (0..self.shells.len())
                .filter(|shell| !self.cavities.contains(shell))
                .collect();
            met_shells(
                &self.positions,
                &self.triangles,
                &self.shells,
                &self.cavities,
                &solids,
                |_: &Triangle, _: &Triangle| rounding,
                || false,
            )
            .unwrap()
            .into_iter()
            .map(|met| met.into_iter().filter(|(_, b)| b.crosses()))
            .map(|crossed| crossed.map(|(other, _)| other).collect())
            .collect()
        }

        fn cross(&self) -> bool {
            self.crossed(1e-9) == [[0]]
        }

        /// The same shape with its facets, and the corners of each, starting elsewhere.
        fn turned(&self, start: usize) -> Self {
            let mut out = self.clone();
            for shell in &mut out.shells {
                let n = shell.len();
                shell.rotate_left(start % n);
            }
            for t in &mut out.triangles {
                t.rotate_left(start % 3);
            }
            out
        }

        fn sheared(&self) -> Self {
            let mut out = self.clone();
            for p in &mut out.positions {
                // Whole numbers of determinant 1: every contact stays exact.
                *p = Vec3::new(p.x + 2. * p.y - p.z, p.y + p.z, p.x + 2. * p.y);
            }
            out
        }
    }

    #[test]
    fn a_cavity_through_the_walls_of_a_notch_crosses_whichever_facet_comes_first() {
        let mut mesh = Solids::default();
        mesh.notched();
        mesh.cuboid([1., 1., 4.], [7., 7., 6.], true);
        for start in 0..12 {
            assert!(mesh.turned(start).cross(), "start {start}");
        }
    }

    /// Cuboids on a grid against the notched prism. The prism is the union of x <= 4 and y <= 4
    /// in its box, so a cuboid is in it when it is in the box and in one of the two, and clear of
    /// it when it is past the box or in the notch; anything else crosses. Most that do not cross
    /// touch it, on faces, along edges or at corners.
    #[test]
    fn cuboids_on_a_grid_cross_exactly_when_they_are_partly_inside() {
        let ends = [-2., 0., 2., 4., 6., 10., 12.];
        let spans: Vec<[f64; 2]> = ends
            .iter()
            .flat_map(|&a| ends.iter().map(move |&b| [a, b]))
            .filter(|[a, b]| a < b)
            .collect();
        let (mut crossing, mut not) = (0, 0);
        for &[x0, x1] in &spans {
            for &[y0, y1] in &spans {
                for &[z0, z1] in &spans {
                    let held = |a: f64, b: f64| a >= 0. && b <= 10.;
                    let inside =
                        held(x0, x1) && held(y0, y1) && held(z0, z1) && (x1 <= 4. || y1 <= 4.);
                    let past = |a: f64, b: f64| b <= 0. || a >= 10.;
                    let clear =
                        past(x0, x1) || past(y0, y1) || past(z0, z1) || (x0 >= 4. && y0 >= 4.);
                    // A cuboid round the whole prism holds it, and crosses nothing.
                    let round = |a: f64, b: f64| a <= 0. && b >= 10.;
                    let holds = round(x0, x1) && round(y0, y1) && round(z0, z1);
                    let crosses = !inside && !clear && !holds;
                    let mut mesh = Solids::default();
                    mesh.notched();
                    mesh.cuboid([x0, y0, z0], [x1, y1, z1], true);
                    for mesh in [mesh.sheared(), mesh] {
                        assert_eq!(
                            mesh.cross(),
                            crosses,
                            "[{x0}, {y0}, {z0}] to [{x1}, {y1}, {z1}]"
                        );
                    }
                    if crosses {
                        crossing += 1;
                    } else {
                        not += 1;
                    }
                }
            }
        }
        assert!(crossing > 1000 && not > 1000, "{crossing} and {not}");
    }

    /// A pyramid whose slanted faces pass through the three base edges of another one, and
    /// nowhere else through its surface: no facet passes through the inside of another, and the
    /// crossing shows only between the two facets of each edge.
    #[test]
    fn shells_that_cross_along_whole_edges_only_do_cross() {
        let facets = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        let mut mesh = Solids::default();
        mesh.add(
            &[[0., 0., 0.], [12., 0., 0.], [0., 12., 0.], [3., 3., 12.]],
            &facets,
            false,
        );
        // Its apex (3, 3, 3) is inside; at height 0 it is the base; at -3 it is twice as wide.
        mesh.add(
            &[
                [-3., -3., -3.],
                [21., -3., -3.],
                [-3., 21., -3.],
                [3., 3., 3.],
            ],
            &facets,
            true,
        );
        assert!(mesh.cross());
        // So do two double pyramids on one rim, where the sides of both lie on each other.
        let mut mesh = Solids::default();
        let rim = [[0., 0., 0.], [12., 0., 0.], [0., 12., 0.]];
        let lower = [
            [0, 1, 3],
            [1, 2, 3],
            [2, 0, 3],
            [1, 0, 4],
            [2, 1, 4],
            [0, 2, 4],
        ];
        mesh.add(&[&rim[..], &[[3., 3., 12.]]].concat(), &facets, false);
        mesh.add(
            &[&rim[..], &[[3., 3., 3.], [3., 3., -5.]]].concat(),
            &lower,
            true,
        );
        assert!(mesh.cross());
        // The same cavity cut off at the base only touches it, from inside.
        let mut mesh = Solids::default();
        mesh.add(
            &[[0., 0., 0.], [12., 0., 0.], [0., 12., 0.], [3., 3., 12.]],
            &facets,
            false,
        );
        mesh.add(
            &[[0., 0., 0.], [12., 0., 0.], [0., 12., 0.], [3., 3., 3.]],
            &facets,
            true,
        );
        assert!(!mesh.cross());
    }

    /// A cavity is told each solid it crosses: not the one that holds it, nor one that stands on
    /// its floor, nor another cavity.
    #[test]
    fn each_cavity_is_told_the_solids_it_crosses() {
        let mut mesh = Solids::default();
        mesh.cuboid([0.; 3], [20.; 3], false);
        mesh.cuboid([1.; 3], [9.; 3], true);
        mesh.cuboid([8.; 3], [19.; 3], true);
        mesh.cuboid([2., 2., 1.], [4.; 3], false);
        mesh.cuboid([15., 15., 10.], [30., 18., 12.], false);
        mesh.cuboid([16., 8.5, 8.5], [18., 30., 11.], false);
        assert_eq!(mesh.crossed(1e-9), [vec![], vec![4, 5]]);
    }

    /// Cavities that touch the notched prism from inside, moved out through the contact: flush on
    /// its base, against the edge of its notch with a face, and with an edge at one point. No
    /// deeper than the rounding they still touch; deeper, they cross.
    #[test]
    fn a_crossing_no_deeper_than_the_rounding_is_a_touch() {
        let facets = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        for depth in [0., 5e-7, 1e-5, 1e-2] {
            let d = depth / 2f64.sqrt();
            let mut flush = Solids::default();
            flush.notched();
            flush.cuboid([1., 1., -depth], [3., 3., 5.], true);
            let mut face = Solids::default();
            face.notched();
            let ring = [
                [5. + d, 1. + d],
                [6. + d, 2. + d],
                [2. + d, 6. + d],
                [1. + d, 5. + d],
            ];
            face.prism(&ring, &[[0, 1, 2], [0, 2, 3]], [2., 8.], true);
            let mut edge = Solids::default();
            edge.notched();
            edge.add(
                &[
                    [6. + d, 2. + d, 4.],
                    [2. + d, 6. + d, 6.],
                    [1., 1., 3.],
                    [1., 1., 7.],
                ],
                &facets,
                true,
            );
            for (name, mesh) in [("flush", flush), ("face", face), ("edge", edge)] {
                assert_eq!(mesh.cross(), depth > 0., "{name}, {depth}");
                assert_eq!(mesh.crossed(1e-6) == [[0]], depth > 1e-6, "{name}, {depth}");
            }
        }
    }

    /// A fine ball in a fine ball: an index finds each facet's few neighbours, so the pairs looked
    /// at grow with the facets, not with their square.
    #[test]
    fn the_index_looks_at_few_pairs_of_a_large_mesh() {
        let mut mesh = Solids::default();
        for (radius, cavity) in [(10., false), (9.9, true)] {
            let (rings, around) = (100u32, 200u32);
            let mut points = vec![[0., 0., -radius], [0., 0., radius]];
            for i in 1..rings {
                for j in 0..around {
                    let (up, turn) = (
                        std::f64::consts::PI * f64::from(i) / f64::from(rings),
                        std::f64::consts::TAU * f64::from(j) / f64::from(around),
                    );
                    let wide = radius * det::sin(up);
                    points.push([
                        wide * det::cos(turn),
                        wide * det::sin(turn),
                        -radius * det::cos(up),
                    ]);
                }
            }
            let at = |i: u32, j: u32| 2 + (i - 1) * around + j % around;
            let mut facets = Vec::new();
            for j in 0..around {
                facets.push([0, at(1, j + 1), at(1, j)]);
                facets.push([1, at(rings - 1, j), at(rings - 1, j + 1)]);
                for i in 1..rings - 1 {
                    facets.push([at(i, j), at(i, j + 1), at(i + 1, j + 1)]);
                    facets.push([at(i, j), at(i + 1, j + 1), at(i + 1, j)]);
                }
            }
            mesh.add(&points, &facets, cavity);
        }
        let n = mesh.triangles.len();
        assert_eq!(n, 2 * 2 * 200 * 99);
        PAIRS.with(|c| c.set(0));
        assert!(!mesh.cross());
        let pairs = PAIRS.with(std::cell::Cell::get);
        assert!(pairs < 8 * n, "{pairs} pairs for {n} facets");
    }

    /// Two facets folded flat onto each other bound nothing or a slit: they say neither.
    #[test]
    fn a_flat_fold_says_nothing() {
        for (here, there) in [(1, -1), (-1, 1)] {
            assert_eq!(between(0, here, there), Beside::default());
        }
    }

    #[test]
    fn a_wall_facet_without_its_corners_is_an_error() {
        // A facet of a solid that names a corner not there would have no box in the index: no
        // facet of the cavity would meet it, and the answer would leave it out without a word.
        let mut s = Solids::default();
        s.notched();
        s.cuboid([2., 2., 2.], [8., 8., 8.], true);
        let gone = u32::try_from(s.positions.len()).unwrap();
        s.triangles.push([0, 1, gone]);
        s.shells[0].push(s.triangles.len() - 1);
        let rounding = |_: &Triangle, _: &Triangle| 0.;
        let met = met_shells(
            &s.positions,
            &s.triangles,
            &s.shells,
            &s.cavities,
            &[0],
            rounding,
            || false,
        );
        assert!(met.is_err());
    }
}
