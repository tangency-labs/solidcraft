//! Alike pieces of a part that one of them and a pattern or a mirror make ([`crate::peel`] gives
//! the pieces): places in rows, all round an axis, or on both sides of a plane. Pieces are taken
//! for alike on their faces: moved as the pattern moves it, one's lie in the other's.

use std::f64::consts::TAU;
use std::mem::discriminant;

use cad_values::{Plane, Vec2, Vec3};

use crate::blank::parallel;
use crate::circle_points::hole_grid;
use crate::path::rotate_about;
use crate::plane_geom::PlaneGeom;
use crate::shell::Shell;
use crate::symmetry::MirrorPlane;
use crate::turned::{Axis, Shape};
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// The most pieces compared with each other.
pub const MAX_PIECES: usize = 64;

/// A direction alike places repeat in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    /// The direction.
    pub way: Vec3,
    /// From one to the next.
    pub spacing: f64,
    /// How many, the first too.
    pub count: usize,
    /// The place one step from the first, by its index.
    pub next: usize,
}

/// Places in one row, or in rows side by side.
#[derive(Clone, Debug, PartialEq)]
pub struct Rows {
    /// The place they start from, by its index.
    pub first: usize,
    /// Along the rows, then from row to row.
    pub rows: Vec<Row>,
}

/// The rows that three or more places `points` on the plane `at` stand in, every place of them
/// taken ([`hole_grid`]).
#[must_use]
pub fn in_rows(points: &[Vec2], at: &Plane, tol: f64) -> Option<Rows> {
    let grid = hole_grid(points, tol)?;
    let place = |p: [usize; 2]| grid.places.iter().position(|q| *q == p);
    let steps = [(grid.along, [1, 0]), (grid.across, [0, 1])];
    let row = |((step, next), count): ((Vec2, [usize; 2]), usize)| {
        Some(Row {
            way: at.dir_to_world(step).normalized()?,
            spacing: step.len(),
            count,
            next: place(next)?,
        })
    };
    let of = steps.into_iter().zip(grid.counts).filter(|(_, n)| *n > 1);
    Some(Rows {
        first: place([0, 0])?,
        rows: of.map(row).collect::<Option<Vec<Row>>>()?,
    })
}

/// The rows that three or more alike pieces, given by their faces, stand in on the plane `at`.
#[must_use]
pub fn in_rows_of(shell: &Shell, pieces: &[&[usize]], at: &Plane, near: f64) -> Option<Rows> {
    // The middle of its box: the average of an edge's points moves with how many it has.
    let middle = |faces: &&[usize]| {
        let [low, high] = shell.bounds_of(faces.iter().copied())?;
        Some(at.to_local(low.lerp(high, 0.5)))
    };
    let points: Vec<Vec2> = pieces.iter().map(middle).collect::<Option<_>>()?;
    let rows = in_rows(&points, at, near)?;
    let (own, start) = (*pieces.get(rows.first)?, *points.get(rows.first)?);
    let there = |(to, p): (&&[usize], &Vec2)| {
        let step = at.dir_to_world(*p - start);
        carries(shell, own, to, &|q| q + step, near)
    };
    pieces.iter().zip(&points).all(there).then_some(rows)
}

/// A face of the piece `from` and the one of `to` it lies on a step of `row` further, where the
/// distance between them along the row is that step: walls square to it, or round ones.
#[must_use]
pub fn apart(
    shell: &Shell,
    from: &[usize],
    to: &[usize],
    row: &Row,
    near: f64,
) -> Option<[usize; 2]> {
    let step = row.way * row.spacing;
    let measures = |f: &&usize| match shell.faces.get(**f).map(|f| f.shape) {
        Some(Shape::Plane { normal, .. }) => parallel(normal, row.way, 1e-6),
        Some(Shape::Cylinder { axis, .. }) => axis.dot(row.way).abs() < 1e-6,
        _ => false,
    };
    from.iter().filter(measures).find_map(|f| {
        let on = |g: &&usize| carries(shell, &[*f], &[**g], &|p| p + step, near);
        to.iter().find(on).map(|g| [*f, *g])
    })
}

