//! The export mesh's values between kernel-api ([`solidcraft_kernel_api::mesh_export`]) and
//! solidcore-tess: the spec asked converted in, the mesher's report converted out, field for
//! field. Every struct is taken apart whole and every enum matched in full, so a field or case
//! solidcore-tess adds fails to build here instead of being dropped.

use solidcraft_kernel_api::mesh_export as api;

/// kernel-api's spec as solidcore-tess takes it.
pub(crate) fn tess_spec(spec: &api::MeshSpec) -> solidcore_tess::MeshSpec {
    let api::MeshSpec { chord, size, min_angle } = *spec;
    solidcore_tess::MeshSpec { chord, size, min_angle }
}

/// kernel-api's planar-face choice as solidcore-tess takes it.
pub(crate) fn tess_planar(planar: api::PlanarFaces) -> solidcore_tess::PlanarFaces {
    match planar {
        api::PlanarFaces::Shaped => solidcore_tess::PlanarFaces::Shaped,
        api::PlanarFaces::Compact => solidcore_tess::PlanarFaces::Compact,
    }
}

/// kernel-api's face modes as solidcore-tess takes them.
pub(crate) fn tess_faces(faces: api::FaceModes) -> solidcore_tess::FaceModes {
    let curved = match faces.curved {
        api::CurvedFaces::Shaped => solidcore_tess::CurvedFaces::Shaped,
        api::CurvedFaces::Chord => solidcore_tess::CurvedFaces::Chord,
    };
    solidcore_tess::FaceModes { planar: tess_planar(faces.planar), curved }
}

/// solidcore-tess's report as kernel-api's.
pub(crate) fn plan_stats(stats: solidcore_tess::PlanStats) -> api::PlanStats {
    let solidcore_tess::PlanStats {
        planar,
        structured,
        delaunay,
        lenient,
        unmeshed,
        unsampled_edges,
        over_tolerance,
        kept_strict,
        kept_coarse,
        edges_capped,
        averaged_poles,
        unshaped,
    } = stats;
    api::PlanStats {
        planar,
        structured,
        delaunay,
        lenient: lenient.into_iter().map(refused_face).collect(),
        unmeshed: unmeshed.into_iter().map(refused_face).collect(),
        unsampled_edges: unsampled_edges.into_iter().map(refused_edge).collect(),
        over_tolerance: over_tolerance.into_iter().map(over).collect(),
        kept_strict: kept_strict.into_iter().map(refused_edge).collect(),
        kept_coarse: kept_coarse.into_iter().map(refused_edge).collect(),
        edges_capped: edges_capped.into_iter().map(capped).collect(),
        averaged_poles: averaged_poles.into_iter().map(pole).collect(),
        unshaped: unshaped.into_iter().map(short).collect(),
    }
}

fn refused_face(f: solidcore_tess::RefusedFace) -> api::RefusedFace {
    let solidcore_tess::RefusedFace { face, reason } = f;
    api::RefusedFace { face, reason }
}

fn refused_edge(e: solidcore_tess::RefusedEdge) -> api::RefusedEdge {
    let solidcore_tess::RefusedEdge { edge, reason } = e;
    api::RefusedEdge { edge, reason }
}

fn over(o: solidcore_tess::OverTolerance) -> api::OverTolerance {
    let solidcore_tess::OverTolerance { face, sag, unmeasured, tol, within, caps } = o;
    let caps = caps
        .into_iter()
        .map(|c| match c {
            solidcore_tess::Cap::GridThinned { asked, kept } => api::Cap::GridThinned { asked, kept },
            solidcore_tess::Cap::Refine => api::Cap::Refine,
        })
        .collect();
    api::OverTolerance { face, sag, unmeasured, tol, within, caps }
}

fn capped(e: solidcore_tess::CappedEdge) -> api::CappedEdge {
    let solidcore_tess::CappedEdge { edge, cap, sag, excess, tol, within } = e;
    let cap = match cap {
        solidcore_tess::EdgeCap::Nodes => api::EdgeCap::Nodes,
        solidcore_tess::EdgeCap::Depth => api::EdgeCap::Depth,
    };
    api::CappedEdge { edge, cap, sag, excess, tol, within }
}

fn pole(p: solidcore_tess::AveragedPole) -> api::AveragedPole {
    let solidcore_tess::AveragedPole { face, uv, point, reason } = p;
    api::AveragedPole { face, uv, point, reason }
}

