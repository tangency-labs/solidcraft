//! The source's faceted solid: adjacent triangles on one seed plane become one face.
//! Directed source edges retain their subdivisions and material strands at shared vertices.
//!
//! Deviations: no upstream counterpart. No recursion; all walks are source-count bounded.

use cad_geom::simple_region::{proven_simple, simple_region_gap};
use cad_values::profile::{Loop2, Region2};
use solidcore_kernel::math::det;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;

use solidcore_faceted::mesh_reduce::nesting::met_shells;
use solidcore_kernel::curve::curve::Curve;
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::geom::assert_array::labels;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::mass::integrator::properties::no_unsure_region;
use solidcore_kernel::math::Vec3;
use solidcore_kernel::query::poly::{PolyBrep, PolyEdgeId};
use solidcore_kernel::query::poly_properties::poly_brep_compute_volume;
use solidcore_kernel::topology::brep::is_manifold_solid;
use solidcore_kernel::topology::brep::validation::{CheckLevel, check_brep};
use solidcore_kernel::{Brep, FaceId, Result};

use super::geometry::{MeshPlane, normalize};
use super::topology::{self, Face, Region, Side};
use super::{
    MAX_WALL_WORK, MeshReconstruction, ReconstructionError, ReconstructionKind, TriMesh, invalid,
    mesh_size, native,
};

const COPLANAR: f64 = 1e-7;
const INVALID_GEOMETRY: &str = "faceted solid failed geometry validation";
/// The body check's test that an inner shell lies inside its outer shell, in [`labels::BREP`].
const INNER_SHELL_INSIDE: usize = 12;
type Owners = BTreeMap<(u32, u32), usize>;
type Touching = BTreeMap<(u32, u32), Vec<usize>>;
/// The face each triangle is part of, `None` for one that faces the other way: the side of a fold
/// that is gone.
pub(super) type TriangleFaces = Vec<Option<FaceId>>;
type SourceShells = (Vec<Vec<usize>>, Vec<f64>, Vec<Vec<usize>>);
/// Each triangle's planar group, and each group's plane: its unit normal and distance along it.
type Planar = (Vec<Option<usize>>, Vec<(Vec3, f64)>);

fn point(mesh: &TriMesh, i: u32) -> Result<Vec3> {
    mesh.positions
        .get(i as usize)
        .copied()
        .ok_or_else(|| invalid("missing facet vertex"))
}
fn triangle(mesh: &TriMesh, i: usize) -> Result<[u32; 3]> {
    mesh.triangles
        .get(i)
        .copied()
        .ok_or_else(|| invalid("missing facet triangle"))
}
fn corners(mesh: &TriMesh, i: usize) -> Result<[Vec3; 3]> {
    let [a, b, c] = triangle(mesh, i)?;
    Ok([point(mesh, a)?, point(mesh, b)?, point(mesh, c)?])
}
fn sides([a, b, c]: [u32; 3]) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

/// The triangles at each edge of the mesh.
fn edge_uses(mesh: &TriMesh) -> Touching {
    let mut touching = Touching::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        for (a, b) in sides(t) {
            touching.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    touching
}

/// Group the triangles that face one way on one plane, through the edges between them.
fn planar_groups(k: &Kernel, mesh: &TriMesh, touching: &Touching) -> Result<Planar> {
    let mut groups = vec![None; mesh.triangles.len()];
    let mut planes = Vec::new();
    for seed in 0..mesh.triangles.len() {
        if groups.get(seed).copied().flatten().is_some() {
            continue;
        }
        k.check_cancelled("reconstruct mesh")?;
        let [a, b, c] = triangle(mesh, seed)?;
        let (a, b, c) = (point(mesh, a)?, point(mesh, b)?, point(mesh, c)?);
        let n = normalize((b - a).cross(c - a)).ok_or_else(|| invalid("degenerate facet"))?;
        let group = planes.len();
        let distance = n.dot(a);
        planes.push((n, distance));
        *groups
            .get_mut(seed)
            .ok_or_else(|| invalid("missing facet group"))? = Some(group);
        let mut queue = vec![seed];
        while let Some(t) = queue.pop() {
            for (a, b) in sides(triangle(mesh, t)?) {
                for &u in touching.get(&(a.min(b), a.max(b))).into_iter().flatten() {
                    if groups.get(u).copied().flatten().is_some() {
                        continue;
                    }
                    // A coplanar neighbour facing the other way is the far side of a fold,
                    // which `cancel_folds` joins.
                    if coplanar_area(mesh, (n, distance), u)?.is_some_and(|area| area > 0.) {
                        *groups
                            .get_mut(u)
                            .ok_or_else(|| invalid("missing facet group"))? = Some(group);
                        queue.push(u);
                    }
                }
            }
        }
    }
    Ok((groups, planes))
}

/// The number of the face each triangle is part of, the way [`super::FACE_ORDER_VERSION`] counts
/// the faces of the facets of `mesh` with no fold joined.
pub(super) fn numbers(
    k: &Kernel,
    mesh: &TriMesh,
) -> std::result::Result<Vec<u32>, ReconstructionError> {
    let touching = edge_uses(mesh);
    let (mut groups, mut planes) = planar_groups(k, mesh, &touching)?;
    split_touching_loop_groups(k, mesh, &mut groups, &mut planes)?;
    let (_, volumes, triangles) = shells(mesh, &touching, &groups)?;
    let regions = regions(k, mesh, &volumes, &triangles)?;
    Ok(counted(&regions, &triangles, &groups)?)
}

/// Retain the original triangle shell, sharing the source's exact edge topology.
#[cfg(test)]
pub(super) fn build(
    k: &mut Kernel,
    mesh: &TriMesh,
) -> std::result::Result<MeshReconstruction, ReconstructionError> {
    build_traced(k, mesh, Folds::Joined).map(|(made, _)| made)
}

/// What becomes of the two sides of a fold in a flat face.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Folds {
    /// One face, where [`cancel_folds`] proves it.
    Joined,
    /// Two faces on each other.
    Apart,
}