/// Whether `motion` carries the faces `from` into the faces `to` and fills them: every point of an
/// edge comes to lie in one of its kind, no further than `near` out, and they have one area. How a
/// wall is split into faces does not matter: files split each bore at the same angle.
#[must_use]
pub fn carries(
    shell: &Shell,
    from: &[usize],
    to: &[usize],
    motion: &dyn Fn(Vec3) -> Vec3,
    near: f64,
) -> bool {
    let faces = |of: &[usize]| -> Option<Vec<usize>> {
        let there = of.iter().all(|f| shell.faces.get(*f).is_some());
        (there && !of.is_empty()).then(|| of.to_vec())
    };
    let (Some(from), Some(to)) = (faces(from), faces(to)) else {
        return false;
    };
    let area = |of: &[usize]| -> f64 {
        of.iter()
            .filter_map(|f| shell.faces.get(*f))
            .map(|f| f.area)
            .sum()
    };
    let (own, other) = (area(&from), area(&to));
    (own - other).abs() <= 1e-3 * own.max(other)
        && from.iter().filter_map(|f| shell.faces.get(*f)).all(|face| {
            let alike = |g: &&usize| {
                let other = shell.faces.get(**g);
                other.is_some_and(|o| discriminant(&o.shape) == discriminant(&face.shape))
            };
            let step = (face.rim.len() / 48).max(1);
            face.rim.iter().step_by(step).all(|p| {
                let p = motion(*p);
                to.iter().filter(alike).any(|g| shell.holds(*g, p, near))
            })
        })
}

/// The pieces that stand evenly all round `axis` with the first of `pieces`, in turn from it: as
/// many as can be.
#[must_use]
pub fn all_round(shell: &Shell, pieces: &[&[usize]], axis: &Axis, near: f64) -> Option<Vec<usize>> {
    let first = *pieces.first()?;
    if pieces.len() > MAX_PIECES {
        return None;
    }
    (2..=pieces.len()).rev().find_map(|n| {
        let at = |k: usize| {
            let angle = TAU * k as f64 / n as f64;
            let turn = |p: Vec3| rotate_about(p, axis.origin, axis.direction, angle);
            let there = |to: &&[usize]| carries(shell, first, to, &turn, near);
            // Not onto itself: then it is about the axis, and no pattern makes it.
            pieces.iter().position(there).filter(|i| *i > 0)
        };
        let others: Option<Vec<usize>> = (1..n).map(at).collect();
        others.map(|o| std::iter::once(0).chain(o).collect())
    })
}

