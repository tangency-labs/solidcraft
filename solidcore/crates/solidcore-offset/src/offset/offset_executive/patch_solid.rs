//! A normal sweep of one complete rectangular patch. The parameter box
//! supplies the incidence graph when its normal map is one-to-one.

use crate::error::{EntityRef, Result};
use crate::geom::attribute::{ids, Attribute, Behavior};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::SurfaceKind;
use crate::topology::{edge, face::p2 as face, Brep, EdgeId, FaceId};

/// Gives `new` of `to` a copy of each attribute of `old` of `from` that a copy carries, but
/// its offset role.
pub(in crate::offset) fn inherit(
    from: &Brep,
    old: EntityRef,
    to: &mut Brep,
    new: EntityRef,
) -> Result<()> {
    for (_, a) in from.entity_attributes(old) {
        if a.attribute_id() != ids::OFFSET_ROLE && a.behavior().is_copy() {
            to.add_attribute(new, a.make_copy())?;
        }
    }
    Ok(())
}

fn mark(source: &Brep, f: FaceId, sides: &[EdgeId], made: &mut Brep) -> Result<()> {
    for (i, id) in made.face_list().to_vec().into_iter().enumerate() {
        let target = EntityRef::Face(id);
        if i < 2 {
            inherit(source, EntityRef::Face(f), made, target)?;
        }
        if i != 0 {
            let role = if i == 1 {
                ids::OFFSET_ROLE_COPY
            } else {
                ids::OFFSET_ROLE_EDGE
            };
            made.add_attribute(
                target,
                Attribute::long(ids::OFFSET_ROLE, role, Behavior::Copy),
            )?;
        }
    }
    for (&old, new) in sides.iter().cycle().take(8).zip(made.edge_list().to_vec()) {
        inherit(source, EntityRef::Edge(old), made, EntityRef::Edge(new))?;
    }
    Ok(())
}

