//! A cavity whose walls run at one distance from the outside of a part, as hollowing the part out
//! leaves it: each face inside is an outer one moved in by the thickness, rounds and the cones of
//! drafted corners included. A wall of another thickness is no such face, so a cavity with two
//! thicknesses is none.

use cad_values::Vec3;

use crate::det::DetMath;
use crate::shell::{Shell, slack};
use crate::turned::{Shape, Tolerance};
use crate::vec_geom::Vec3Geom;

impl Shape {
    /// It moved by `by` along its outward normal, back into the part where negative; `None` where
    /// nothing is left of it.
    #[must_use]
    pub fn moved(self, by: f64) -> Option<Shape> {
        let wider = |r: f64, outward: bool| {
            let r = if outward { r + by } else { r - by };
            (r > 0.0).then_some(r)
        };
        Some(match self {
            Shape::Plane { point, normal } => Shape::Plane {
                point: point + normal * by,
                normal,
            },
            Shape::Cylinder {
                origin,
                axis,
                radius,
                outward,
            } => Shape::Cylinder {
                origin,
                axis,
                radius: wider(radius, outward)?,
                outward,
            },
            Shape::Cone {
                apex,
                axis,
                half_angle,
                outward,
            } => {
                let out = if outward { by } else { -by };
                let steep = half_angle.det_sin();
                if steep <= 0.0 {
                    return None;
                }
                Shape::Cone {
                    apex: apex - axis * (out / steep),
                    axis,
                    half_angle,
                    outward,
                }
            }
            Shape::Sphere {
                centre,
                radius,
                outward,
            } => Shape::Sphere {
                centre,
                radius: wider(radius, outward)?,
                outward,
            },
            Shape::Torus {
                centre,
                axis,
                major,
                minor,
                outward,
            } => Shape::Torus {
                centre,
                axis,
                major,
                minor: wider(minor, outward)?,
                outward,
            },
            Shape::Other => return None,
        })
    }

    /// The same surface with the material on its other side.
    #[must_use]
    pub fn turned_over(mut self) -> Shape {
        match &mut self {
            Shape::Plane { normal, .. } => *normal = *normal * -1.0,
            Shape::Cylinder { outward, .. }
            | Shape::Cone { outward, .. }
            | Shape::Sphere { outward, .. }
            | Shape::Torus { outward, .. } => *outward = !*outward,
            Shape::Other => {}
        }
        self
    }

    /// How thick the part is between this face and `o` behind it, where the two run at one
    /// distance; `None` where they do not, or nothing is between them.
    #[must_use]
    pub fn thickness_to(&self, o: &Shape, tol: &Tolerance) -> Option<f64> {
        let apart = match (*self, *o) {
            (
                Shape::Plane { point, normal },
                Shape::Plane {
                    point: q,
                    normal: m,
                },
            ) => (normal.dot(m) < 0.0).then(|| (point - q).dot(normal))?,
            (
                Shape::Cylinder {
                    radius,
                    outward: true,
                    ..
                },
                Shape::Cylinder {
                    radius: r,
                    outward: false,
                    ..
                },
            ) => radius - r,
            (
                Shape::Cone {
                    apex,
                    axis,
                    half_angle,
                    outward: true,
                },
                Shape::Cone {
                    apex: q,
                    outward: false,
                    ..
                },
            ) => (q - apex).dot(axis) * half_angle.det_sin(),
            _ => return None,
        };
        let there = self.moved(-apart)?.turned_over();
        (apart > 10.0 * tol.length && there.same_as(o, tol)).then_some(apart)
    }
}

/// A cavity whose walls are all of one thickness.
#[derive(Clone, Debug, PartialEq)]
pub struct Hollow {
    /// How thick they are.
    pub thickness: f64,
    /// Each flat face of the cavity with the outer one behind it, the largest first.
    pub walls: Vec<[usize; 2]>,
    /// The flat faces it is open at: what is left of them round the opening.
    pub open: Vec<usize>,
    /// Its faces, by index.
    pub faces: Vec<usize>,
    /// The outer faces they run beside.
    pub outside: Vec<usize>,
    /// Whether nothing else stands on its faces, or goes through them.
    pub clear: bool,
}