/// [`build`], with the face each triangle is part of.
pub(super) fn build_traced(
    k: &mut Kernel,
    mesh: &TriMesh,
    folds: Folds,
) -> std::result::Result<(MeshReconstruction, TriangleFaces), ReconstructionError> {
    let touching = edge_uses(mesh);
    let mut owner = Owners::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        for side in sides(t) {
            owner.insert(side, i);
        }
    }
    let (mut groups, mut planes) = planar_groups(k, mesh, &touching)?;
    let joined = match folds {
        Folds::Joined => cancel_folds(k, mesh, &touching, &groups, &planes)?,
        Folds::Apart => None,
    };
    split_touching_loop_groups(k, mesh, &mut groups, &mut planes)?;
    // The faces as they are without the join, whose numbers the solid's faces keep.
    let mut apart = None;
    if let Some((mut joined, mut joined_planes)) = joined {
        split_touching_loop_groups(k, mesh, &mut joined, &mut joined_planes)?;
        apart = Some(std::mem::replace(&mut groups, joined));
        planes = joined_planes;
    }
    let mut uses = BTreeMap::<(usize, (u32, u32)), Vec<(u32, u32)>>::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        let g = groups
            .get(i)
            .copied()
            .flatten()
            .ok_or_else(|| invalid("missing facet group"))?;
        for (a, b) in sides(t) {
            uses.entry((g, (a.min(b), a.max(b))))
                .or_default()
                .push((a, b));
        }
    }
    let mut rims = vec![Vec::new(); planes.len()];
    for ((g, _), directed) in uses {
        if let [side] = directed.as_slice() {
            rims.get_mut(g)
                .ok_or_else(|| invalid("missing facet rim"))?
                .push(*side);
        }
    }
    let mut faces = Vec::new();
    let mut polygons = Vec::new();
    for (g, sides) in rims.iter().enumerate() {
        let &(normal, _) = planes
            .get(g)
            .ok_or_else(|| invalid("missing facet plane"))?;
        let loops = face_loops(mesh, sides, &owner, normal)?;
        let outer = loops.first().map_or(&[][..], Vec::as_slice);
        let first = outer
            .first()
            .copied()
            .ok_or_else(|| invalid("empty facet boundary"))?;
        let frame = MeshPlane::from_normal(first, normal)
            .ok_or_else(|| invalid("invalid facet plane"))?
            .frame();
        let domain = native::plane_bounds(&frame, loops.iter().flatten().copied())?;
        let support = plane_support_bounds(
            k,
            &frame,
            domain,
            outer,
            topology::ZONE,
            topology::COINCIDENT,
        );
        let surface = native::plane_surface(&frame, &support);
        polygons.push(loops.clone());
        let mut wires = Vec::new();
        for lp in loops {
            let mut wire = Vec::new();
            for (&a, &b) in lp.iter().zip(lp.iter().cycle().skip(1)).take(lp.len()) {
                wire.push(Side::new(Curve::from(Line::create_line_segment(
                    3, a, b, None,
                )?)));
            }
            wires.push(wire);
        }
        faces.push(Face {
            loops: wires,
            surface,
            domain,
            forward: true,
        });
    }
    let (shells, volumes, triangles) = shells(mesh, &touching, &groups)?;
    let regions = regions(k, mesh, &volumes, &triangles)?;
    let rebuilt = polygonal_volume(k, &polygons, &shells)?;
    let numbers = apart
        .map(|apart| counted(&regions, &triangles, &apart))
        .transpose()?;
    let mut body = topology::build(k, faces, &shells, &regions)?;
    validate(k, &mut body)?;
    no_unsure_region(&body)?;
    let original = mesh.volume();
    if !original.is_finite()
        || original <= 0.
        || !rebuilt.is_finite()
        || rebuilt <= 0.
        || (rebuilt - original).abs() > original.abs() * 1e-6 + COPLANAR * det::powi(mesh.size(), 2)
    {
        return Err(invalid("faceted volume differs from the source mesh").into());
    }
    let list = body.face_list();
    let mut faces = Vec::new();
    for (t, group) in groups.iter().enumerate() {
        let g = group.ok_or_else(|| invalid("missing facet group"))?;
        let [a, b, c] = corners(mesh, t)?;
        let along = planes
            .get(g)
            .is_some_and(|(n, _)| (b - a).cross(c - a).dot(*n) > 0.);
        faces.push(list.get(g).copied().filter(|_| along));
    }
    let face_numbers = numbers.map(|numbers| {
        let named: BTreeSet<_> = faces
            .iter()
            .zip(numbers)
            .filter_map(|(face, number)| Some(((*face)?, number)))
            .collect();
        named.into_iter().collect()
    });
    let made = MeshReconstruction {
        body,
        kind: ReconstructionKind::Faceted,
        face_numbers,
        numbered: ReconstructionKind::Faceted,
        overlapping: false,
        united: None,
    };
    Ok((made, faces))
}

/// The solid's regions: the space outside, and for each outer shell its material and cavities.
fn regions(
    k: &Kernel,
    mesh: &TriMesh,
    volumes: &[f64],
    triangles: &[Vec<usize>],
) -> std::result::Result<Vec<Region>, ReconstructionError> {
    let outer: Vec<_> = volumes
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| (v > 0.).then_some(i))
        .collect();
    let holders = check_crossings(k, mesh, &outer, volumes, triangles)?;
    let cavities = assign_cavities(k, mesh, &outer, volumes, triangles, &holders)?;
    let mut regions = vec![Region {
        void: true,
        shells: outer.clone(),
    }];
    for &o in &outer {
        let inner = cavities
            .get(o)
            .ok_or_else(|| invalid("missing shell cavities"))?;
        let mut list = vec![o];
        list.extend(inner);
        regions.push(Region {
            void: false,
            shells: list,
        });
        for &c in inner {
            regions.push(Region {
                void: true,
                shells: vec![c],
            });
        }
    }
    Ok(regions)
}

