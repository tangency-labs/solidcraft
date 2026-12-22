//! Shared topology for a rectangular patch, its offset and four ruled walls.
//! Deviations: native indexed construction, no upstream counterpart or recursion.

use crate::curve::curve::Curve;
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::surface::surface::Surface;
use crate::topology::brep::{
    make_topology_from_data, MakeTopologyOptions, TopologyEnv, HEALER_VERSION,
};
use crate::topology::brep_data::{
    BrepData, DataSourceType, EdgeData, EuData, FaceData, FaceuseData, Keyed, LoopData, RegionData,
    ShellData, VertexData,
};
use crate::topology::loopuse::notify_ref;
use crate::topology::topology::NotifyRecords;
use crate::{Result, SolidError};
use solidcore_kernel::Brep;

/// Faces and edges retain input order. Both caps and all walls use increasing
/// coordinates on each side; wall v and the four connectors run base to top.
pub(super) fn build(
    k: &mut Kernel,
    tol: f64,
    surfaces: [Surface; 6],
    edges: [Curve; 12],
    positive: bool,
) -> Result<Brep> {
    if !tol.is_finite() || tol <= 0.0 {
        return Err(SolidError::invalid_input(
            "offset::brick",
            "invalid tolerance",
        ));
    }
    let mut data = BrepData::new(1, DataSourceType::SmLib);
    data.healer_version = HEALER_VERSION;
    data.zone_tol_3d = tol;
    data.approx_tol_3d = tol * 0.5;
    data.start_region = 0;
    data.num_regions = 2;
    let mut key = 0;
    let mut next_key = || {
        key += 1;
        ObjectKey(key)
    };

    // The void sees the outward normals. For positive thickness, wall u cross v
    // points out on bottom and right, in on top and left.
    let outward = [
        !positive, positive, positive, positive, !positive, !positive,
    ];
    for (shell, void) in [(0, true), (1, false)] {
        data.regions.push(RegionData {
            start_shell: shell,
            num_shells: 1,
            is_void: i32::from(void),
            ..RegionData::zeroed()
        });
        data.shells.push(ShellData {
            shell_type: 0,
            faceuse_start: 6 * shell,
            num_faceuses: 6,
            ..ShellData::zeroed()
        });
        for (face, natural) in (0..).zip(outward) {
            data.faceuses.push(FaceuseData {
                face,
                orientation: i32::from(natural == void),
                ..FaceuseData::zeroed()
            });
        }
    }

    // The connectors give corners 00, 10, 11, 01 on each cap.
    for t in [0.0, 1.0] {
        for connector in edges.iter().skip(8) {
            data.vertices.push(VertexData {
                point: connector.evaluate_point(k, t)?,
                zone_tol_3d: tol,
                ..VertexData::zeroed()
            });
        }
    }

    // Each row lists the bottom, right, top and left edges in *local* UV.
    let boundaries = [
        [0, 1, 2, 3],
        [4, 5, 6, 7],
        [0, 9, 4, 8],
        [1, 10, 5, 9],
        [2, 10, 6, 11],
        [3, 11, 7, 8],
    ];
    let sides = [
        (true, (0.0, 0.0), (1.0, 0.0)),
        (true, (1.0, 0.0), (1.0, 1.0)),
        (false, (0.0, 1.0), (1.0, 1.0)),
        (false, (0.0, 0.0), (0.0, 1.0)),
    ];
    for (face, (object, boundary)) in (0..).zip(surfaces.into_iter().zip(boundaries)) {
        data.surfaces.push(Keyed {
            key: next_key(),
            object,
        });
        data.faces.push(FaceData {
            zone_tol_3d: tol,
            surface: face,
            start_loop: face,
            num_loops: 1,
            uv_domain: Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            rectangular_trim: 0,
            ..FaceData::zeroed()
        });
        data.loops.push(LoopData {
            loop_type: 0,
            start_eu: 4 * face,
            num_eu: 4,
            ..LoopData::zeroed()
        });
        // Only traversal reverses. The trim always uses the 3D edge's t.
        for (side, (edge, (same, a, b))) in (0..).zip(boundary.into_iter().zip(sides)) {
            let pw = [
                CPoint::new(a.0, a.1, NOZ, NOW),
                CPoint::new(b.0, b.1, NOZ, NOW),
            ];
            let uv = BSplineCurve::from_data(2, 1, 3, 1, &pw, &[0.0, 0.0, 1.0, 1.0])?;
            data.uv_curves.push(Keyed {
                key: next_key(),
                object: Curve::from(uv),
            });
            data.edgeuses.push(EuData {
                eu_type: 0,
                edge,
                loop_: face,
                orientation: i32::from(same),
                uv_curve: 4 * face + side,
                ..EuData::zeroed()
            });
        }
    }

    let endpoints = [
        (0, 1),
        (1, 2),
        (3, 2),
        (0, 3),
        (4, 5),
        (5, 6),
        (7, 6),
        (4, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    for (curve, (object, (start_vertex, end_vertex))) in (0..).zip(edges.into_iter().zip(endpoints))
    {
        // A negative primary index -(i+1) selects the mate of use i, so the
        // primary always follows the supplied curve from start to end.
        let (i, eu) = (0_i64..)
            .zip(&data.edgeuses)
            .find(|(_, eu)| eu.edge == curve)
            .ok_or(SolidError::invalid_input("offset::brick", "unused edge"))?;
        data.edges.push(EdgeData {
            zone_tol_3d: tol,
            interval: Extent1d::from_raw(0.0, 1.0),
            curve,
            start_vertex,
            end_vertex,
            prim_eu: if eu.orientation != 0 { i } else { -i - 1 },
            ..EdgeData::zeroed()
        });
        data.curves_3d.push(Keyed {
            key: next_key(),
            object,
        });
    }

    let mut body = Brep::new_with_infinite_region()?;
    let mut attributes = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &notify_ref,
        records: &mut records,
        next_key: key + 1,
    };
    make_topology_from_data(
        k,
        &mut body,
        &mut data,
        &mut env,
        MakeTopologyOptions {
            force_same_tol: true,
            healer_enabled: false,
            add_analytics: false,
            ..MakeTopologyOptions::default()
        },
    )?;
    body.refresh_cached_topology();
    Ok(body)
}