impl Hollow {
    /// It with its faces numbered by `new`.
    #[must_use]
    pub fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Hollow> {
        let all = |faces: &[usize]| faces.iter().map(|&f| new(f)).collect::<Option<Vec<_>>>();
        let pair = |[inner, outer]: &[usize; 2]| Some([new(*inner)?, new(*outer)?]);
        Some(Hollow {
            walls: self.walls.iter().map(pair).collect::<Option<_>>()?,
            open: all(&self.open)?,
            faces: all(&self.faces)?,
            outside: all(&self.outside)?,
            ..self
        })
    }

    /// Whether `f` is one of its faces, or one they run beside.
    #[must_use]
    pub fn has(&self, f: usize) -> bool {
        self.faces.contains(&f) || self.outside.contains(&f)
    }

    /// Whether it is open `up`: at a flat face that falls away into it.
    #[must_use]
    pub fn opens(&self, shell: &Shell, up: Vec3, tol: &Tolerance) -> bool {
        self.open.iter().any(|&f| {
            let falls = || {
                shell
                    .steps(f)
                    .filter(|s| s.beside.is_some_and(|n| self.faces.contains(&n)))
                    .all(|s| shell.rises(f, s, tol) == Some(false))
            };
            matches!(shell.shape(f), Shape::Plane { normal, .. }
                if normal.dot(up) > 0.0 && normal.cross(up).len() <= slack(tol))
                && falls()
        })
    }
}

/// The most thicknesses looked at: those of the largest walls.
const MAX_THICKNESSES: usize = 8;

/// The cavities with walls of one thickness, those with nothing in the way first, the largest
/// before the others.
#[must_use]
pub fn hollows(shell: &Shell, tol: &Tolerance) -> Vec<Hollow> {
    let mut out: Vec<Hollow> = Vec::new();
    for thickness in thicknesses(shell, tol) {
        for found in at(shell, thickness, tol) {
            if !out.iter().any(|h| h.faces == found.faces) {
                out.push(found);
            }
        }
    }
    let area = |h: &Hollow| covered(shell, &h.faces);
    out.sort_by(|a, b| {
        (b.clear.cmp(&a.clear))
            .then(area(b).total_cmp(&area(a)))
            .then(a.faces.cmp(&b.faces))
    });
    out
}

fn covered(shell: &Shell, faces: &[usize]) -> f64 {
    let all = faces.iter().filter_map(|&f| shell.faces.get(f));
    all.map(|f| f.area).sum()
}