/// The number of each triangle's group in the order a record lists the faces
/// ([`super::FACE_ORDER_VERSION`]): shell by shell as the regions list them, each shell's faces in
/// the order of their groups.
fn counted(
    regions: &[Region],
    triangles: &[Vec<usize>],
    groups: &[Option<usize>],
) -> Result<Vec<u32>> {
    let mut places = BTreeMap::new();
    for &shell in regions.iter().flat_map(|region| &region.shells) {
        let shell = triangles.get(shell).into_iter().flatten();
        let faces: BTreeSet<_> = shell
            .filter_map(|&t| groups.get(t).copied().flatten())
            .collect();
        for face in faces {
            let next = places.len();
            places.entry(face).or_insert(next);
        }
    }
    groups
        .iter()
        .map(|group| {
            group
                .and_then(|g| u32::try_from(*places.get(&g)?).ok())
                .ok_or_else(|| invalid("missing facet group"))
        })
        .collect()
}

/// How far a text file with three decimals (in millimetres) moves a coordinate: half a unit in
/// its last place.
const TEXT_DECIMALS_ROUNDING: f64 = 5e-4;

/// How far a text file with six significant digits (`%.6g`, an ASCII STL) moves a coordinate, as
/// a share of the coordinate: half a unit in the sixth digit.
const TEXT_DIGITS_ROUNDING: f64 = 5e-6;

/// Refuse a cavity that crosses an outer shell and lies in no other, whatever the order of the
/// facets. One point of a cavity finds the solid that holds it ([`assign_cavities`]), and one ray
/// from it proves it inside in the body check ([`validate`]): either speaks for the whole cavity
/// only when that solid's shell does not cross it. Returns, for each cavity that some outer shell
/// crosses, the outer shells that hold it whole.
fn check_crossings(
    k: &Kernel,
    mesh: &TriMesh,
    outer: &[usize],
    volumes: &[f64],
    triangles: &[Vec<usize>],
) -> std::result::Result<BTreeMap<usize, BTreeSet<usize>>, ReconstructionError> {
    let cavities: Vec<_> = volumes
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| (v < 0.).then_some(i))
        .collect();
    // A file rounds each coordinate before it is read. The coarsest are text files: three
    // decimals move a coordinate by up to half a thousandth of a millimetre, six significant
    // digits (`%.6g`) by up to 5e-6 of its size. Single precision (a binary STL) moves it by half
    // a unit in its last place, less than either. A corner then moves by at most the root of 3
    // times that, and two facets that touched pass through each other by at most twice as much.
    // The size is that of the two facets' own coordinates: a shell far away does not make a deep
    // crossing a touch.
    let rounding = |wall: &[[f64; 3]; 3], facet: &[[f64; 3]; 3]| {
        let largest = wall
            .iter()
            .chain(facet)
            .flatten()
            .fold(0f64, |m, c| m.max(c.abs()));
        2. * 3f64.sqrt() * TEXT_DECIMALS_ROUNDING.max(TEXT_DIGITS_ROUNDING * largest)
    };
    let met = met_shells(
        &mesh.positions,
        &mesh.triangles,
        triangles,
        &cavities,
        outer,
        rounding,
        || k.check_cancelled("reconstruct mesh").is_err(),
    )?;
    let mut holders = BTreeMap::new();
    for (&cavity, met) in cavities.iter().zip(&met) {
        if !met.values().any(|beside| beside.crosses()) {
            continue;
        }
        // Whether another solid holds it: the side it is on where the two meet says so, or else
        // the side of its first corner.
        let mut holding = BTreeSet::new();
        for &o in outer {
            k.check_cancelled("reconstruct mesh")?;
            let holds = if let Some(beside) = met.get(&o) {
                !beside.outside
            } else {
                let shell = triangles.get(o).map_or(&[][..], Vec::as_slice);
                winding(mesh, shell, first_corner(mesh, triangles, cavity)?)?.abs() > 0.5
            };
            if holds {
                holding.insert(o);
            }
        }
        if holding.is_empty() {
            let label = labels::BREP
                .get(INNER_SHELL_INSIDE)
                .ok_or_else(|| invalid("missing check label"))?;
            let message = label.message.unwrap_or_default();
            return Err(ReconstructionError::FacetedValidity {
                check: INVALID_GEOMETRY,
                detail: Some(format!("{}: {message}: the two shells cross", label.name)),
            });
        }
        holders.insert(cavity, holding);
    }
    Ok(holders)
}

/// The point that speaks for a shell: the first corner of its first triangle.
fn first_corner(mesh: &TriMesh, triangles: &[Vec<usize>], shell: usize) -> Result<Vec3> {
    let i = triangles
        .get(shell)
        .and_then(|ts| ts.first())
        .and_then(|t| mesh.triangles.get(*t))
        .and_then(|t| t.first())
        .copied()
        .ok_or_else(|| invalid("empty cavity"))?;
    point(mesh, i)
}

fn validate(k: &mut Kernel, body: &mut Brep) -> std::result::Result<(), ReconstructionError> {
    let check = check_brep(k, body, CheckLevel::Level0)?;
    if !is_manifold_solid(body)? {
        return Err(ReconstructionError::FacetedValidity {
            check: "rebuilt facets do not form a manifold solid",
            detail: None,
        });
    }
    let (stage, reports) = if !check.pointers.is_passed() || check.assert_valid.is_none() {
        (
            "faceted solid failed topology validation",
            &check.pointer_reports,
        )
    } else if check.assert_valid == Some(false) {
        (INVALID_GEOMETRY, &check.reports)
    } else {
        return Ok(());
    };
    let detail = reports
        .reports()
        .iter()
        .find(|report| !report.ok && !report.is_warning())
        .map(|report| format_validity_failure(body, report));
    Err(ReconstructionError::FacetedValidity {
        check: stage,
        detail,
    })
}