fn short(u: solidcore_tess::Unshaped) -> api::Unshaped {
    let solidcore_tess::Unshaped { face, smallest_angle, limits } = u;
    let limits = limits
        .into_iter()
        .map(|l| match l {
            solidcore_tess::ShapeLimit::Points => api::ShapeLimit::Points,
            solidcore_tess::ShapeLimit::Seeds => api::ShapeLimit::Seeds,
            solidcore_tess::ShapeLimit::Rounds => api::ShapeLimit::Rounds,
            solidcore_tess::ShapeLimit::SidesOnNoEdge => api::ShapeLimit::SidesOnNoEdge,
            solidcore_tess::ShapeLimit::EdgeNodes => api::ShapeLimit::EdgeNodes,
            solidcore_tess::ShapeLimit::Crowded => api::ShapeLimit::Crowded,
            solidcore_tess::ShapeLimit::Floor => api::ShapeLimit::Floor,
            solidcore_tess::ShapeLimit::Corner => api::ShapeLimit::Corner,
            solidcore_tess::ShapeLimit::Narrow => api::ShapeLimit::Narrow,
        })
        .collect();
    api::Unshaped { face, smallest_angle, limits }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// kernel-api's default smallest angle is solidcore-tess's, so `MeshSpec::chord` asks the
    /// same mesh in both.
    #[test]
    fn the_default_spec_is_the_meshers() {
        assert_eq!(api::MESH_MIN_ANGLE.to_bits(), solidcore_tess::MESH_MIN_ANGLE.to_bits());
        assert_eq!(tess_spec(&api::MeshSpec::chord(0.01)), solidcore_tess::MeshSpec::chord(0.01));
        assert_eq!(tess_planar(api::PlanarFaces::default()), solidcore_tess::PlanarFaces::default());
    }

    /// Every field of the mesher's report crosses unchanged.
    #[test]
    fn the_report_crosses_field_for_field() {
        let stats = solidcore_tess::PlanStats {
            planar: 1,
            structured: 2,
            delaunay: 3,
            lenient: vec![solidcore_tess::RefusedFace { face: 4, reason: "a".into() }],
            unmeshed: vec![solidcore_tess::RefusedFace { face: 5, reason: "b".into() }],
            unsampled_edges: vec![solidcore_tess::RefusedEdge { edge: 6, reason: "c".into() }],
            over_tolerance: vec![solidcore_tess::OverTolerance {
                face: 7,
                sag: 0.5,
                unmeasured: 8,
                tol: 0.25,
                within: false,
                caps: vec![solidcore_tess::Cap::GridThinned { asked: [9, 10], kept: [11, 12] }, solidcore_tess::Cap::Refine],
            }],
            kept_strict: vec![solidcore_tess::RefusedEdge { edge: 13, reason: "d".into() }],
            kept_coarse: vec![solidcore_tess::RefusedEdge { edge: 17, reason: "f".into() }],
            edges_capped: vec![solidcore_tess::CappedEdge {
                edge: 14,
                cap: solidcore_tess::EdgeCap::Depth,
                sag: 1.5,
                excess: 2.5,
                tol: 0.125,
                within: true,
            }],
            averaged_poles: vec![solidcore_tess::AveragedPole {
                face: 15,
                uv: vec![[0.5, 1.0]],
                point: solidcore_record::Vec3::new(1.0, 2.0, 3.0),
                reason: "e".into(),
            }],
            unshaped: vec![solidcore_tess::Unshaped {
                face: 16,
                smallest_angle: 18.5,
                limits: vec![solidcore_tess::ShapeLimit::Rounds, solidcore_tess::ShapeLimit::Narrow],
            }],
        };
        let api = plan_stats(stats);
        assert_eq!(api.planar, 1);
        assert_eq!(api.structured, 2);
        assert_eq!(api.delaunay, 3);
        assert_eq!(api.lenient, vec![api::RefusedFace { face: 4, reason: "a".into() }]);
        assert_eq!(api.unmeshed, vec![api::RefusedFace { face: 5, reason: "b".into() }]);
        assert_eq!(api.unsampled_edges, vec![api::RefusedEdge { edge: 6, reason: "c".into() }]);
        assert_eq!(
            api.over_tolerance,
            vec![api::OverTolerance {
                face: 7,
                sag: 0.5,
                unmeasured: 8,
                tol: 0.25,
                within: false,
                caps: vec![api::Cap::GridThinned { asked: [9, 10], kept: [11, 12] }, api::Cap::Refine],
            }]
        );
        assert_eq!(api.kept_strict, vec![api::RefusedEdge { edge: 13, reason: "d".into() }]);
        assert_eq!(api.kept_coarse, vec![api::RefusedEdge { edge: 17, reason: "f".into() }]);
        assert_eq!(api.edges_capped, vec![api::CappedEdge { edge: 14, cap: api::EdgeCap::Depth, sag: 1.5, excess: 2.5, tol: 0.125, within: true }]);
        assert_eq!(
            api.averaged_poles,
            vec![api::AveragedPole { face: 15, uv: vec![[0.5, 1.0]], point: solidcore_record::Vec3::new(1.0, 2.0, 3.0), reason: "e".into() }]
        );
        assert_eq!(
            api.unshaped,
            vec![api::Unshaped { face: 16, smallest_angle: 18.5, limits: vec![api::ShapeLimit::Rounds, api::ShapeLimit::Narrow] }]
        );
    }
}