/// How thick the part is between its faces that run beside each other, those that cover most
/// first.
fn thicknesses(shell: &Shell, tol: &Tolerance) -> Vec<f64> {
    let mut found: Vec<(f64, f64)> = Vec::new();
    for (i, a) in shell.faces.iter().enumerate() {
        for (j, b) in shell.faces.iter().enumerate() {
            let Some(t) = a.shape.thickness_to(&b.shape, tol) else {
                continue;
            };
            // Each flat pair once.
            let flat = matches!(a.shape, Shape::Plane { .. });
            if (!flat || i < j) && over(shell, i, j) {
                found.push((t, a.area.min(b.area)));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut groups: Vec<(f64, f64, usize)> = Vec::new();
    for (t, area) in found {
        match groups.last_mut() {
            Some((known, most, count)) if t - *known <= 2.0 * tol.length => {
                *most += area;
                *count += 1;
            }
            _ => groups.push((t, area, 1)),
        }
    }
    groups.retain(|(.., count)| *count > 1);
    groups.sort_by(|a, b| b.1.total_cmp(&a.1));
    groups
        .into_iter()
        .take(MAX_THICKNESSES)
        .map(|g| g.0)
        .collect()
}

/// Whether what faces `i` and `j` cover lies over each other at least in part, seen along the
/// first: the boxes about their edges do.
fn over(shell: &Shell, i: usize, j: usize) -> bool {
    let Shape::Plane { normal, .. } = shell.shape(i) else {
        return true;
    };
    let x = normal.any_perp();
    [x, normal.cross(x)].into_iter().all(|d| {
        matches!((shell.reach(&[i], d), shell.reach(&[j], d)),
            (Some([a, b]), Some([c, d])) if a < d && c < b)
    })
}

/// The cavities with walls of `thickness`.
fn at(shell: &Shell, thickness: f64, tol: &Tolerance) -> Vec<Hollow> {
    let wide = Tolerance {
        length: 2.0 * tol.length,
        ..*tol
    };
    let count = shell.faces.len();
    let behind = |f: usize| -> Vec<usize> {
        let Some(there) = shell.shape(f).moved(-thickness).map(Shape::turned_over) else {
            return Vec::new();
        };
        (0..count)
            .filter(|&g| g != f && shell.shape(g).same_as(&there, &wide) && over(shell, f, g))
            .collect()
    };
    let partners: Vec<Vec<usize>> = (0..count).map(behind).collect();
    let paired = |f: usize| partners.get(f).is_some_and(|p| !p.is_empty());
    let mut seen = vec![false; count];
    let mut out = Vec::new();
    for f in 0..count {
        if seen.get(f).copied().unwrap_or(true) || !paired(f) {
            continue;
        }
        let all = going_on(shell, f, &paired);
        for &g in &all {
            if let Some(s) = seen.get_mut(g) {
                *s = true;
            }
        }
        // The two sides of a thin wall that stands in it are behind each other: that is no side
        // of it.
        let beside = |g: &usize| {
            partners
                .get(*g)
                .is_some_and(|p| p.iter().any(|p| !all.contains(p)))
        };
        let skin: Vec<usize> = all.iter().copied().filter(beside).collect();
        out.extend(hollow(shell, thickness, &skin, &partners, tol));
    }
    out
}

/// `f` and the faces that go on from it over those `with` takes, in order.
fn going_on(shell: &Shell, f: usize, with: &dyn Fn(usize) -> bool) -> Vec<usize> {
    let mut all = vec![f];
    let mut next = 0;
    while let Some(&g) = all.get(next) {
        next += 1;
        for n in shell.steps(g).filter_map(|s| s.beside) {
            if with(n) && !all.contains(&n) {
                all.push(n);
            }
        }
    }
    all.sort_unstable();
    all
}

/// The cavity whose faces are `skin`, where they are its inner side.
fn hollow(
    shell: &Shell,
    thickness: f64,
    skin: &[usize],
    partners: &[Vec<usize>],
    tol: &Tolerance,
) -> Option<Hollow> {
    let mut outside: Vec<usize> = skin
        .iter()
        .filter_map(|&f| partners.get(f))
        .flatten()
        .copied()
        .filter(|g| !skin.contains(g))
        .collect();
    outside.sort_unstable();
    outside.dedup();
    if covered(shell, skin) >= covered(shell, &outside) {
        return None;
    }
    // Walls round a floor: where they all run along one direction it is a profile's.
    let flat = |f: &usize| match shell.shape(*f) {
        Shape::Plane { normal, .. } => Some(normal),
        _ => None,
    };
    let round = skin
        .iter()
        .find_map(|&f| shell.shape(f).axis().map(|(_, axis)| axis));
    let ways: Vec<Vec3> = skin.iter().filter_map(flat).collect();
    let across = |n: &Vec3| ways.first().and_then(|a| a.cross(*n).normalized());
    let along = round.or_else(|| ways.iter().find_map(across))?;
    let upright = |f: &usize| {
        let lean = shell.shape(*f).lean(along, tol);
        lean.is_some_and(|l| l.abs() <= slack(tol))
    };
    if skin.iter().all(upright) {
        return None;
    }
    let size = |f: usize| shell.faces.get(f).map_or(0.0, |f| f.area);
    let larger = |a: &usize, b: &usize| size(*a).total_cmp(&size(*b));
    let behind = |f: usize| partners.get(f)?.iter().copied().max_by(larger);
    let mut walls: Vec<[usize; 2]> = skin
        .iter()
        .filter(|f| flat(f).is_some())
        .filter_map(|&f| Some([f, behind(f)?]))
        .collect();
    walls.sort_by(|[a, _], [b, _]| larger(b, a));
    let open = shell.beside(skin);
    // Everything in it lies behind each flat face it is open at.
    let rim = shell.rim(skin);
    let behind = |f: &usize| match shell.shape(*f) {
        Shape::Plane { point, normal } => {
            let past = |p: &Vec3| (*p - point).dot(normal) <= 2.0 * tol.length;
            rim.iter().all(past)
        }
        _ => false,
    };
    Some(Hollow {
        thickness,
        walls,
        clear: open.iter().all(behind),
        open,
        faces: skin.to_vec(),
        outside,
    })
}

#[cfg(test)]
#[path = "hollow_tests.rs"]
pub(crate) mod tests;