/// The kernel's exact polygonal volume primitive, on the produced face loops. Faceted
/// validity and source-volume acceptance do not integrate thousands of planar surfaces.
fn polygonal_volume(k: &Kernel, faces: &[Vec<Vec<Vec3>>], shells: &[Vec<usize>]) -> Result<f64> {
    let mut poly = PolyBrep::new(k, 5e-7);
    let region = poly.add_region()?;
    let mut vertices = BTreeMap::new();
    let mut uses = BTreeMap::<(usize, usize), Vec<PolyEdgeId>>::new();
    for list in shells {
        let shell = poly.add_shell(region)?;
        for &fi in list {
            let face = poly.add_face(k, shell, 5e-7, None)?;
            for lp in faces
                .get(fi)
                .ok_or_else(|| invalid("missing polygonal facet"))?
            {
                let ploop = poly.start_poly_edge_loop(face)?;
                for (&a, &b) in lp.iter().zip(lp.iter().cycle().skip(1)).take(lp.len()) {
                    let mut at = |p: Vec3| -> Result<_> {
                        let key = (p.x.to_bits(), p.y.to_bits(), p.z.to_bits());
                        if let Some(&v) = vertices.get(&key) {
                            return Ok(v);
                        }
                        let v = poly.add_vertex(k, p, 5e-7)?;
                        let i = vertices.len();
                        vertices.insert(key, (i, v));
                        Ok((i, v))
                    };
                    let (ai, av) = at(a)?;
                    let (bi, _) = at(b)?;
                    let e = poly.add_poly_edge(k, ploop, 5e-7, a, b, av)?;
                    uses.entry((ai.min(bi), ai.max(bi))).or_default().push(e);
                }
                poly.finish_poly_edge_loop(ploop)?;
            }
        }
    }
    for pair in uses.values() {
        poly.link_radials(pair)?;
    }
    poly_brep_compute_volume(k, &mut poly)
}

/// Source triangles, grouped through edges; planar groups cannot cross those components.
fn shells(
    mesh: &TriMesh,
    touching: &BTreeMap<(u32, u32), Vec<usize>>,
    groups: &[Option<usize>],
) -> Result<SourceShells> {
    let mut seen = vec![false; mesh.triangles.len()];
    let (mut shells, mut volumes, mut triangles) = (Vec::new(), Vec::new(), Vec::new());
    for seed in 0..mesh.triangles.len() {
        if seen.get(seed).copied().unwrap_or(true) {
            continue;
        }
        let mut queue = vec![seed];
        let mut faces = BTreeSet::new();
        let mut ts = Vec::new();
        let mut volume = 0.;
        let [start, _, _] = triangle(mesh, seed)?;
        let origin = point(mesh, start)?;
        while let Some(i) = queue.pop() {
            let slot = seen
                .get_mut(i)
                .ok_or_else(|| invalid("missing shell triangle"))?;
            if *slot {
                continue;
            }
            *slot = true;
            let t = triangle(mesh, i)?;
            let [a, b, c] = t;
            volume += (point(mesh, a)? - origin)
                .dot((point(mesh, b)? - origin).cross(point(mesh, c)? - origin))
                / 6.;
            ts.push(i);
            faces.insert(
                groups
                    .get(i)
                    .copied()
                    .flatten()
                    .ok_or_else(|| invalid("missing shell face"))?,
            );
            for (a, b) in sides(t) {
                queue.extend(
                    touching
                        .get(&(a.min(b), a.max(b)))
                        .into_iter()
                        .flatten()
                        .copied(),
                );
            }
        }
        if !volume.is_finite() || volume == 0. {
            return Err(invalid("a closed shell encloses no volume"));
        }
        shells.push(faces.into_iter().collect());
        volumes.push(volume);
        triangles.push(ts);
    }
    Ok((shells, volumes, triangles))
}

/// Axis-aligned box of a closed shell, with a margin far above the winding sum's rounding noise.
struct ShellBox {
    lo: [f64; 3],
    hi: [f64; 3],
    margin: f64,
}

impl ShellBox {
    /// `None` unless the shell is a closed cycle (every directed edge is matched by its reverse), has
    /// finite, moderate coordinates and resolves every vertex: only then is its winding number zero
    /// away from its box, so the filter is certain. Anything else keeps the full winding scan.
    fn of(mesh: &TriMesh, triangles: &[usize]) -> Option<Self> {
        let mut forward = Vec::new();
        let mut backward = Vec::new();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for &i in triangles {
            let t = mesh.triangles.get(i).copied()?;
            for (a, b) in sides(t) {
                forward.push((a, b));
                backward.push((b, a));
            }
            for v in t {
                let p = mesh.positions.get(v as usize)?;
                for (axis, c) in [p.x, p.y, p.z].into_iter().enumerate() {
                    if !c.is_finite() || c.abs() > 1e150 {
                        return None;
                    }
                    *lo.get_mut(axis)? = lo.get(axis)?.min(c);
                    *hi.get_mut(axis)? = hi.get(axis)?.max(c);
                }
            }
        }
        forward.sort_unstable();
        backward.sort_unstable();
        if forward.is_empty() || forward != backward {
            return None;
        }
        let scale = lo
            .iter()
            .zip(&hi)
            .map(|(l, h)| (h - l).max(l.abs()).max(h.abs()))
            .fold(0., f64::max);
        Some(Self {
            lo,
            hi,
            margin: scale * 1e-3,
        })
    }

    /// True only when `q` is certainly outside the shell's box, inflated by the margin.
    fn excludes(&self, q: Vec3) -> bool {
        let c = [q.x, q.y, q.z];
        c.iter()
            .zip(self.lo.iter().zip(&self.hi))
            .any(|(&v, (&l, &h))| v.is_finite() && (v < l - self.margin || v > h + self.margin))
    }
}