/// Of `pieces`, those before `plane` whose mirror image is another one of them, each with that one.
#[must_use]
pub fn mirrored(
    shell: &Shell,
    pieces: &[&[usize]],
    plane: &MirrorPlane,
    near: f64,
) -> Vec<[usize; 2]> {
    let before = |faces: &[usize]| {
        let faces = faces.iter().filter_map(|f| shell.faces.get(*f));
        let heights = faces.flat_map(|f| &f.rim).map(|p| plane.height(*p));
        heights.sum::<f64>() < 0.0
    };
    let mut out: Vec<[usize; 2]> = Vec::new();
    for (k, own) in pieces.iter().enumerate().filter(|(_, p)| before(p)) {
        let free = |i: usize| i != k && out.iter().all(|[_, to]| *to != i);
        let image = |(i, to): (usize, &&[usize])| {
            free(i) && carries(shell, own, to, &|p| plane.reflect(p), near)
        };
        if let Some(i) = pieces.iter().enumerate().position(image) {
            out.push([k, i]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peel::holes;
    use crate::shell::tests::{TOL, holed, p};

    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// The plate with ⌀4 holes through it at these places, and the faces of each.
    fn plate(at: &[(f64, f64)]) -> (Shell, Vec<Vec<usize>>, Vec<Vec2>) {
        let shell = holed(at, 4.0);
        let mut found = holes(&shell, &TOL);
        found.sort_by_key(|h| h.bore);
        let places = found
            .iter()
            .map(|h| Vec2::new(h.axis.origin.x, h.axis.origin.y))
            .collect();
        (shell, found.into_iter().map(|h| h.faces).collect(), places)
    }

    fn refs(pieces: &[Vec<usize>]) -> Vec<&[usize]> {
        pieces.iter().map(Vec::as_slice).collect()
    }

    #[test]
    fn holes_in_rows_give_their_spacings() {
        let (_, _, places) = plate(&[(8.0, 6.0), (32.0, 6.0), (8.0, 18.0), (32.0, 18.0)]);
        let found = in_rows(&places, &Plane::XY, 1e-6).unwrap();
        let mut spacings: Vec<(f64, usize)> =
            found.rows.iter().map(|r| (r.spacing, r.count)).collect();
        spacings.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(
            (spacings[0].0 - 12.0).abs() < 1e-9 && (spacings[1].0 - 24.0).abs() < 1e-9,
            "{spacings:?}"
        );
        for r in &found.rows {
            let (a, b) = (places[found.first], places[r.next]);
            let way = Plane::XY.dir_to_world(b - a);
            assert!(way.dist(r.way * r.spacing) < 1e-9, "{r:?}");
        }
        assert!(
            in_rows(&places[..3], &Plane::XY, 1e-6).is_none(),
            "one is missing"
        );
    }

    #[test]
    fn pieces_in_a_row_give_the_faces_to_measure_between() {
        let (shell, pieces, places) = plate(&[(8.0, 6.0), (18.0, 6.0), (28.0, 6.0)]);
        let found = in_rows_of(&shell, &refs(&pieces), &Plane::XY, 0.02).unwrap();
        let row = found.rows[0];
        assert!(found.rows.len() == 1 && row.count == 3 && (row.spacing - 10.0).abs() < 1e-9);
        let faces = apart(&shell, &pieces[found.first], &pieces[row.next], &row, 0.02).unwrap();
        assert!(pieces[found.first].contains(&faces[0]) && pieces[row.next].contains(&faces[1]));
        assert!((places[found.first].dist(places[row.next]) - 10.0).abs() < 1e-9);
        // A file that splits an edge of one more finely changes nothing.
        let mut split = shell.clone();
        for f in &pieces[1] {
            let rim = &mut split.faces[*f].rim;
            let more = vec![rim[0].lerp(rim[1], 0.5); 40];
            rim.splice(1..1, more);
        }
        assert!(in_rows_of(&split, &refs(&pieces), &Plane::XY, 0.02).is_some());
        // Evenly spaced, but one is wider.
        let mut odd = pieces.clone();
        odd[1].pop();
        assert!(in_rows_of(&shell, &refs(&odd), &Plane::XY, 0.02).is_none());
    }

    /// About the middle of the plate: four a quarter turn apart, two of them half a turn, and none
    /// where one is moved.
    #[test]
    fn holes_all_round_an_axis_are_carried_onto_each_other() {
        let axis = Axis::new(p(20.0, 12.0, 0.0), Z).unwrap();
        let ring = |at: &[(f64, f64)]| {
            let (shell, pieces, _) = plate(at);
            all_round(&shell, &refs(&pieces), &axis, 0.02).map(|r| r.len())
        };
        assert_eq!(
            ring(&[(28.0, 12.0), (20.0, 20.0), (12.0, 12.0), (20.0, 4.0)]),
            Some(4)
        );
        assert_eq!(ring(&[(28.0, 12.0), (12.0, 12.0), (34.0, 4.0)]), Some(2));
        assert_eq!(ring(&[(28.0, 12.0), (12.5, 12.0)]), None);
        assert_eq!(
            ring(&[(20.0, 12.0), (34.0, 4.0)]),
            None,
            "one is on the axis"
        );
    }

    #[test]
    fn holes_on_both_sides_of_a_plane_are_each_others_image() {
        let middle = MirrorPlane::through(p(20.0, 0.0, 0.0), p(1.0, 0.0, 0.0)).unwrap();
        let side = |at: &[(f64, f64)]| {
            let (shell, pieces, places) = plate(at);
            let pairs = mirrored(&shell, &refs(&pieces), &middle, 0.02);
            pairs
                .into_iter()
                .map(|p| p.map(|k| places[k]))
                .collect::<Vec<[Vec2; 2]>>()
        };
        let found = side(&[
            (8.0, 6.0),
            (32.0, 6.0),
            (30.0, 18.0),
            (10.0, 18.0),
            (20.0, 12.0),
        ]);
        assert_eq!(found.len(), 2, "one is on the plane: {found:?}");
        for [near, far] in found {
            assert!(
                near.x < 20.0
                    && (near.x + far.x - 40.0).abs() < 1e-9
                    && (near.y - far.y).abs() < 1e-9
            );
        }
        assert!(side(&[(8.0, 6.0), (31.0, 6.0)]).is_empty());
    }
}
