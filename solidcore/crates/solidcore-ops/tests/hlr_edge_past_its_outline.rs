//! The edge between two pipes, where it goes round behind one of them.
#![allow(clippy::unwrap_used, clippy::disallowed_methods)] // test: closed forms use roots

use solidcore_ops::boolean::boolean;
use solidcore_ops::hlr::{hidden_lines, prepare, Options, Placement, Source, View, Visibility};
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::query::Query;
use solidcore_ops::{session, Body, BooleanOp};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

fn cylinder(plane: &Plane, r: f64, h: f64) -> Body {
    let half = std::f64::consts::PI;
    let outer = Loop2 {
        segs: (0..2)
            .map(|i| Seg2::Arc {
                center: Vec2::ZERO,
                radius: r,
                start: half * f64::from(i),
                sweep: half,
            })
            .collect(),
    };
    let holes = vec![];
    extrude_planar_regions(plane, &[Region2 { outer, holes }], 0., h).unwrap()
}

/// A branch of radius `r` along x on a pipe of radius `R` along z, seen from a corner. The view
/// runs along (-1, 1, -1), so the branch's outlines are where its normal has y = z: the edge between
/// the two is seen up to those points, y = z = +-r / sqrt 2 from the branch's axis, and hidden from
/// there on.
#[test]
fn an_edge_is_hidden_from_the_outline_it_passes_on() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    let (pipe, branch, high) = (18.373, 9.437, 26.873);
    let across = Plane {
        origin: Vec3::new(0., 0., high),
        ..Plane::YZ
    };
    let tee = boolean(
        cylinder(&Plane::XY, pipe, 57.131),
        cylinder(&across, branch, 41.327),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let record = tee.to_record().unwrap().0;
    let options = Options::default();
    let scene = [Placement {
        body: 0,
        rotation: [Vec3::X, Vec3::Y, Vec3::Z],
        translation: Vec3::ZERO,
    }];
    let view = View::new(Vec3::new(-1., 1., -1.), Vec3::Z).unwrap();
    let defs = [prepare(&record, &options).unwrap()];
    let drawing = hidden_lines(&defs, &scene, &view, &options, &|| false).unwrap();
    let query = Query::new(&record);
    let turn = (0.5 * branch * branch).sqrt();
    let mut turns = 0;
    for l in &drawing.lines {
        let Source::Edge { edge, .. } = l.source else {
            continue;
        };
        let on_both = query.edge_points(edge, 0.01).unwrap().iter().all(|(_, p)| {
            (p.x.hypot(p.y) - pipe).abs() < 1e-3 && (p.y.hypot(p.z - high) - branch).abs() < 1e-3
        });
        if !on_both {
            continue;
        }
        for w in l.pieces.windows(2) {
            if (w[0].visibility == Visibility::Visible) == (w[1].visibility == Visibility::Visible)
            {
                continue;
            }
            turns += 1;
            let p = query.edge_at(edge, w[1].t[0]).unwrap().0;
            let off = (p.y.abs() - turn)
                .abs()
                .max(((p.z - high).abs() - turn).abs());
            assert!(off < 1e-4, "edge {edge} turns {off} mm from the outline");
        }
    }
    assert!(turns > 0);
}