/// Put each cavity (negative shell) into the smallest outer shell that winds around its first vertex;
/// equal volumes keep the earliest outer shell. Outer shells are visited by increasing volume then
/// index, so the first containing one is the original choice, and shells whose box excludes the
/// point are skipped: they cannot contain it, so only the winding of the others is evaluated.
fn assign_cavities(
    k: &Kernel,
    mesh: &TriMesh,
    outer: &[usize],
    volumes: &[f64],
    triangles: &[Vec<usize>],
    holders: &BTreeMap<usize, BTreeSet<usize>>,
) -> Result<Vec<Vec<usize>>> {
    let mut cavities = vec![Vec::new(); volumes.len()];
    let size = |o: usize| volumes.get(o).copied().unwrap_or(f64::INFINITY);
    let mut order = outer.to_vec();
    order.sort_by(|&a, &b| size(a).total_cmp(&size(b)).then(a.cmp(&b)));
    // A lone outer shell takes every cavity without any winding, so it needs no box.
    let boxes: Vec<Option<ShellBox>> = order
        .iter()
        .map(|&o| {
            if outer.len() == 1 {
                None
            } else {
                triangles.get(o).and_then(|ts| ShellBox::of(mesh, ts))
            }
        })
        .collect();
    for (i, &v) in volumes.iter().enumerate() {
        if v >= 0. {
            continue;
        }
        let q = first_corner(mesh, triangles, i)?;
        let mut found = None;
        for (visited, (&o, shell_box)) in order.iter().zip(&boxes).enumerate() {
            k.check_cancelled("reconstruct mesh")?;
            let holds = if let Some(known) = holders.get(&i) {
                known.contains(&o)
            } else if shell_box.as_ref().is_some_and(|b| b.excludes(q)) {
                false
            } else {
                outer.len() == 1
                    || winding(mesh, triangles.get(o).map_or(&[], Vec::as_slice), q)?.abs() > 0.5
            };
            if holds {
                found = Some((o, visited));
                break;
            }
        }
        let (o, visited) = found.ok_or_else(|| invalid("a cavity lies in no solid"))?;
        // The full scan observes cancellation once per outer shell.
        for _ in order.iter().skip(visited + 1) {
            k.check_cancelled("reconstruct mesh")?;
        }
        cavities
            .get_mut(o)
            .ok_or_else(|| invalid("missing cavity shell"))?
            .push(i);
    }
    Ok(cavities)
}

/// Bounds for the plane supporting a polygonal face. A transverse outer edge
/// with distinct endpoint zones can establish a width within the kernel's seam
/// tolerance. In that case pad the support while keeping the supplied trim bounds.
#[must_use]
fn plane_support_bounds(
    k: &Kernel,
    frame: &solidcore_kernel::eval::Frame,
    trim: solidcore_kernel::geom::extent2d::Extent2d,
    outer: &[solidcore_kernel::math::Point3],
    endpoint_zone: f64,
    coincidence_tol: f64,
) -> solidcore_kernel::geom::extent2d::Extent2d {
    let seam_tol = solidcore_kernel::geom::tol::context_xsect_tol_3d(
        k,
        None,
        solidcore_kernel::geom::tol::SmallTopoType::NormalSize,
    );
    solidcore_kernel::prism::profile::plane_support_bounds(
        frame,
        trim,
        outer,
        seam_tol,
        endpoint_zone,
        coincidence_tol,
    )
}

/// Describe a failed check on rebuilt facets and identify its face when available.
#[must_use]
fn format_validity_failure(
    body: &Brep,
    report: &solidcore_kernel::geom::assert_array::AssertReport,
) -> String {
    let mut message = format!("{}: {}", report.name, report.format_log_message());
    if let Some(face) = solidcore_kernel::topology::brep::validation::reported_face(report) {
        let _ = write!(message, " (rebuilt face {}", u64::from(face.index()) + 1);
        if let Some(point) =
            solidcore_kernel::topology::face::p4::vertices(body, face, None, false, None)
                .ok()
                .and_then(|vertices| vertices.first().copied())
                .and_then(|vertex| solidcore_kernel::topology::vertex::point(body, vertex).ok())
        {
            let _ = write!(
                message,
                ", boundary vertex ({:.6}, {:.6}, {:.6}) mm",
                point.x, point.y, point.z
            );
        }
        message.push(')');
    }
    message
}