pub(super) fn build(k: &mut Kernel, source: &Brep, distance: f64) -> Result<Option<Brep>> {
    let &[f] = source.face_list() else {
        return Ok(None);
    };
    let Some(base) = face::surface(source, f)? else {
        return Ok(None);
    };
    let SurfaceKind::BSpline(net) = base.kind() else {
        return Ok(None);
    };
    let unit = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
    if source.edge_list().len() != 4
        || base.natural_uv_domain_if_built() != unit
        || !solidcore_kernel::intersect::topology_solver::is_exact_rectangle(k, source, f, &unit)?
    {
        return Ok(None);
    }
    let Some(fu) = face::outer_faceuse(source, f)? else {
        return Ok(None);
    };
    // The direct builder creates fresh corners. Let the general construction
    // handle vertex attributes whose copy policy requires source topology.
    if source.vertex_list().iter().any(|&v| {
        source
            .entity_attributes(EntityRef::Vertex(v))
            .into_iter()
            .any(|(_, a)| a.behavior().is_copy())
    }) {
        return Ok(None);
    }
    let d = if source.faceuse(fu)?.orientation == OrientType::Same {
        distance
    } else {
        -distance
    };
    if base.net_is_fitted() || base.procedural_definition().is_some() {
        return Ok(None);
    }
    // Record round trips can spell a polynomial net with explicit unit
    // weights. Removing exactly those weights changes no coefficient.
    let polynomial;
    let patch = if net.is_rational() {
        use crate::nurbs::{b_spline_surface::BSplineSurface, math::NOW, srf_basic};
        let Some(s) = net.gw_nurb() else {
            return Ok(None);
        };
        if !s.rows().flatten().all(|p| p.w == 1.0) {
            return Ok(None);
        }
        let rows = s
            .rows()
            .map(|row| {
                row.iter()
                    .copied()
                    .map(|mut p| {
                        p.w = NOW;
                        p
                    })
                    .collect()
            })
            .collect();
        let unweighted = srf_basic::Surface::new(
            rows,
            s.p(),
            s.q(),
            s.u_knots().to_vec(),
            s.v_knots().to_vec(),
        )?;
        polynomial =
            crate::surface::surface::Surface::from(BSplineSurface::from_nurb(unweighted, false));
        &polynomial
    } else {
        base
    };
    let SurfaceKind::BSpline(net) = patch.kind() else {
        return Ok(None);
    };
    if !super::normal_sweep::injective(k, net, d)? {
        return Ok(None);
    }
    // The exact rectangle check proved that each trim covers a whole side.
    // Identify sides by their constant coordinate, not the loop's start edge.
    let mut sides = [None; 4];
    for &e in source.edge_list() {
        let uses = edge::edgeuses(source, e, None, None)?;
        let mut stored = None;
        for u in uses {
            if let Some(c) = source.edgeuse(u)?.uv_trim_curve.as_ref() {
                stored = Some(c);
                break;
            }
        }
        let Some(trim) = stored else { return Ok(None) };
        let interval = trim.natural_interval();
        let a = trim.evaluate_point(k, interval.min())?;
        let b = trim.evaluate_point(k, interval.max())?;
        let slot = match (a.x, a.y, b.x, b.y) {
            (_, 0.0, _, 0.0) => &mut sides[0],
            (1.0, _, 1.0, _) => &mut sides[1],
            (_, 1.0, _, 1.0) => &mut sides[2],
            (0.0, _, 0.0, _) => &mut sides[3],
            _ => return Ok(None),
        };
        *slot = Some(e);
    }
    let [Some(b), Some(r), Some(t), Some(l)] = sides else {
        return Ok(None);
    };
    let tol = source.tolerance();
    let Some((mut surfaces, edges)) = super::patch_walls::geometry(k, patch, d, tol)? else {
        return Ok(None);
    };
    surfaces[0] = base.clone();
    let mut made = super::brick::build(k, tol, surfaces, edges, d > 0.0)?;
    if !crate::topology::brep::p2::is_manifold_solid(&made)? {
        return Ok(None);
    }
    mark(source, f, &[b, r, t, l], &mut made)?;
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    use super::super::p2::{shell_brep_simple, OffsetOptions, ShellOptions};
    use super::*;
    use crate::nurbs::{
        b_spline_surface::BSplineSurface,
        math::{CPoint, NOW},
    };
    use crate::surface::surface::Surface;
    use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
    use crate::topology::brep_cache::{arena_identity, CacheObject};
    use crate::topology::topology_traverser::Marks;

    #[test]
    fn tagged_corners_survive_on_both_sides() -> Result<()> {
        let mut k = Kernel::default();
        k.fixes.keep_exact_pcurves = true;
        let mut sheet = Brep::new_with_infinite_region()?;
        sheet.set_tolerance(1e-5);
        let rows = [0.0, 120.0].map(|z| {
            [(-20.0, 0.0), (0.0, 4.0), (20.0, 0.0)]
                .map(|(x, y)| CPoint::new(x, y, z, NOW))
                .to_vec()
        });
        let knots = [0.0, 0.0, 1.0, 1.0];
        let net = BSplineSurface::from_data(
            1,
            2,
            1,
            2,
            3,
            5,
            &rows,
            &knots,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )?;
        let mut state = crate::topology::brep::p2::ArenaNotifyState::new(&sheet);
        create_face_from_surface(
            &mut k,
            &mut sheet,
            Some(Surface::from(net)),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            &mut FaceBuildEnv {
                env: &mut state.env(None),
                marks: &mut Marks::default(),
                this_face: &|f| arena_identity(CacheObject::Face(f)),
            },
        )?;
        assert!(build(&mut k, &sheet, 1.0)?.is_some());
        for (i, v) in sheet.vertex_list().to_vec().into_iter().enumerate() {
            sheet.add_attribute(
                EntityRef::Vertex(v),
                Attribute::long(90001 + i as u64, 42, Behavior::Copy),
            )?;
        }
        assert!(build(&mut k, &sheet, 1.0)?.is_none());
        let general = shell_brep_simple(
            &mut k,
            &sheet,
            ShellOptions {
                offset: OffsetOptions {
                    distance: 1.0,
                    extend_convex_edges: true,
                    merge_results: true,
                },
                create_offset_solid: true,
                merge_sheet_side_walls: true,
            },
            &[],
        )?;
        for (i, &source) in sheet.vertex_list().iter().enumerate() {
            let corner = sheet.vertex(source)?.point;
            let mut distances = Vec::new();
            for &v in general.vertex_list() {
                if general
                    .entity_attributes(EntityRef::Vertex(v))
                    .into_iter()
                    .any(|(_, a)| a.attribute_id() == 90001 + i as u64)
                {
                    distances.push((general.vertex(v)?.point - corner).length());
                }
            }
            distances.sort_by(f64::total_cmp);
            assert_eq!(distances.len(), 2);
            assert!(distances[0] < 1e-5 && (distances[1] - 1.0).abs() < 1e-5);
        }
        Ok(())
    }
}