#[cfg(test)]
thread_local! {
    /// (calls, triangles walked) of `winding` on this thread, for the parity and count tests.
    static WINDING_COUNTS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

#[cfg(test)]
#[path = "faceted_cavities_tests.rs"]
mod cavities_tests;

/// The exact solid-angle integral of each planar source triangle, divided by a full sphere.
/// Only shell nesting reads it; the reconstructed faces remain the source's own facets.
fn winding(mesh: &TriMesh, triangles: &[usize], q: Vec3) -> Result<f64> {
    #[cfg(test)]
    WINDING_COUNTS.with(|c| c.set((c.get().0 + 1, c.get().1 + triangles.len())));
    let mut corners = Vec::new();
    for &i in triangles {
        let [a, b, c] = triangle(mesh, i)?;
        corners.push([point(mesh, a)?, point(mesh, b)?, point(mesh, c)?]);
    }
    Ok(solidcore_faceted::mesh_reduce::volume::winding_number(
        corners, q,
    ))
}

/// Follow the strand reached by rotating through this group's incident source triangles.
fn face_loops(
    mesh: &TriMesh,
    sides: &[(u32, u32)],
    owner: &Owners,
    normal: Vec3,
) -> Result<Vec<Vec<Vec3>>> {
    let boundary: BTreeSet<_> = sides.iter().copied().collect();
    let mut used = BTreeSet::new();
    let mut loops = Vec::new();
    for &(start, into) in sides {
        if !used.insert((start, into)) {
            continue;
        }
        let (mut previous, mut current) = (start, into);
        let mut chain = vec![point(mesh, start)?];
        loop {
            chain.push(point(mesh, current)?);
            if chain.len() > sides.len() + 1 {
                return Err(invalid("a planar group's boundary does not close"));
            }
            let mut side = (previous, current);
            let mut next = None;
            for _ in 0..=mesh.triangles.len() {
                let &t = owner
                    .get(&side)
                    .ok_or_else(|| invalid("a facet side has no triangle"))?;
                let third = triangle(mesh, t)?
                    .into_iter()
                    .find(|&v| v != side.0 && v != side.1)
                    .ok_or_else(|| invalid("degenerate facet side"))?;
                if boundary.contains(&(current, third)) {
                    next = Some(third);
                    break;
                }
                side = (third, current);
            }
            let next = next.ok_or_else(|| invalid("a vertex has no way around its triangles"))?;
            used.insert((current, next));
            previous = current;
            if next == start {
                break;
            }
            current = next;
        }
        if chain.len() < 3 {
            return Err(invalid("a planar group's boundary has no loop"));
        }
        loops.push(chain);
    }
    // Measured from the loop's first corner, so its place in the model costs no digits.
    let signed = |lp: &Vec<Vec3>| {
        let origin = lp.first().copied().unwrap_or_default();
        lp.iter()
            .zip(lp.iter().cycle().skip(1))
            .take(lp.len())
            .fold(Vec3::ZERO, |v, (&a, &b)| v + (a - origin).cross(b - origin))
            .dot(normal)
    };
    let outer = loops
        .iter()
        .position(|lp| signed(lp) > 0.)
        .ok_or_else(|| invalid("a planar group's boundary does not enclose it"))?;
    if let Some(index) = outer.checked_sub(1) {
        let (first, remaining) = loops
            .split_first_mut()
            .ok_or_else(|| invalid("a planar group has no boundary loops"))?;
        let outer_loop = remaining
            .get_mut(index)
            .ok_or_else(|| invalid("a planar group is missing its outer boundary loop"))?;
        std::mem::swap(first, outer_loop);
    }
    Ok(loops)
}

/// Twice the signed area of triangle `t` on `plane`, positive when it faces along the plane's
/// normal; `None` when a corner lies off the plane.
fn coplanar_area(mesh: &TriMesh, (n, distance): (Vec3, f64), t: usize) -> Result<Option<f64>> {
    let [p, q, r] = triangle(mesh, t)?;
    let (p, q, r) = (point(mesh, p)?, point(mesh, q)?, point(mesh, r)?);
    let coplanar = [p, q, r]
        .iter()
        .all(|v| (n.dot(*v) - distance).abs() <= COPLANAR);
    Ok(coplanar.then(|| (q - p).cross(r - p).dot(n)))
}

/// Join the planar groups that meet at a fold: neighbours on one plane that face opposite ways.
///
/// Where the two sides of a fold lie on each other they bound nothing, so the surface there is
/// the sum of the triangles' signed areas. That sum has the joined triangles' boundary, whose
/// edges are the ones a single one of them uses. When this boundary is proven one simple region
/// ([`net_region`]) the sum covers the region once and everything else zero times, so the region
/// is the face. Without that proof all the groups that meet at the folds stay as they are: the
/// boundary crosses or touches itself, encloses two regions apart, or has a part too thin.
/// Returns the groups and planes with the joins made, `None` when there are none.
fn cancel_folds(
    k: &Kernel,
    mesh: &TriMesh,
    touching: &BTreeMap<(u32, u32), Vec<usize>>,
    groups: &[Option<usize>],
    planes: &[(Vec3, f64)],
) -> Result<Option<Planar>> {
    let group = |t: usize| {
        groups
            .get(t)
            .copied()
            .flatten()
            .ok_or_else(|| invalid("missing facet group"))
    };
    let plane = |g: usize| {
        planes
            .get(g)
            .copied()
            .ok_or_else(|| invalid("missing facet plane"))
    };
    let mut folds = BTreeMap::<usize, BTreeSet<usize>>::new();
    for incident in touching.values() {
        let &[t, u] = incident.as_slice() else {
            continue;
        };
        let (g, h) = (group(t)?, group(u)?);
        if g == h {
            continue;
        }
        let faces_back = |area: Option<f64>| area.is_some_and(|area| area < 0.);
        if faces_back(coplanar_area(mesh, plane(g)?, u)?)
            || faces_back(coplanar_area(mesh, plane(h)?, t)?)
        {
            folds.entry(g).or_default().insert(h);
            folds.entry(h).or_default().insert(g);
        }
    }
    if folds.is_empty() {
        return Ok(None);
    }
    let mut members = BTreeMap::<usize, Vec<usize>>::new();
    for t in 0..mesh.triangles.len() {
        let g = group(t)?;
        if folds.contains_key(&g) {
            members.entry(g).or_default().push(t);
        }
    }
    let mut seen = BTreeSet::new();
    let mut work = 0usize;
    // Each joined group and the first group of its fold, which takes its triangles.
    let mut into = BTreeMap::<usize, usize>::new();
    let mut joined_planes = BTreeMap::new();
    for &first in folds.keys() {
        if !seen.insert(first) {
            continue;
        }
        k.check_cancelled("reconstruct mesh")?;
        let mut queue = VecDeque::from([first]);
        let mut cluster = Vec::new();
        while let Some(g) = queue.pop_front() {
            cluster.push(g);
            for &h in folds.get(&g).into_iter().flatten() {
                if seen.insert(h) {
                    queue.push_back(h);
                }
            }
        }
        // The plane of the group with the most area: a needle's own plane is the least certain.
        let mut largest = (0., plane(first)?);
        for g in &cluster {
            let own = plane(*g)?;
            let mut area = 0.;
            for &t in members.get(g).into_iter().flatten() {
                area += coplanar_area(mesh, own, t)?.unwrap_or(0.);
            }
            if area > largest.0 {
                largest = (area, own);
            }
        }
        let triangles: Vec<usize> = cluster
            .iter()
            .filter_map(|g| members.get(g))
            .flatten()
            .copied()
            .collect();
        if let Some(plane) = net_region(mesh, &triangles, largest.1, &mut work)? {
            joined_planes.insert(first, plane);
            into.extend(cluster.into_iter().skip(1).map(|g| (g, first)));
        }
    }
    if into.is_empty() {
        return Ok(None);
    }
    // Close the gaps the joined groups leave in the numbering. The first group of a fold has the
    // lowest number of it, so its place is known when the others are read.
    let mut places = Vec::new();
    let mut kept = Vec::new();
    for (g, &plane) in planes.iter().enumerate() {
        let place = if let Some(&first) = into.get(&g) {
            *places
                .get(first)
                .ok_or_else(|| invalid("missing facet group"))?
        } else {
            kept.push(joined_planes.get(&g).copied().unwrap_or(plane));
            kept.len() - 1
        };
        places.push(place);
    }
    let joined = groups
        .iter()
        .map(|slot| slot.and_then(|g| places.get(g).copied()))
        .collect();
    Ok(Some((joined, kept)))
}

/// `plane`, turned to the side the triangles' signed areas add up on, when all of them lie on it
/// and their net boundary is one simple region: closed loops that share no vertex, one outer loop
/// with every other loop a hole in it, all of it [`simple_region_gap`] apart, so the kernel's
/// checks take the face. `None` when any of that is not shown, or past the bound on the pairs of
/// edges compared (`work` counts them over the whole mesh).
fn net_region(
    mesh: &TriMesh,
    triangles: &[usize],
    plane: (Vec3, f64),
    work: &mut usize,
) -> Result<Option<(Vec3, f64)>> {
    let mut total = 0.;
    let mut uses = BTreeMap::<(u32, u32), Vec<(u32, u32)>>::new();
    for &t in triangles {
        let Some(area) = coplanar_area(mesh, plane, t)? else {
            return Ok(None);
        };
        total += area;
        for (a, b) in sides(triangle(mesh, t)?) {
            uses.entry((a.min(b), a.max(b))).or_default().push((a, b));
        }
    }
    let (normal, distance) = if total < 0. {
        (-plane.0, -plane.1)
    } else {
        plane
    };
    let mut next = BTreeMap::new();
    for directed in uses.values() {
        if let &[(a, b)] = directed.as_slice()
            && next.insert(a, b).is_some()
        {
            return Ok(None);
        }
    }
    let pairs = next.len().saturating_mul(next.len());
    if pairs > MAX_WALL_WORK.saturating_sub(*work) {
        return Ok(None);
    }
    *work += pairs;
    let rim = next
        .keys()
        .map(|&v| point(mesh, v))
        .collect::<Result<Vec<_>>>()?;
    // Measured from a corner of the face, so its place in the model costs no digits.
    let Some(frame) = rim
        .first()
        .and_then(|&origin| MeshPlane::from_normal(origin, normal))
    else {
        return Ok(None);
    };
    let mut region = Region2::default();
    let mut outers = 0;
    while let Some((&start, _)) = next.first_key_value() {
        let mut corners = Vec::new();
        let mut current = start;
        while let Some(following) = next.remove(&current) {
            let local = frame.to_local(point(mesh, current)?);
            corners.push(cad_values::Vec2::new(local.x, local.y));
            current = following;
        }
        if current != start {
            return Ok(None);
        }
        let doubled: f64 = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(a, b)| a.x * b.y - a.y * b.x)
            .sum();
        let lp = Loop2::polygon(&corners);
        if doubled > 0. {
            region.outer = lp;
            outers += 1;
        } else {
            region.holes.push(lp);
        }
    }
    let gap = simple_region_gap(mesh_size(&rim));
    Ok((outers == 1 && proven_simple(&region, gap)).then_some((normal, distance)))
}

/// Split any planar triangle group whose boundary has a vertex with out-degree >= 2.
///
/// Two boundary loops of one face (outer boundary touching a hole, or two holes touching each
/// other) share a vertex iff that vertex starts at least two boundary edges of the group. Because
/// an oriented triangle emits at most one outgoing edge from any vertex, two outgoing boundary
/// edges at the same vertex always belong to two distinct triangles `t1 != t2`. Simultaneous
/// two-source BFS from `t1` and `t2` over the group's interior edges partitions the group into
/// strictly smaller edge-connected subgroups until every subgroup has boundary out-degree <= 1
/// everywhere, so no rebuilt face can have loops sharing a vertex (#34774).
fn split_touching_loop_groups(
    k: &Kernel,
    mesh: &TriMesh,
    groups: &mut [Option<usize>],
    planes: &mut Vec<(Vec3, f64)>,
) -> Result<()> {
    let initial_groups = planes.len();
    let mut by_group = vec![Vec::new(); initial_groups];
    for (tri_idx, group) in groups.iter().enumerate() {
        let g = group.ok_or_else(|| invalid("missing facet group"))?;
        by_group
            .get_mut(g)
            .ok_or_else(|| invalid("missing facet group"))?
            .push(tri_idx);
    }
    for (g, tris) in by_group.into_iter().enumerate() {
        k.check_cancelled("reconstruct mesh")?;
        let Some((t1, t2)) = first_pinch_seeds(mesh, &tris)? else {
            continue;
        };
        let plane = *planes
            .get(g)
            .ok_or_else(|| invalid("missing facet plane"))?;
        let mut pending = VecDeque::new();
        pending.push_back((tris, Some((t1, t2))));
        let mut finished = Vec::new();
        while let Some((comp, cached_seeds)) = pending.pop_front() {
            k.check_cancelled("reconstruct mesh")?;
            let seeds = match cached_seeds {
                Some(pair) => Some(pair),
                None => first_pinch_seeds(mesh, &comp)?,
            };
            let Some((seed_a, seed_b)) = seeds else {
                finished.push(comp);
                continue;
            };
            let adj = interior_adjacency(mesh, &comp)?;
            let mut side_of = BTreeMap::<usize, u8>::new();
            let mut queue = VecDeque::new();
            side_of.insert(seed_a, 0);
            side_of.insert(seed_b, 1);
            queue.push_back(seed_a);
            queue.push_back(seed_b);
            while let Some(cur) = queue.pop_front() {
                let Some(&side) = side_of.get(&cur) else {
                    continue;
                };
                for &nxt in adj.get(&cur).into_iter().flatten() {
                    if let std::collections::btree_map::Entry::Vacant(slot) = side_of.entry(nxt) {
                        slot.insert(side);
                        queue.push_back(nxt);
                    }
                }
            }
            let mut side_a = Vec::new();
            let mut side_b = Vec::new();
            for &tri in &comp {
                if side_of.get(&tri).copied() == Some(1) {
                    side_b.push(tri);
                } else {
                    side_a.push(tri);
                }
            }
            if side_a.is_empty() || side_b.is_empty() {
                finished.push(comp);
                continue;
            }
            for piece in connected_subgroups(&side_a, &adj)
                .into_iter()
                .chain(connected_subgroups(&side_b, &adj))
            {
                pending.push_back((piece, None));
            }
        }
        // Keep the first piece on the original group id; give each extra piece a fresh group id.
        for piece in finished.into_iter().skip(1) {
            let new_group = planes.len();
            planes.push(plane);
            for tri in piece {
                *groups
                    .get_mut(tri)
                    .ok_or_else(|| invalid("missing facet group"))? = Some(new_group);
            }
        }
    }
    Ok(())
}

/// Find two distinct triangles in `tris` that each own an outgoing boundary edge from the same
/// vertex, or `None` if every boundary vertex of `tris` has out-degree <= 1.
fn first_pinch_seeds(mesh: &TriMesh, tris: &[usize]) -> Result<Option<(usize, usize)>> {
    let mut edge_uses = BTreeMap::<(u32, u32), Vec<((u32, u32), usize)>>::new();
    for &tri in tris {
        for (a, b) in sides(triangle(mesh, tri)?) {
            edge_uses
                .entry((a.min(b), a.max(b)))
                .or_default()
                .push(((a, b), tri));
        }
    }
    let mut first_out = BTreeMap::<u32, usize>::new();
    for entries in edge_uses.values() {
        if let &[(side, tri)] = entries.as_slice() {
            if let Some(&prev) = first_out.get(&side.0) {
                if prev != tri {
                    return Ok(Some((prev, tri)));
                }
            } else {
                first_out.insert(side.0, tri);
            }
        }
    }
    Ok(None)
}

/// Build the dual adjacency of triangles in `tris` across edges shared inside `tris`.
fn interior_adjacency(mesh: &TriMesh, tris: &[usize]) -> Result<BTreeMap<usize, Vec<usize>>> {
    let mut edge_tris = BTreeMap::<(u32, u32), Vec<usize>>::new();
    for &tri in tris {
        for (a, b) in sides(triangle(mesh, tri)?) {
            edge_tris.entry((a.min(b), a.max(b))).or_default().push(tri);
        }
    }
    let mut adj = BTreeMap::<usize, Vec<usize>>::new();
    for incident in edge_tris.values() {
        if incident.len() < 2 {
            continue;
        }
        for (i, &u) in incident.iter().enumerate() {
            for &v in incident.iter().skip(i + 1) {
                if u != v {
                    adj.entry(u).or_default().push(v);
                    adj.entry(v).or_default().push(u);
                }
            }
        }
    }
    Ok(adj)
}

/// Split `subset` into edge-connected components using `adj`.
fn connected_subgroups(subset: &[usize], adj: &BTreeMap<usize, Vec<usize>>) -> Vec<Vec<usize>> {
    let members: BTreeSet<usize> = subset.iter().copied().collect();
    let mut seen = BTreeSet::new();
    let mut components = Vec::new();
    for &seed in subset {
        if !seen.insert(seed) {
            continue;
        }
        let mut comp = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back(seed);
        while let Some(cur) = queue.pop_front() {
            comp.push(cur);
            for &nxt in adj.get(&cur).into_iter().flatten() {
                if members.contains(&nxt) && seen.insert(nxt) {
                    queue.push_back(nxt);
                }
            }
        }
        components.push(comp);
    }
    components
}

#[cfg(test)]
mod fold_tests {
    use super::*;

    /// Two triangles on one side, (0, 0) to (10, 0), the second folded back over the first: they
    /// leave a face when one lies inside the other but for that side. With the second's third corner
    /// on the first's boundary or beside it the net boundary touches or crosses itself, off the plane
    /// the two are no fold, 1e-5 mm below the first's corner they leave slivers no solid has room for,
    /// and two triangles that meet at one corner only pinch there.
    #[test]
    fn a_fold_leaves_a_face_only_where_its_net_boundary_is_simple() {
        let net = |corner: Vec3, triangles: Vec<[u32; 3]>, facing: f64| {
            let mut mesh = TriMesh {
                positions: vec![
                    Vec3::ZERO,
                    Vec3::new(10., 0., 0.),
                    Vec3::new(5., 8., 0.),
                    corner,
                    Vec3::new(3., 12., 0.),
                    Vec3::new(7., 12., 0.),
                ],
                triangles,
            };
            let all: Vec<_> = (0..mesh.triangles.len()).collect();
            let plane = (Vec3::Z * facing, 0.);
            let here = net_region(&mesh, &all, plane, &mut 0).unwrap();
            // Far from the origin the products of the coordinates hold no square millimetre.
            for p in &mut mesh.positions {
                *p += Vec3::new(261_802_411., 868_228_427., 0.);
            }
            let there = net_region(&mesh, &all, plane, &mut 0).unwrap();
            assert_eq!(here, there, "{corner:?}");
            here
        };
        let up = Some((Vec3::Z, 0.));
        let down = Some((-Vec3::Z, 0.));
        let inside = Vec3::new(5., 2., 0.);
        let fold = vec![[0, 1, 2], [1, 0, 3]];
        let turned = vec![[1, 0, 2], [0, 1, 3]];
        // The face looks the way the larger triangle does, whichever way the plane given looks.
        for facing in [1., -1.] {
            assert_eq!(net(inside, fold.clone(), facing), up);
            assert_eq!(net(inside, turned.clone(), facing), down);
        }
        // The first triangle, 40 mm2, inside the second, 60 mm2.
        let above = Vec3::new(5., 12., 0.);
        assert_eq!(net(above, fold.clone(), 1.), down);
        for (what, corner) in [
            ("a sliver", Vec3::new(5., 8. - 1e-5, 0.)),
            ("on the boundary", Vec3::new(7.5, 4., 0.)),
            ("beside the triangle", Vec3::new(12., 4., 0.)),
            ("off the plane", Vec3::new(5., 2., 1e-3)),
        ] {
            assert_eq!(net(corner, fold.clone(), 1.), None, "{what}");
        }
        assert_eq!(net(inside, vec![[0, 1, 2], [2, 5, 4]], 1.), None, "a pinch");
    }

    /// A fold can leave a strip. One 0.01 mm wide is a face; one 5e-6 mm wide is thinner than the
    /// kernel tells two edges apart (2e-5 mm), and the two sides of the fold stay as they were.
    #[test]
    fn a_fold_leaves_no_face_too_thin_for_the_kernel() {
        for (width, face) in [(0.01, true), (5e-6, false)] {
            let mesh = TriMesh {
                positions: vec![
                    Vec3::ZERO,
                    Vec3::new(10., 0., 0.),
                    Vec3::new(10., width, 0.),
                    Vec3::new(0., width, 0.),
                ],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
            };
            let net = net_region(&mesh, &[0, 1], (Vec3::Z, 0.), &mut 0).unwrap();
            assert_eq!(net.is_some(), face, "{width}");
        }
    }
}
