//! Regression tests for caller continuations behind unavailable rollover calls.
use super::*;
use crate::blend::fillet_geom::p1::CornerLookup;
use crate::blend::fillet_geom::p1::{FilletEdge, FilletEdgeuse, FilletGeom};
use crate::blend::fillet_geom::p3::SplitCorners;
use crate::blend::fillet_solver::p1::FilletSolver;
use crate::curve::curve::p2::OwnerChange;
use crate::curve::line::Line;
use crate::geom::attribute::ObjectKey;
use crate::geom::extent1d::Extent1d;
use crate::geom::object::ObjectRef;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::plane::Plane;
use crate::topology::{
    Edgeuse, EdgeuseOwner, Faceuse, Loopuse, ShellId, Vertexuse, VertexuseOwner,
};

fn plane() -> Surface {
    Plane::from_normal(Point3::ZERO, Vec3::Z).into()
}
fn rail(k: &Kernel, fb: &mut FilletBrep, ends: &[f64], unknown: bool) -> EdgeId {
    let a = fb.brep_mut().add_vertex(Point3::ZERO).unwrap();
    let b = fb.brep_mut().add_vertex(Vec3::X).unwrap();
    for (v, corner) in [(a, 41), (b, 42)] {
        let mut rec = FilletVertex::new(k, Some(FilletCornerId(corner)));
        rec.set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
        fb.insert_fillet_vertex(v, rec);
    }
    let e = fb.brep_mut().add_edge(a, b).unwrap();
    fb.brep_mut().edge_mut(e).unwrap().curve =
        Some(Line::from_points(Point3::ZERO, Vec3::X, 3).into());
    let mut eus = Vec::new();
    for v in [a, b] {
        let vu = fb
            .brep_mut()
            .add_vertexuse_record(Vertexuse {
                vertex: Some(v),
                ..Vertexuse::default()
            })
            .unwrap();
        fb.brep_mut().vertex_mut(v).unwrap().vertexuses.push(vu);
        let eu = fb
            .brep_mut()
            .add_edgeuse_record(Edgeuse {
                edge: Some(e),
                vertexuse: Some(vu),
                orientation: if v == a {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                },
                uv_trim_curve: Some(Line::from_points(Point3::ZERO, Vec3::X, 2).into()),
                ..Edgeuse::default()
            })
            .unwrap();
        fb.brep_mut().vertexuse_mut(vu).unwrap().owner = VertexuseOwner::Edgeuse(Some(eu));
        fb.insert_fillet_edgeuse(eu, FilletEdgeuse::default());
        eus.push(eu);
    }
    fb.brep_mut().edge_mut(e).unwrap().edgeuses = eus.clone();
    let mut rec = FilletEdge::with_corner(None);
    rec.set_original_face(Some(FaceId::from_index(0)));
    let mut cc = CurveClassification::new(k);
    cc.set_size(k, ends.len()).unwrap();
    let mut prev = 0.0;
    for (i, &end) in ends.iter().enumerate() {
        let ivl = cc.at_mut(i).unwrap();
        ivl.interval.set_min_max(prev, end).unwrap();
        prev = end;
        if !unknown {
            ivl.mid.set_class_object(
                PointClassType::Face,
                Some(EntityRef::Face(FaceId::from_index(0))),
            );
        }
    }
    rec.set_indexed_curve_class(Some(&cc)).unwrap();
    fb.insert_fillet_edge(e, rec);
    e
}
#[derive(Default)]
struct Owners {
    notifications: Vec<OwnerChange>,
}
impl RolloverOwnership for Owners {
    fn edge_owner(&self, edge: EdgeId) -> Result<(ObjectRef, Option<ObjectRef>)> {
        Ok((
            ObjectRef {
                type_code: crate::geom::assert_array::labels::EDGE_TYPE,
                key: ObjectKey(10000 + u64::from(edge.index())),
            },
            None,
        ))
    }
    fn owner_changed(&mut self, _: &mut Curve, change: OwnerChange) -> Result<()> {
        self.notifications.push(change);
        Ok(())
    }
}
struct Fixture {
    k: Kernel,
    solver: FilletSolver,
    fb: FilletBrep,
    target: Brep,
    geom: FilletGeomId,
    side: EdgeId,
    owners: Owners,
    corners: TestCorners,
}

/// The corner store of the fixture: every corner has type `.0` (`None`: never asked); a
/// blend corner (`NByTwo`) is one closed blend meeting itself.
struct TestCorners(Option<FilletCornerType>);

impl SplitCorners for TestCorners {
    fn corner_of_vertex(&self, _: VertexId) -> Option<FilletCornerId> {
        None
    }
    fn lookup(&self) -> CornerLookup<'_> {
        CornerLookup::default()
    }
    fn corner_mut(
        &mut self,
        _: FilletCornerId,
    ) -> Result<&mut crate::blend::fillet_corner::p3::FilletCorner> {
        Err(SolidError::sm_err("no corner"))
    }
    fn corner_type(&self, _: FilletCornerId) -> Result<FilletCornerType> {
        Ok(self.0.expect("the corner type is not asked"))
    }
    fn meets_itself(&self, id: FilletCornerId) -> Result<bool> {
        Ok(self.corner_type(id)? == FilletCornerType::NByTwo)
    }
}

impl Fixture {
    fn new(ends: [&[f64]; 2], unknown: bool) -> Self {
        let k = Kernel::default();
        let mut solver = FilletSolver::new(1e-5, 1e-3, 0.017);
        let mut target = Brep::new();
        let mut faces = Vec::new();
        for _ in 0..2 {
            let mut f = crate::topology::Face::new(ShellId::from_index(0));
            f.surface = Some(plane());
            faces.push(target.add_face_record(f).unwrap());
        }
        let a = target.add_vertex(Point3::ZERO).unwrap();
        let b = target.add_vertex(Vec3::Y).unwrap();
        let side = target.add_edge(a, b).unwrap();
        for face in faces {
            let fu = target
                .add_faceuse_record(Faceuse {
                    face: Some(face),
                    ..Faceuse::default()
                })
                .unwrap();
            let lu = target
                .add_loopuse_record(Loopuse {
                    faceuse: Some(fu),
                    ..Loopuse::default()
                })
                .unwrap();
            let eu = target
                .add_edgeuse_record(Edgeuse {
                    edge: Some(side),
                    owner: EdgeuseOwner::Loopuse(Some(lu)),
                    ..Edgeuse::default()
                })
                .unwrap();
            target.edge_mut(side).unwrap().edgeuses.push(eu);
        }
        let mut fb = FilletBrep::new();
        let mut geom = FilletGeom::new(&k, None, FilletGeomType::Default).unwrap();
        for (i, e) in ends.iter().enumerate() {
            let r = rail(&k, &mut fb, e, unknown);
            geom.set_rail(i, Some(r));
            solver.surfaces[i] = Some(OffsetSurfaceSlot {
                key: 20 + i as u64,
                surface: OffsetSurface::new(
                    &k,
                    0.25 + i as f64 * 0.25,
                    plane(),
                    SurfaceId::Face(FaceId::from_index(0)),
                    crate::surface::offset_surface::SS_UNKNOWN,
                )
                .unwrap(),
            });
        }
        geom.set_fillet_surface(Some(plane()));
        let geom = fb.add_geom(geom);
        solver.edgeuses[0] = Some(EdgeuseId::from_index(0));
        Self {
            k,
            solver,
            fb,
            target,
            geom,
            side,
            owners: Owners::default(),
            corners: TestCorners(None),
        }
    }
    fn context(&mut self) -> Recovery<'_> {
        Recovery {
            solver: &mut self.solver,
            k: &self.k,
            target: &mut self.target,
            fillets: &mut self.fb,
            corners: &mut self.corners,
            ownership: &mut self.owners,
        }
    }
}

/// Where `Script` records a `cross_sections` call: always in `sections`, and also in
/// `calls` only for the tests whose exact log names it
#[derive(Default)]
enum SectionLog {
    #[default]
    Apart,
    Calls,
}

/// What each piece `Script` makes in a split ends on: an ordinary end, or a grid Join still
/// waiting for its rollover (kept in `far_ends`)
#[derive(Default)]
enum FarEnd {
    #[default]
    Ordinary,
    PendingJoin,
}

#[derive(Default)]
struct Script {
    calls: Vec<String>,
    side: Option<EdgeId>,
    tangent: bool,
    corner: bool,
    stalled: bool,
    fail: Option<&'static str>,
    find_count: usize,
    /// The status `corner_vertex` leaves the end in (`Processed` where `None`)
    corner_status: Option<FilStatus>,
    /// The start of the effective UV curve each side search was given
    uv_seen: Vec<Point3>,
    /// The geometries `cross_sections` was asked for, kept apart from `calls`
    sections: Vec<FilletGeomId>,
    /// Whether `cross_sections` is also logged in `calls`
    section_log: SectionLog,
    /// What each piece a split makes ends on
    far_end: FarEnd,
    far_ends: Vec<VertexId>,
    /// The side search that meets `side` (the first where `None`)
    hit_on: Option<usize>,
    /// A side search that meets `side` at the start of its rail's last interval
    final_hit_on: Option<usize>,
    /// The guesses `rail_x_edge` was given, in order
    guesses: Vec<Point3>,
}
impl Script {
    fn call(&mut self, name: &'static str) -> Result<()> {
        self.calls.push(name.into());
        self.outcome(name)
    }
    fn outcome(&self, name: &'static str) -> Result<()> {
        if self.fail == Some(name) {
            Err(SolidError::sm_err("regression"))
        } else {
            Ok(())
        }
    }
}
impl RecoveryOps for Script {
    fn full(&mut self, c: &mut Recovery<'_>, g: FilletGeomId, which: usize) -> Result<()> {
        self.calls.push(format!("full{which}"));
        c.fillets.geom_mut(g)?.need_split = true;
        if which == 1 && self.fail == Some("full1") {
            return Err(SolidError::sm_err("regression"));
        }
        Ok(())
    }
    fn convex(
        &mut self,
        _: &mut Recovery<'_>,
        _: EdgeuseId,
        samples: u64,
        step_off: bool,
        tolerance: f64,
    ) -> Result<bool> {
        assert_eq!((samples, step_off, tolerance), (10, false, 0.0));
        self.call("convex")?;
        Ok(true)
    }
    fn find_side(&mut self, c: &mut Recovery<'_>, s: SideSearch<'_>) -> Result<SideHit> {
        self.calls.push(format!("find{}", *s.index));
        let uv = s.original_uv_curve;
        self.uv_seen
            .push(uv.evaluate_point(c.k, uv.natural_interval().min())?);
        assert_eq!(s.tangency_tolerance, 0.017);
        assert_eq!(s.classification.size(), 2);
        self.find_count += 1;
        if self.stalled {
            *s.corner_edgeuse = Some(EdgeuseId::from_index(0));
            return Ok(SideHit::default());
        }
        if self.final_hit_on == Some(self.find_count) {
            *s.index = 1;
            return Ok(SideHit {
                edge: self.side,
                tangent: self.tangent,
                trim: false,
                opposite_normals: true,
            });
        }
        if self.find_count == self.hit_on.unwrap_or(1) {
            if self.corner {
                *s.corner_edgeuse = Some(EdgeuseId::from_index(0));
                *s.corner_vertex = Some(VertexId::from_index(1));
            }
            Ok(SideHit {
                edge: self.side,
                tangent: self.tangent,
                trim: false,
                opposite_normals: true,
            })
        } else {
            *s.index = 1;
            *s.corner_edgeuse = None;
            *s.corner_vertex = None;
            Ok(SideHit::default())
        }
    }
    fn topology_split(&mut self, c: &mut Recovery<'_>, g: FilletGeomId) -> Result<FilletGeomId> {
        self.call("split_geom")?;
        let mut geom = c.fillets.geom(g)?.clone();
        // as the real split's new geometry (`new_solver_fillet_geom`): no centre line and no
        // surface, which only the walk gives it (traced again, or the round's restored)
        geom.center_line_curve = None;
        geom.set_fillet_surface(None);
        for which in 0..2 {
            let original = c.fillets.geom(g)?.rail(which).unwrap();
            let split = c.end(original)?;
            let new = rail(c.k, c.fillets, &[1.0], false);
            let start = c.start(new)?;
            let eu = eu::primary_edgeuse(c.fillets.brep(), new)?.unwrap();
            let vu = c.fillets.brep().edgeuse(eu)?.vertexuse.unwrap();
            c.fillets
                .brep_mut()
                .vertex_mut(start)?
                .vertexuses
                .retain(|v| *v != vu);
            c.fillets.brep_mut().vertex_mut(split)?.vertexuses.push(vu);
            c.fillets.brep_mut().vertexuse_mut(vu)?.vertex = Some(split);
            c.fillets.brep_mut().edge_mut(new)?.vertices[0] = split;
            if matches!(self.far_end, FarEnd::PendingJoin) {
                let far = c.end(new)?;
                c.fillets.fillet_vertex_mut(far)?.awaits_grid_rollover = true;
                self.far_ends.push(far);
            }
            geom.set_rail(which, Some(new));
        }
        let id = c.fillets.add_geom(geom);
        Ok(id)
    }
    fn split_rail(
        &mut self,
        c: &mut Recovery<'_>,
        _: FilletGeomId,
        _: EdgeId,
    ) -> Result<(VertexId, EdgeId)> {
        self.call("split_rail")?;
        let e = rail(c.k, c.fillets, &[1.0], false);
        Ok((c.start(e)?, e))
    }
    fn rail_x_edge(
        &mut self,
        _: &mut Recovery<'_>,
        _: VertexId,
        _: FilletGeomId,
        _: usize,
        _: EdgeId,
        _: EdgeId,
        guess: Option<Point3>,
    ) -> Result<()> {
        assert!(guess.is_some());
        self.guesses.extend(guess);
        self.call("rail_x_edge")
    }
    fn copy_offset(
        &mut self,
        _k: &Kernel,
        offset: &OffsetSurface,
    ) -> (Option<OffsetSurface>, Result<()>) {
        (Some(offset.clone()), self.call("copy_offset"))
    }
    fn cliff(
        &mut self,
        _: &mut Recovery<'_>,
        _: FilletGeomId,
        _: EdgeId,
        _: EdgeId,
        _: Option<FaceId>,
        _: bool,
        extension: f64,
    ) -> Result<Option<FilletGeomId>> {
        assert_eq!(extension, 0.25);
        self.call("cliff")?;
        Ok(Some(FilletGeomId(999)))
    }
    fn make_edge(
        &mut self,
        _: &Kernel,
        fb: &mut FilletBrep,
        start: VertexId,
        end: VertexId,
    ) -> Result<EdgeId> {
        self.call("make_edge")?;
        if self.corner {
            assert_eq!(fb.fillet_vertex(start)?.status(), FilStatus::Processed);
            assert_eq!(fb.brep().vertex(start)?.tolerance, 0.0);
        }
        let edge = fb.new_fillet_edge(start, end, None)?;
        for vertex in [start, end] {
            let vu = fb.brep_mut().add_vertexuse_record(Vertexuse {
                vertex: Some(vertex),
                ..Vertexuse::default()
            })?;
            fb.brep_mut().vertex_mut(vertex)?.vertexuses.push(vu);
            let eu = fb.brep_mut().add_edgeuse_record(Edgeuse {
                edge: Some(edge),
                vertexuse: Some(vu),
                orientation: if vertex == start {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                },
                ..Edgeuse::default()
            })?;
            fb.brep_mut().edge_mut(edge)?.edgeuses.push(eu);
            fb.insert_fillet_edgeuse(eu, FilletEdgeuse::default());
        }
        Ok(edge)
    }

    fn corner_vertex(&mut self, c: &mut Recovery<'_>, v: VertexId, _: FilletGeomId) -> Result<()> {
        assert_eq!(c.fillets.fillet_vertex(v)?.status(), FilStatus::Unprocessed);
        self.call("corner")?;
        // as `CalcRailIntEdgeuse` leaves the end it solved, or found no side edge for
        c.fillets
            .fillet_vertex_mut(v)?
            .set_status(self.corner_status.unwrap_or(FilStatus::Processed));
        Ok(())
    }
    fn recalc(
        &mut self,
        c: &mut Recovery<'_>,
        g: FilletGeomId,
        analytic: bool,
        direction: Option<Vec3>,
    ) -> Result<()> {
        assert!(!analytic);
        assert!(direction.is_some());
        assert!(c.fillets.geom(g)?.fillet_surface(None)?.is_none());
        self.call("recalc")?;
        c.fillets.geom_mut(g)?.set_fillet_surface(Some(plane()));
        Ok(())
    }
    fn support(
        &mut self,
        _: &mut Recovery<'_>,
        _: EdgeId,
        _: FilletGeomId,
        approx: f64,
        angle: f64,
    ) -> Result<()> {
        assert_eq!((approx, angle), (1e-5, 1e-3));
        self.call("support")
    }
    fn trim_rails(&mut self, _: &mut Recovery<'_>, _: FilletGeomId) -> Result<()> {
        self.call("trim")
    }
    fn cross_sections(&mut self, _: &mut Recovery<'_>, g: FilletGeomId) -> Result<()> {
        self.sections.push(g);
        match self.section_log {
            SectionLog::Calls => self.call("cross_sections"),
            SectionLog::Apart => self.outcome("cross_sections"),
        }
    }
    fn tangent(&mut self, _: &mut Recovery<'_>, _: EdgeId, _: Point3) -> Result<bool> {
        self.call("tangent")?;
        Ok(true)
    }
}

#[test]
fn both_full_rollovers_execute_in_order_and_preserve_first_mutation_on_error() {
    let mut f = Fixture::new([&[1.0], &[1.0]], true);
    let id = f.geom;
    let mut script = Script {
        fail: Some("full1"),
        ..Script::default()
    };
    let mut adjusted = vec![FilletCornerId(9)];
    f.corners = TestCorners(Some(FilletCornerType::NByTwo));
    assert!(f.context().process(id, &mut adjusted, &mut script).is_err());
    assert_eq!(script.calls, ["full0", "full1"]);
    assert!(f.fb.geom(id).unwrap().need_split);
    assert_eq!(adjusted, [FilletCornerId(9)]);
}
#[test]
fn failed_first_full_rollover_stops_before_second() {
    struct Failing;
    impl RecoveryOps for Failing {
        fn full(&mut self, _: &mut Recovery<'_>, _: FilletGeomId, which: usize) -> Result<()> {
            assert_eq!(which, 0);
            Err(SolidError::sm_err("first"))
        }
    }
    let mut f = Fixture::new([&[1.0], &[1.0]], true);
    let id = f.geom;
    f.corners = TestCorners(Some(FilletCornerType::NByTwo));
    assert_eq!(
        f.context().process(id, &mut vec![], &mut Failing),
        Err(SolidError::sm_err("first"))
    );
}
#[test]
fn tangent_split_rebuilds_both_segments_and_restores_offset_identity_and_orientation() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let expected_new_geom = FilletGeomId(f.fb.geoms().len() as u32);
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        ..Script::default()
    };
    let mut adjusted = vec![FilletCornerId(41), FilletCornerId(41)];
    f.context().process(id, &mut adjusted, &mut script).unwrap();
    assert_eq!(
        script.calls,
        [
            "convex",
            "find0",
            "split_geom",
            "copy_offset",
            "rail_x_edge",
            // #15767: both rail starts are unmated ends at corner 41, each on its own side
            // edge; the second is solved again from the first's ball after the roll-over
            "corner",
            "corner",
            "recalc",
            "trim",
            "find1",
            "tangent",
            "rail_x_edge",
            "recalc",
            "trim"
        ]
    );
    assert_eq!(f.solver.orientations, [1.0, 1.0]);
    assert_eq!(f.solver.surfaces[0].as_ref().unwrap().key, 20);
    assert_eq!(f.solver.fillet_geoms.last(), Some(&expected_new_geom));
    assert!(f.fb.geom(expected_new_geom).is_ok());
    assert_eq!(
        adjusted,
        [FilletCornerId(41), FilletCornerId(41), FilletCornerId(42)]
    );
    assert_eq!(
        f.fb.geom(id).unwrap().geom_type,
        FilletGeomType::TangentRollover
    );
}
/// #15767: a rolled rail end that finds no side edge (`NoIntRailEu`) does not seed the other
/// unmated end at the corner: that end keeps its point from before the roll-over and is not
/// solved again (one `corner`, where a solved end gives two).
#[test]
fn a_rolled_end_without_a_side_edge_does_not_seed_the_other_end() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        corner_status: Some(FilStatus::NoIntRailEu),
        ..Script::default()
    };
    let mut adjusted = vec![FilletCornerId(41), FilletCornerId(41)];
    f.context().process(id, &mut adjusted, &mut script).unwrap();
    assert_eq!(
        script.calls.iter().filter(|c| *c == "corner").count(),
        1,
        "{:?}",
        script.calls
    );
}
/// #15767: a rail end with a mate at the corner is solved once (its mate is reset by the
/// mate's own solve), as upstream: only an unmated end leaves the other rail's end to be
/// solved again.
#[test]
fn tangent_split_solves_a_mated_rail_end_once() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let ends: Vec<VertexId> = (0..2)
        .map(|which| {
            let rail = f.fb.geom(id).unwrap().rail(which).unwrap();
            f.fb.brep().edge(rail).unwrap().vertices[0]
        })
        .collect();
    f.fb.fillet_vertex_mut(ends[0])
        .unwrap()
        .set_mate(0, Some(ends[1]));
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        ..Script::default()
    };
    let mut adjusted = vec![FilletCornerId(41), FilletCornerId(41)];
    f.context().process(id, &mut adjusted, &mut script).unwrap();
    assert_eq!(
        script.calls,
        [
            "convex",
            "find0",
            "split_geom",
            "copy_offset",
            "rail_x_edge",
            "corner",
            "recalc",
            "trim",
            "find1",
            "tangent",
            "rail_x_edge",
            "recalc",
            "trim"
        ]
    );
}
/// The round's centre line in the grid start tests: an analytic line along x, made as the
/// round's solve stores it (`p2::line_segment`): `Line::create_line_segment`, which makes its
/// NURB, over the round's u range. Not `Line::from_points`: that constructor makes no NURB,
/// so the B-spline base the exact mitre reads (`center_line_curve`) would have none, a
/// centre line no solve stores.
fn centre() -> Curve {
    let mut line = Line::create_line_segment(
        3,
        Point3::new(0.0, 0.5, 0.5),
        Point3::new(1.0, 0.5, 0.5),
        None,
    )
    .unwrap();
    line.edit_parameterization(&Extent1d::from_min_max(2.0, 5.0))
        .unwrap();
    line.into()
}

/// The tangent split walk of `tangent_split_rebuilds_both_segments_and_restores_offset_identity_and_orientation`
/// on a round whose centre line is `centre`, the start of its first rail a Join waiting for
/// the grid rollover where `grid`, which the corner solve leaves in `status` (`Processed`
/// where `None`). The fixture, the calls, the adjusted corners and the piece after the split.
fn grid_start_walk(
    centre: Option<Curve>,
    grid: bool,
    status: Option<FilStatus>,
) -> (Fixture, Script, Vec<FilletCornerId>, FilletGeomId) {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    f.fb.geom_mut(id).unwrap().center_line_curve = centre;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let start = f.fb.brep().edge(rail).unwrap().vertices[0];
    f.fb.fillet_vertex_mut(start).unwrap().awaits_grid_rollover = grid;
    let after = FilletGeomId(f.fb.geoms().len() as u32);
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        corner_status: status,
        ..Script::default()
    };
    let mut adjusted = vec![FilletCornerId(41), FilletCornerId(41)];
    f.context().process(id, &mut adjusted, &mut script).unwrap();
    (f, script, adjusted, after)
}

/// The calls of a walk whose piece after the split keeps the round's trace: no trace again.
const GRID_START_CALLS: [&str; 13] = [
    "convex",
    "find0",
    "split_geom",
    "copy_offset",
    "rail_x_edge",
    "corner",
    "corner",
    "recalc",
    "trim",
    "find1",
    "tangent",
    "rail_x_edge",
    "trim",
];

/// A grid crossing at the start: the piece after the split keeps the round's trace and its
/// centre line, still the analytic line, over its whole interval (only the rails are trimmed),
/// where the exact mitre at its far corner reads it. Its far corner is not adjusted. The piece
/// before keeps its own centre line for its trace to replace; the Join waits no longer.
#[test]
fn the_piece_after_a_grid_start_keeps_the_rounds_centre_line() {
    let (f, script, adjusted, after) = grid_start_walk(Some(centre()), true, None);
    assert_eq!(script.calls, GRID_START_CALLS);
    assert_eq!(adjusted, [FilletCornerId(41), FilletCornerId(41)]);
    let kept = f.fb.geom(after).unwrap();
    let got = kept
        .center_line_geometry()
        .expect("the round's centre line");
    assert!(matches!(
        got.kind(),
        crate::curve::curve::CurveKind::Line(_)
    ));
    let want = centre();
    let (ivl, whole) = (got.natural_interval(), want.natural_interval());
    assert_eq!((ivl.min(), ivl.max()), (whole.min(), whole.max()));
    for s in [0.0, 0.5, 1.0] {
        let t = whole.evaluate(s);
        assert_eq!(
            got.evaluate_point(&f.k, t).unwrap(),
            want.evaluate_point(&f.k, t).unwrap()
        );
    }
    // the exact mitre's read (`mitre_round`): its B-spline base, a line along x
    let (_, dir) = kept
        .center_line_curve()
        .unwrap()
        .is_line(10, 1e-9)
        .unwrap()
        .unwrap();
    assert!(dir.cross(Vec3::X).length() <= 1e-12 * dir.length());
    assert!(kept.fillet_surface(None).unwrap().is_some());
    assert!(f.fb.geom(f.geom).unwrap().center_line_geometry().is_some());
    let rail = f.fb.geom(f.geom).unwrap().rail(0).unwrap();
    let start = f.fb.brep().edge(rail).unwrap().vertices[0];
    assert!(!f.fb.fillet_vertex(start).unwrap().awaits_grid_rollover);
}

/// A round without a centre line: the piece after a grid start keeps its trace all the same,
/// and has none either.
#[test]
fn the_piece_after_a_grid_start_has_no_centre_line_where_the_round_had_none() {
    let (f, script, _, after) = grid_start_walk(None, true, None);
    assert_eq!(script.calls, GRID_START_CALLS);
    let kept = f.fb.geom(after).unwrap();
    assert!(kept.center_line_geometry().is_none());
    assert!(kept.fillet_surface(None).unwrap().is_some());
}

/// Controls: without a grid Join at the start, or with one whose solve found no side edge (it
/// still waits for the rollover), the piece after the split is traced again, its far corner
/// adjusted, and it gets no copy of the round's centre line.
#[test]
fn the_piece_after_an_ordinary_or_unsolved_grid_start_is_traced_again() {
    for (grid, status) in [(false, None), (true, Some(FilStatus::NoIntRailEu))] {
        let (f, script, adjusted, after) = grid_start_walk(Some(centre()), grid, status);
        let tail: Vec<&str> = script
            .calls
            .iter()
            .rev()
            .take(2)
            .map(String::as_str)
            .collect();
        assert_eq!(tail, ["trim", "recalc"], "{grid}: {:?}", script.calls);
        assert_eq!(adjusted.last(), Some(&FilletCornerId(42)));
        assert!(f.fb.geom(after).unwrap().center_line_geometry().is_none());
        let rail = f.fb.geom(f.geom).unwrap().rail(0).unwrap();
        let start = f.fb.brep().edge(rail).unwrap().vertices[0];
        assert_eq!(
            f.fb.fillet_vertex(start).unwrap().awaits_grid_rollover,
            grid
        );
    }
}

/// The grid start walks' cross sections, kept apart from their exact call log: the kept piece
/// after the split has them computed; a piece traced again (controls) has them from `recalc`,
/// so none are asked for. Their failure is returned before the kept piece's rails are trimmed.
#[test]
fn a_kept_grid_start_piece_has_its_cross_sections_apart_from_the_call_log() {
    let (_, script, _, after) = grid_start_walk(Some(centre()), true, None);
    assert_eq!(script.sections, [after]);
    for (grid, status) in [(false, None), (true, Some(FilStatus::NoIntRailEu))] {
        let (_, script, _, _) = grid_start_walk(Some(centre()), grid, status);
        assert!(script.sections.is_empty(), "{grid}: {:?}", script.calls);
    }
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    f.fb.geom_mut(id).unwrap().center_line_curve = Some(centre());
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let start = f.fb.brep().edge(rail).unwrap().vertices[0];
    f.fb.fillet_vertex_mut(start).unwrap().awaits_grid_rollover = true;
    let after = FilletGeomId(f.fb.geoms().len() as u32);
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        fail: Some("cross_sections"),
        ..Script::default()
    };
    assert_eq!(
        f.context().process(id, &mut vec![], &mut script),
        Err(SolidError::sm_err("regression"))
    );
    assert_eq!(script.sections, [after]);
    // no final trim; the kept piece already holds the round's centre line
    assert_eq!(script.calls, GRID_START_CALLS[..GRID_START_CALLS.len() - 1]);
    assert!(f.fb.geom(after).unwrap().center_line_geometry().is_some());
    assert!(!f.fb.fillet_vertex(start).unwrap().awaits_grid_rollover);
}

/// `Script` with rail 0's side searches given in turn: each meets `side` on the rail's
/// interval, tangent where `steps` says. As in the real search (`find_rollover_side_edge`), a
/// rail on its last interval meets the edge at that interval's start again.
struct Steps<'a> {
    script: Script,
    steps: std::iter::Copied<std::slice::Iter<'a, bool>>,
}
impl RecoveryOps for Steps<'_> {
    fn convex(
        &mut self,
        c: &mut Recovery<'_>,
        eu: EdgeuseId,
        samples: u64,
        step_off: bool,
        tolerance: f64,
    ) -> Result<bool> {
        self.script.convex(c, eu, samples, step_off, tolerance)
    }
    fn find_side(&mut self, _: &mut Recovery<'_>, s: SideSearch<'_>) -> Result<SideHit> {
        self.script.calls.push(format!("find{}", *s.index));
        let tangent = self.steps.next().expect("a side search past the steps");
        Ok(SideHit {
            edge: self.script.side,
            tangent,
            ..SideHit::default()
        })
    }
    fn topology_split(&mut self, c: &mut Recovery<'_>, g: FilletGeomId) -> Result<FilletGeomId> {
        self.script.topology_split(c, g)
    }
    fn split_rail(
        &mut self,
        c: &mut Recovery<'_>,
        g: FilletGeomId,
        rail: EdgeId,
    ) -> Result<(VertexId, EdgeId)> {
        self.script.split_rail(c, g, rail)
    }
    fn rail_x_edge(
        &mut self,
        c: &mut Recovery<'_>,
        v: VertexId,
        g: FilletGeomId,
        which: usize,
        rail: EdgeId,
        side: EdgeId,
        guess: Option<Point3>,
    ) -> Result<()> {
        self.script.rail_x_edge(c, v, g, which, rail, side, guess)
    }
    fn copy_offset(
        &mut self,
        k: &Kernel,
        offset: &OffsetSurface,
    ) -> (Option<OffsetSurface>, Result<()>) {
        self.script.copy_offset(k, offset)
    }
    fn cliff(
        &mut self,
        c: &mut Recovery<'_>,
        g: FilletGeomId,
        rail: EdgeId,
        side: EdgeId,
        face: Option<FaceId>,
        trim: bool,
        extension: f64,
    ) -> Result<Option<FilletGeomId>> {
        self.script.cliff(c, g, rail, side, face, trim, extension)
    }
    fn corner_vertex(&mut self, c: &mut Recovery<'_>, v: VertexId, g: FilletGeomId) -> Result<()> {
        self.script.corner_vertex(c, v, g)
    }
    fn recalc(
        &mut self,
        c: &mut Recovery<'_>,
        g: FilletGeomId,
        analytic: bool,
        direction: Option<Vec3>,
    ) -> Result<()> {
        self.script.recalc(c, g, analytic, direction)
    }
    fn trim_rails(&mut self, c: &mut Recovery<'_>, g: FilletGeomId) -> Result<()> {
        self.script.trim_rails(c, g)
    }
    fn cross_sections(&mut self, c: &mut Recovery<'_>, g: FilletGeomId) -> Result<()> {
        self.script.cross_sections(c, g)
    }
    fn tangent(&mut self, c: &mut Recovery<'_>, side: EdgeId, point: Point3) -> Result<bool> {
        self.script.tangent(c, side, point)
    }
}

/// The walk of `Steps` over rail 0's intervals ending at `ends`, on its face where `on_face`,
/// from a Join waiting for the grid rollover where `grid`, on a round whose centre line is
/// `centre`. The fixture, the calls, the adjusted corners and the piece after the first split.
fn stepped_walk(
    ends: &[f64],
    on_face: &[bool],
    steps: &[bool],
    grid: bool,
) -> (Fixture, Script, Vec<FilletCornerId>, FilletGeomId) {
    let mut f = Fixture::new([ends, &[1.0]], true);
    let id = f.geom;
    f.fb.geom_mut(id).unwrap().center_line_curve = Some(centre());
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let face = FilletClassObject::Legacy(EntityRef::Face(FaceId::from_index(0)));
    let edge = f.fb.fillet_edge_mut(rail).unwrap();
    let cc = edge.curve_class.as_mut().unwrap();
    for (i, &on) in on_face.iter().enumerate() {
        if on {
            let mid = &mut cc.at_mut(i).unwrap().mid;
            mid.set_class_object(PointClassType::Face, Some(face));
        }
    }
    let start = f.fb.brep().edge(rail).unwrap().vertices[0];
    f.fb.fillet_vertex_mut(start).unwrap().awaits_grid_rollover = grid;
    let after = FilletGeomId(f.fb.geoms().len() as u32);
    let mut ops = Steps {
        script: Script {
            side: Some(f.side),
            ..Script::default()
        },
        steps: steps.iter().copied(),
    };
    let mut adjusted = Vec::new();
    f.context().process(id, &mut adjusted, &mut ops).unwrap();
    (f, ops.script, adjusted, after)
}

/// Whether the start of rail 0 of the round still waits for the grid rollover.
fn start_awaits_grid(f: &Fixture) -> bool {
    let rail = f.fb.geom(f.geom).unwrap().rail(0).unwrap();
    let start = f.fb.brep().edge(rail).unwrap().vertices[0];
    f.fb.fillet_vertex(start).unwrap().awaits_grid_rollover
}

/// Control for the two tests below: the search meets the edge rolled over at the grid start
/// again on the rail's last interval, now on its face. The piece after the split still keeps
/// the round's trace and centre line.
#[test]
fn the_piece_after_a_grid_start_keeps_the_round_where_its_edge_is_met_again() {
    let (f, script, adjusted, after) =
        stepped_walk(&[0.4, 1.0], &[false, true], &[true, true], true);
    assert_eq!(script.calls, GRID_START_CALLS);
    assert_eq!(script.sections, [after]);
    assert_eq!(adjusted, [FilletCornerId(41)]);
    assert!(f.fb.geom(after).unwrap().center_line_geometry().is_some());
    assert!(!start_awaits_grid(&f));
}

/// Rail 0 comes onto its face at the grid start. It meets a cliff edge from its face, where
/// only the rails split and the piece after the split is unchanged. It then goes over the cliff
/// (that piece is cliffed) and comes back onto its face for the last segment, all on the round's
/// two offsets. The marker went at the first of these segments: kept to the last, it would put
/// the round back over the cliffed piece. With or without the grid start the walk is the same.
/// The piece is traced again, its far corner is adjusted, and it gets no copy of the round's
/// centre line.
#[test]
fn a_piece_cliffed_after_a_grid_start_is_traced_again_as_without_one() {
    for grid in [true, false] {
        let (f, script, adjusted, after) = stepped_walk(
            &[0.4, 0.6, 0.8, 1.0],
            &[false, true, false, true],
            &[true, false, false, false],
            grid,
        );
        assert_eq!(
            script.calls,
            [
                "convex",
                "find0",
                "split_geom",
                "copy_offset",
                "rail_x_edge",
                "corner",
                "corner",
                "recalc",
                "trim",
                "find1",
                "split_rail",
                "rail_x_edge",
                "tangent",
                "rail_x_edge",
                "find2",
                "split_rail",
                "rail_x_edge",
                "tangent",
                "rail_x_edge",
                "cliff",
                "find3",
                "tangent",
                "rail_x_edge",
                "recalc",
                "trim"
            ],
            "grid {grid}"
        );
        assert!(script.sections.is_empty());
        assert_eq!(adjusted, [FilletCornerId(41), FilletCornerId(42)]);
        assert_eq!(f.solver.fillet_geoms.last(), Some(&after));
        let piece = f.fb.geom(after).unwrap();
        assert_eq!(piece.geom_type, FilletGeomType::CliffRollover);
        assert_eq!(piece.other_rails1.len(), 2);
        assert!(piece.center_line_geometry().is_none());
        assert_eq!(f.solver.surfaces[0].as_ref().unwrap().key, 20);
        assert!(!start_awaits_grid(&f));
    }
}

/// Rail 0 comes onto its face at the grid start, then rolls over a tangent edge from its face.
/// The piece after the split ends there with its supports unchanged. The rail runs on the face
/// beyond and comes back onto its face for the last segment. The marker belongs to the piece
/// after the split: the last piece, past an interior split, is traced again as without a grid
/// start and gets no copy of the round's centre line.
#[test]
fn a_last_piece_past_an_interior_split_after_a_grid_start_is_traced_again() {
    for grid in [true, false] {
        let (f, script, adjusted, after) = stepped_walk(
            &[0.4, 0.6, 0.8, 1.0],
            &[false, true, false, true],
            &[true; 4],
            grid,
        );
        assert_eq!(
            script.calls,
            [
                "convex",
                "find0",
                "split_geom",
                "copy_offset",
                "rail_x_edge",
                "corner",
                "corner",
                "recalc",
                "trim",
                "find1",
                "split_geom",
                "rail_x_edge",
                "tangent",
                "rail_x_edge",
                "recalc",
                "trim",
                "find2",
                "split_geom",
                "copy_offset",
                "rail_x_edge",
                "tangent",
                "rail_x_edge",
                "recalc",
                "trim",
                "find3",
                "tangent",
                "rail_x_edge",
                "recalc",
                "trim"
            ],
            "grid {grid}"
        );
        assert!(script.sections.is_empty());
        assert_eq!(adjusted, [FilletCornerId(41), FilletCornerId(42)]);
        let (next, last) = (FilletGeomId(after.0 + 1), FilletGeomId(after.0 + 2));
        assert!(f.solver.fillet_geoms.ends_with(&[after, next, last]));
        for piece in [after, last] {
            assert!(f.fb.geom(piece).unwrap().center_line_geometry().is_none());
        }
        assert_eq!(f.solver.surfaces[0].as_ref().unwrap().key, 20);
        assert!(!start_awaits_grid(&f));
    }
}

/// A rail whose last interval meets no side edge (it ends on its face) does not make the
/// segment the last while the other rail meets a tangent side edge before its own last
/// interval, at 0.9995, within the pairing tolerance of the first rail's end. The walk
/// splits at that rail's station, solves the split vertex on the side edge with its mate
/// on the other rail, then builds the last piece. The current code ended the walk there
/// without a split. Rails in either order.
#[test]
fn an_interior_rollover_splits_before_the_other_rail_ends_on_its_face() {
    for hit_first in [true, false] {
        let (interior, terminal): (&[f64], &[f64]) = (&[0.9995, 1.0], &[0.5, 1.0]);
        let ends = if hit_first {
            [interior, terminal]
        } else {
            [terminal, interior]
        };
        let hit = usize::from(!hit_first);
        let mut f = Fixture::new(ends, true);
        let id = f.geom;
        let expected_new_geom = FilletGeomId(f.fb.geoms().len() as u32);
        let original: Vec<EdgeId> = (0..2)
            .map(|which| f.fb.geom(id).unwrap().rail(which).unwrap())
            .collect();
        let mut script = Script {
            side: Some(f.side),
            tangent: true,
            hit_on: Some(1 + hit),
            ..Script::default()
        };
        let mut adjusted = Vec::new();
        f.context().process(id, &mut adjusted, &mut script).unwrap();
        assert_eq!(
            script.calls,
            [
                "convex",
                "find0",
                "find0",
                "split_geom",
                "copy_offset",
                "rail_x_edge",
                "corner",
                "corner",
                "recalc",
                "trim",
                "find1",
                "find1",
                "tangent",
                "rail_x_edge",
                "recalc",
                "trim"
            ],
            "hit_first {hit_first}"
        );
        // split at the rolling rail's own station, not at the other rail's end
        assert!(script.guesses[0].distance(Vec3::new(0.9995, 0.0, 0.0)) < 1e-12);
        assert_eq!(f.solver.fillet_geoms.last(), Some(&expected_new_geom));
        assert_eq!(
            f.fb.geom(id).unwrap().geom_type,
            FilletGeomType::TangentRollover
        );
        let split = |which: usize| f.fb.brep().edge(original[which]).unwrap().vertices[1];
        let rolled = f.fb.fillet_vertex(split(hit)).unwrap();
        assert_eq!(rolled.fillet_vertex_type(), FilletVertexType::RailXEdgeuse);
        assert_eq!(rolled.point_class_object(), Some(EntityRef::Edge(f.side)));
        assert_eq!(rolled.mate(0), Some(split(1 - hit)));
        assert_eq!(
            f.fb.fillet_vertex(split(1 - hit))
                .unwrap()
                .fillet_vertex_type(),
            FilletVertexType::Mate
        );
        // the first piece's corner, then the last piece's
        assert_eq!(adjusted, [FilletCornerId(41), FilletCornerId(42)]);
    }
}

/// Control: a rail that ends on its face, with no side edge met on the other rail, still
/// makes the segment the last: the walk ends there with nothing to split.
#[test]
fn a_rail_ending_on_its_face_ends_the_walk_without_an_interior_rollover() {
    let mut f = Fixture::new([&[0.9995, 1.0], &[0.5, 1.0]], true);
    let id = f.geom;
    let geoms = f.solver.fillet_geoms.clone();
    let mut script = Script::default();
    let mut adjusted = Vec::new();
    f.context().process(id, &mut adjusted, &mut script).unwrap();
    assert_eq!(script.calls, ["convex", "find0", "find0"]);
    assert_eq!(f.solver.fillet_geoms, geoms);
    assert!(adjusted.is_empty());
    assert_eq!(f.fb.geom(id).unwrap().geom_type, FilletGeomType::Default);
}

/// A rail that ends (at 0.990) before the other rail crosses a tangent side edge (at 0.995)
/// is refused: a split at 0.995 has its mate past the first rail's end, so the piece after
/// it would run that rail backwards. The walk advanced the ended rail instead, split, traced
/// the first piece and returned `Ok` with the piece after the split never built. Rails in
/// either order, an ended rail of one interval (not searched), and one that meets a side
/// edge itself at the start of its last interval. Nothing is left changed: no split, corner
/// or trace, and the solver's offsets and orientations and the piece's type and own
/// offsets, which the side searches set up, are put back.
#[test]
fn a_rollover_past_the_other_rails_end_is_refused_with_nothing_changed() {
    let interior: &[f64] = &[0.995, 1.0];
    for (ends, hit_on, final_hit_on, ended, calls) in [
        (
            [interior, &[0.5, 0.99][..]],
            1,
            None,
            1,
            &["convex", "find0", "find0"][..],
        ),
        (
            [&[0.5, 0.99][..], interior],
            2,
            None,
            0,
            &["convex", "find0", "find0"][..],
        ),
        (
            [&[0.99][..], interior],
            1,
            None,
            0,
            &["convex", "find0"][..],
        ),
        (
            [interior, &[0.5, 0.99][..]],
            1,
            Some(2),
            1,
            &["convex", "find0", "find0"][..],
        ),
    ] {
        let mut f = Fixture::new(ends, true);
        let id = f.geom;
        let geoms = f.fb.geoms().len();
        let registered = f.solver.fillet_geoms.clone();
        let rails: Vec<EdgeId> = (0..2)
            .map(|which| f.fb.geom(id).unwrap().rail(which).unwrap())
            .collect();
        let vertices: Vec<[VertexId; 2]> = rails
            .iter()
            .map(|&rail| f.fb.brep().edge(rail).unwrap().vertices)
            .collect();
        let mut script = Script {
            side: Some(f.side),
            tangent: true,
            hit_on: Some(hit_on),
            final_hit_on,
            ..Script::default()
        };
        let mut adjusted = Vec::new();
        assert_eq!(
            f.context().process(id, &mut adjusted, &mut script),
            Err(SolidError::blend_solver(
                OP,
                Solver::RolloverPastOtherRailEnd {
                    side: ended,
                    station: 0.995,
                    end: 0.99,
                },
            )),
            "{ends:?} {final_hit_on:?}"
        );
        assert_eq!(script.calls, calls);
        assert!(script.guesses.is_empty());
        assert!(adjusted.is_empty());
        assert_eq!(f.fb.geoms().len(), geoms);
        assert_eq!(f.solver.fillet_geoms, registered);
        assert_eq!(f.solver.orientations, [1.0, 1.0]);
        let keys: Vec<u64> = f
            .solver
            .surfaces
            .iter()
            .map(|s| s.as_ref().unwrap().key)
            .collect();
        assert_eq!(keys, [20, 21]);
        assert!(f.solver.detached.is_empty());
        let geom = f.fb.geom(id).unwrap();
        assert_eq!(geom.geom_type, FilletGeomType::Default);
        assert!(geom.off_surfs.iter().all(Option::is_none));
        assert!(geom.other_rails1.is_empty() && geom.other_rails2.is_empty());
        for (which, &rail) in rails.iter().enumerate() {
            assert_eq!(geom.rail(which), Some(rail));
            assert_eq!(f.fb.brep().edge(rail).unwrap().vertices, vertices[which]);
            for v in vertices[which] {
                let record = f.fb.fillet_vertex(v).unwrap();
                assert_eq!(record.fillet_vertex_type(), FilletVertexType::RailXEdgeuse);
                assert_eq!(record.mate(0), None);
            }
        }
    }
}

/// Control: the other way round, a rail that crosses a tangent side edge (at 0.990) before
/// the other rail ends (at 0.995), apart from the pairing tolerance, is split there and the
/// walk goes on to build the last piece. The split's piece starts without a surface, as the
/// real split's does, so its surface is the last piece's trace. Both rails' pieces meet at
/// the split: the first piece's rail ends where the last piece's starts, the rolled rail's
/// end on the side edge with the other rail's as its mate. Rails in either order.
#[test]
fn a_rollover_before_the_other_rails_end_splits_and_builds_the_last_piece() {
    let (interior, ended): (&[f64], &[f64]) = (&[0.99, 1.0], &[0.5, 0.995]);
    for hit_first in [true, false] {
        let ends = if hit_first {
            [interior, ended]
        } else {
            [ended, interior]
        };
        let hit = usize::from(!hit_first);
        let mut f = Fixture::new(ends, true);
        let id = f.geom;
        let after = FilletGeomId(f.fb.geoms().len() as u32);
        let original: Vec<EdgeId> = (0..2)
            .map(|which| f.fb.geom(id).unwrap().rail(which).unwrap())
            .collect();
        let mut script = Script {
            side: Some(f.side),
            tangent: true,
            hit_on: Some(1 + hit),
            ..Script::default()
        };
        let mut adjusted = Vec::new();
        f.context().process(id, &mut adjusted, &mut script).unwrap();
        assert_eq!(
            script.calls,
            [
                "convex",
                "find0",
                "find0",
                "split_geom",
                "copy_offset",
                "rail_x_edge",
                "corner",
                "corner",
                "recalc",
                "trim",
                "find1",
                "find1",
                "tangent",
                "rail_x_edge",
                "recalc",
                "trim"
            ],
            "hit_first {hit_first}"
        );
        assert!(script.guesses[0].distance(Vec3::new(0.99, 0.0, 0.0)) < 1e-12);
        assert_eq!(f.solver.fillet_geoms.last(), Some(&after));
        let last_piece = f.fb.geom(after).unwrap();
        assert!(last_piece.fillet_surface(None).unwrap().is_some());
        assert_eq!(f.solver.orientations, [1.0, 1.0]);
        assert_eq!(adjusted, [FilletCornerId(41), FilletCornerId(42)]);
        let shared: Vec<VertexId> = (0..2)
            .map(|which| {
                let end = f.fb.brep().edge(original[which]).unwrap().vertices[1];
                let next = f.fb.geom(after).unwrap().rail(which).unwrap();
                assert_eq!(f.fb.brep().edge(next).unwrap().vertices[0], end);
                end
            })
            .collect();
        let rolled = f.fb.fillet_vertex(shared[hit]).unwrap();
        assert_eq!(rolled.fillet_vertex_type(), FilletVertexType::RailXEdgeuse);
        assert_eq!(rolled.point_class_object(), Some(EntityRef::Edge(f.side)));
        assert_eq!(rolled.mate(0), Some(shared[1 - hit]));
        assert_eq!(
            f.fb.fillet_vertex(shared[1 - hit])
                .unwrap()
                .fillet_vertex_type(),
            FilletVertexType::Mate
        );
    }
}

/// A grid Join pending at the rollover's start keeps its mate (the Join's section end on
/// its face: the Join mates its ends only there, `fillet_corner::topology::join`) on the
/// face the Join classed it on while the mate's rail keeps its support. The corner solve
/// reads that face (`CalcRailIntEdgeuse`'s mates). Where the mate's rail rolls onto the face
/// beyond, the mate is put on that face.
#[test]
fn a_pending_grid_joins_mate_keeps_its_face_unless_its_rail_rolls() {
    for mate_rolls in [false, true] {
        let ends: [&[f64]; 2] = if mate_rolls {
            [&[1.0], &[0.4, 1.0]]
        } else {
            [&[0.4, 1.0], &[1.0]]
        };
        let mut f = Fixture::new(ends, true);
        let id = f.geom;
        let starts: Vec<VertexId> = (0..2)
            .map(|which| {
                let rail = f.fb.geom(id).unwrap().rail(which).unwrap();
                f.fb.brep().edge(rail).unwrap().vertices[0]
            })
            .collect();
        let own = FaceId::from_index(0);
        let join = f.fb.fillet_vertex_mut(starts[0]).unwrap();
        join.awaits_grid_rollover = true;
        join.set_mate(0, Some(starts[1]));
        let mate = f.fb.fillet_vertex_mut(starts[1]).unwrap();
        mate.set_fillet_vertex_type(FilletVertexType::Mate);
        mate.set_point_class(PointClassType::Face, Some(EntityRef::Face(own)));
        let beyond = edge::faces(&f.target, f.side, None)
            .unwrap()
            .into_iter()
            .find(|face| *face != own)
            .unwrap();
        let mut script = Script {
            side: Some(f.side),
            tangent: true,
            ..Script::default()
        };
        f.context().process(id, &mut vec![], &mut script).unwrap();
        let mate = f.fb.fillet_vertex(starts[1]).unwrap();
        assert_eq!(mate.point_class(), PointClassType::Face);
        assert_eq!(
            mate.point_class_object(),
            Some(EntityRef::Face(if mate_rolls { beyond } else { own })),
            "mate_rolls {mate_rolls}"
        );
        assert_eq!(script.calls.iter().filter(|c| *c == "corner").count(), 1);
        assert!(!f.fb.fillet_vertex(starts[0]).unwrap().awaits_grid_rollover);
    }
}

#[test]
fn failure_before_trim_keeps_partial_surface_removal_corner_and_changed_offsets() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        fail: Some("recalc"),
        ..Script::default()
    };
    let mut adjusted = Vec::new();
    assert!(f.context().process(id, &mut adjusted, &mut script).is_err());
    assert_eq!(script.calls.last().unwrap(), "recalc");
    assert!(!script.calls.iter().any(|s| s == "trim"));
    assert_eq!(adjusted, [FilletCornerId(41)]);
    assert!(f
        .fb
        .geom(id)
        .unwrap()
        .fillet_surface(None)
        .unwrap()
        .is_none());
    assert_eq!(f.solver.orientations[0], -1.0);
    assert_ne!(f.solver.surfaces[0].as_ref().unwrap().key, 20);
}
#[test]
fn cliff_corner_support_is_accumulated_then_computed_before_final_trim() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let mut script = Script {
        side: Some(f.side),
        corner: true,
        ..Script::default()
    };
    f.context().process(id, &mut vec![], &mut script).unwrap();
    assert_eq!(
        script.calls,
        [
            "convex",
            "find0",
            "split_rail",
            "make_edge",
            "cliff",
            "find0",
            "recalc",
            "support",
            "trim"
        ]
    );
    assert_eq!(f.fb.geom(id).unwrap().other_rails1.len(), 1);
    assert_eq!(
        f.fb.geom(id).unwrap().geom_type,
        FilletGeomType::CliffRollover
    );
}
#[test]
fn a_broken_corner_callee_cannot_spin_the_segment_walk_forever() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let mut script = Script {
        stalled: true,
        ..Script::default()
    };
    let result = f.context().process(id, &mut vec![], &mut script);
    assert!(matches!(
        result,
        Err(SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. })
    ));
    assert_eq!(script.find_count, 44);
}
#[test]
fn empty_class_copies_geometry_but_never_calls_the_side_search() {
    let mut f = Fixture::new([&[], &[1.0]], false);
    let id = f.geom;
    let mut script = Script::default();
    f.context().process(id, &mut vec![], &mut script).unwrap();
    assert_eq!(script.calls, ["convex"]);
}

#[test]
fn tiny_internal_intervals_are_collected_in_reverse_order_and_end_connects_keep_direction() {
    use super::super::{squeeze_rail, ClassificationOps};
    struct Connect {
        calls: Vec<(usize, bool)>,
    }
    impl ClassificationOps for Connect {
        fn connect(
            &mut self,
            _: &Kernel,
            _: &mut FilletBrep,
            _: EdgeId,
            index: usize,
            end: bool,
            allow_removal_of_ends: bool,
        ) -> Result<()> {
            assert!(allow_removal_of_ends);
            self.calls.push((index, end));
            Ok(())
        }
    }
    let k = Kernel::default();
    let mut fb = FilletBrep::new();
    let r = rail(
        &k,
        &mut fb,
        &[0.0001, 0.1, 0.1001, 0.8, 0.8001, 0.9999, 1.0],
        false,
    );
    let mut ops = Connect { calls: vec![] };
    let small = squeeze_rail(&k, &mut fb, r, 1e-5, false, &mut ops).unwrap();
    assert_eq!(small, [4, 2]);
    assert_eq!(ops.calls, [(6, true), (0, false)]);
}
#[test]
fn failed_end_connection_retains_completed_mutations_and_stops_the_walk() {
    use super::super::{squeeze_rail, ClassificationOps};
    struct Connect;
    impl ClassificationOps for Connect {
        fn connect(
            &mut self,
            _: &Kernel,
            fb: &mut FilletBrep,
            rail: EdgeId,
            index: usize,
            end: bool,
            allow_removal_of_ends: bool,
        ) -> Result<()> {
            assert!(allow_removal_of_ends);
            assert!(end);
            assert_eq!(index, 2);
            fb.fillet_edge_mut(rail)?
                .curve_class
                .as_mut()
                .unwrap()
                .remove_at(index)?;
            Err(SolidError::sm_err("connect"))
        }
    }
    let k = Kernel::default();
    let mut fb = FilletBrep::new();
    let r = rail(&k, &mut fb, &[0.1, 0.9999, 1.0], false);
    assert_eq!(
        squeeze_rail(&k, &mut fb, r, 1e-5, false, &mut Connect),
        Err(SolidError::sm_err("connect"))
    );
    assert_eq!(fb.fillet_edge(r).unwrap().curve_class().unwrap().size(), 2);
}

/// The bare `Copy`'s status is returned (fork 66b02de `SER`, WR-661; upstream ignores it
/// and uses the copy): nothing after the copy runs.
#[test]
fn a_failed_copy_status_is_returned() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        fail: Some("copy_offset"),
        ..Script::default()
    };
    assert_eq!(
        f.context().process(id, &mut vec![], &mut script),
        Err(SolidError::sm_err("regression"))
    );
    assert_eq!(script.calls.last().map(String::as_str), Some("copy_offset"));
}

#[test]
fn refinement_receives_rail_index_geom_and_short_list_and_preserves_warning_only_mutation() {
    use super::super::{finish_classification, ClassificationOps};
    struct Refine {
        called: bool,
    }
    impl ClassificationOps for Refine {
        fn refine(
            &mut self,
            solver: &mut dyn crate::blend::fillet_solver::p1::FilletSolverOps,
            k: &Kernel,
            target: &mut Brep,
            fb: &mut FilletBrep,
            geom: FilletGeomId,
            which: usize,
            rail: EdgeId,
            small: &[usize],
        ) -> Result<()> {
            assert_eq!(which, 1);
            assert_eq!(small, [4, 2]);
            assert_eq!(solver.solver().approx_tol_3d, 1e-5);
            assert_eq!(target.faces().len(), 2);
            assert_eq!(k.tolerances.zone_tol_3d, 0.271);
            assert_eq!(fb.geom(geom)?.rail(which), Some(rail));
            self.called = true;
            fb.fillet_edge_mut(rail)?.set_status(FilStatus::Processed);
            Err(SolidError::sm_err("warning-only"))
        }
    }
    let mut f = Fixture::new([&[1.0], &[0.1, 0.2, 0.2001, 0.8, 0.8001, 1.0]], false);
    f.k.tolerances.zone_tol_3d = 0.271;
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(1).unwrap();
    let mut ops = Refine { called: false };
    finish_classification(
        &mut f.solver,
        &f.k,
        &mut f.target,
        &mut f.fb,
        id,
        1,
        rail,
        &mut ops,
    )
    .unwrap();
    assert!(ops.called);
    assert_eq!(
        f.fb.fillet_edge(rail).unwrap().status(),
        FilStatus::Processed
    );
}

#[test]
fn a_saved_rail_preserves_an_empty_mate_curve_slot() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let primary = eu::primary_edgeuse(f.fb.brep(), rail).unwrap().unwrap();
    let mate = eu::mate(f.fb.brep(), primary).unwrap().unwrap();
    let both = f.context().rail_copy(id, 0).unwrap();
    assert!(both.primary_owns_uv);
    assert!(both.mate_curve.is_some());
    f.fb.set_edgeuse_uv_curve(primary, None, true, true)
        .unwrap();
    let mate_only = f.context().rail_copy(id, 0).unwrap();
    assert!(!mate_only.primary_owns_uv);
    assert!(mate_only.mate_curve.is_some());
    f.fb.set_edgeuse_uv_curve(primary, Some(both.uv_curve), true, true)
        .unwrap();
    f.fb.set_edgeuse_uv_curve(mate, None, true, true).unwrap();
    // Lookup can still return the primary's trim. Restoring that trim
    // onto the mate would change the surface to which it belongs.
    assert_eq!(
        eu::uv_trim_curve(f.fb.brep(), mate).unwrap().1,
        Some(primary)
    );
    assert!(f.context().rail_copy(id, 0).unwrap().mate_curve.is_none());
}

/// The start of `curve`, by which the tests tell UV curves apart.
fn curve_start(k: &Kernel, curve: &Curve) -> Point3 {
    curve
        .evaluate_point(k, curve.natural_interval().min())
        .unwrap()
}

/// A UV line at height `y`.
fn uv_line(y: f64) -> Curve {
    Line::from_points(Point3::new(0.0, y, 0.0), Point3::new(1.0, y, 0.0), 2).into()
}

/// The primary edge use of `rail` and its mate.
fn rail_uses(fb: &FilletBrep, rail: EdgeId) -> (EdgeuseId, EdgeuseId) {
    let primary = eu::primary_edgeuse(fb.brep(), rail).unwrap().unwrap();
    (primary, eu::mate(fb.brep(), primary).unwrap().unwrap())
}

/// The start of the curve each use of `rail` owns (`None` for an empty slot).
fn owned_uv(f: &Fixture, rail: EdgeId) -> [Option<Point3>; 2] {
    let (primary, mate) = rail_uses(&f.fb, rail);
    [primary, mate].map(|edgeuse| {
        eu::uv_trim_curve_pointer(f.fb.brep(), edgeuse)
            .unwrap()
            .map(|curve| curve_start(&f.k, curve))
    })
}

/// A rollover whose first rail end was a deferred grid Join keeps its last piece's original
/// trace and restores each use's UV slot as it was stored. Rail 0's primary use owns the only
/// UV curve: the mate's slot stays empty, while the side search still sees the effective
/// curve. Rail 1's uses own one each, and both come back exactly.
#[test]
fn grid_start_restore_puts_back_only_the_uv_slots_each_use_owned() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let rails: Vec<EdgeId> = (0..2)
        .map(|which| f.fb.geom(id).unwrap().rail(which).unwrap())
        .collect();
    let (primary0, mate0) = rail_uses(&f.fb, rails[0]);
    f.fb.set_edgeuse_uv_curve(primary0, Some(uv_line(0.25)), true, true)
        .unwrap();
    f.fb.set_edgeuse_uv_curve(mate0, None, true, true).unwrap();
    let (primary1, mate1) = rail_uses(&f.fb, rails[1]);
    f.fb.set_edgeuse_uv_curve(primary1, Some(uv_line(0.5)), true, true)
        .unwrap();
    f.fb.set_edgeuse_uv_curve(mate1, Some(uv_line(0.75)), true, true)
        .unwrap();
    let grid_end = f.fb.brep().edge(rails[0]).unwrap().vertices[0];
    f.fb.fillet_vertex_mut(grid_end)
        .unwrap()
        .awaits_grid_rollover = true;
    let last_piece = FilletGeomId(f.fb.geoms().len() as u32);
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        section_log: SectionLog::Calls,
        ..Script::default()
    };
    f.context().process(id, &mut vec![], &mut script).unwrap();
    assert_eq!(
        script.calls,
        [
            "convex",
            "find0",
            "split_geom",
            "copy_offset",
            "rail_x_edge",
            "corner",
            "corner",
            "recalc",
            "trim",
            "find1",
            "tangent",
            "rail_x_edge",
            // the grid start's last piece keeps its original trace
            "cross_sections",
            "trim"
        ]
    );
    assert!(!f.fb.fillet_vertex(grid_end).unwrap().awaits_grid_rollover);
    let at = |y: f64| Some(curve_start(&f.k, &uv_line(y)));
    // both side searches of rail 0 had the effective curve, its primary's
    assert_eq!(script.uv_seen.len(), 2);
    for seen in &script.uv_seen {
        assert_eq!(Some(*seen), at(0.25));
    }
    let restored: Vec<EdgeId> = (0..2)
        .map(|which| f.fb.geom(last_piece).unwrap().rail(which).unwrap())
        .collect();
    assert_eq!(owned_uv(&f, restored[0]), [at(0.25), None]);
    assert_eq!(owned_uv(&f, restored[1]), [at(0.5), at(0.75)]);
}

/// The end pass of a rollover visits both rails' ends when the second is a deferred grid
/// Join, even after the first end, which has a mate, ends the pass. Both Joins are solved
/// and released before the piece is traced again, so neither is still deferred at the
/// adjusted pass.
#[test]
fn a_mated_rail_end_does_not_end_the_pass_before_a_pending_grid_join() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let ends: Vec<VertexId> = (0..2)
        .map(|which| {
            let rail = f.fb.geom(id).unwrap().rail(which).unwrap();
            f.fb.brep().edge(rail).unwrap().vertices[0]
        })
        .collect();
    let mate =
        f.fb.brep_mut()
            .add_vertex(Point3::new(0.0, 1.0, 0.0))
            .unwrap();
    f.fb.insert_fillet_vertex(mate, FilletVertex::new(&f.k, Some(FilletCornerId(41))));
    f.fb.fillet_vertex_mut(ends[0])
        .unwrap()
        .set_mate(0, Some(mate));
    for &end in &ends {
        f.fb.fillet_vertex_mut(end).unwrap().awaits_grid_rollover = true;
    }
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        section_log: SectionLog::Calls,
        ..Script::default()
    };
    let mut adjusted = Vec::new();
    f.context().process(id, &mut adjusted, &mut script).unwrap();
    assert_eq!(
        script.calls,
        [
            "convex",
            "find0",
            "split_geom",
            "copy_offset",
            "rail_x_edge",
            // the mated end, then the pending Join at the other rail's end
            "corner",
            "corner",
            "recalc",
            "trim",
            "find1",
            "tangent",
            "rail_x_edge",
            "cross_sections",
            "trim"
        ]
    );
    for &end in &ends {
        let record = f.fb.fillet_vertex(end).unwrap();
        assert!(!record.awaits_grid_rollover);
        assert_eq!(record.status(), FilStatus::Processed);
    }
    assert_eq!(adjusted, [FilletCornerId(41)]);
}

/// Control: a mated rail end that is the only deferred grid Join is solved and released
/// once, and ends the pass as before.
#[test]
fn a_mated_pending_grid_join_alone_is_solved_once() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let ends: Vec<VertexId> = (0..2)
        .map(|which| {
            let rail = f.fb.geom(id).unwrap().rail(which).unwrap();
            f.fb.brep().edge(rail).unwrap().vertices[0]
        })
        .collect();
    f.fb.fillet_vertex_mut(ends[0])
        .unwrap()
        .set_mate(0, Some(ends[1]));
    f.fb.fillet_vertex_mut(ends[0])
        .unwrap()
        .awaits_grid_rollover = true;
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        ..Script::default()
    };
    f.context().process(id, &mut vec![], &mut script).unwrap();
    assert_eq!(
        script.calls.iter().filter(|c| *c == "corner").count(),
        1,
        "{:?}",
        script.calls
    );
    assert!(!f.fb.fillet_vertex(ends[0]).unwrap().awaits_grid_rollover);
    assert!(!f.fb.fillet_vertex(ends[1]).unwrap().awaits_grid_rollover);
}

/// A rollover that never reaches a pending grid Join leaves it pending, for the executive to
/// refuse once every rollover has run: rails each one classified interval on their faces
/// (no rollover at all), and a walk that finds no side edge. Neither solves the Join nor
/// clears its flag, and neither adjusts its corner.
#[test]
fn a_rollover_that_never_reaches_a_pending_grid_join_leaves_it_pending() {
    for (ends, calls) in [
        ([&[1.0][..], &[1.0][..]], &[][..]),
        (
            [&[0.4, 1.0][..], &[1.0][..]],
            &["convex", "find0", "find1"][..],
        ),
    ] {
        let mut f = Fixture::new(ends, ends[0].len() > 1);
        let id = f.geom;
        let pending: Vec<VertexId> = (0..2)
            .map(|which| {
                let rail = f.fb.geom(id).unwrap().rail(which).unwrap();
                f.fb.brep().edge(rail).unwrap().vertices[0]
            })
            .collect();
        for &end in &pending {
            f.fb.fillet_vertex_mut(end).unwrap().awaits_grid_rollover = true;
        }
        let mut script = Script::default();
        let mut adjusted = Vec::new();
        f.context().process(id, &mut adjusted, &mut script).unwrap();
        assert_eq!(script.calls, calls);
        assert!(adjusted.is_empty());
        for &end in &pending {
            let record = f.fb.fillet_vertex(end).unwrap();
            assert!(record.awaits_grid_rollover);
            assert!(!record.is_processed());
        }
    }
}

/// A rollover whose first piece released a grid Join at its start keeps its last piece's
/// original trace and stops there. A grid Join pending at that piece's far end waits for a
/// rollover this one does not make (the piece rolls over nothing): it is neither solved nor
/// released here, nor is its corner adjusted. It stays pending for another solver's rollover
/// or the executive's refusal.
#[test]
fn a_grid_start_restore_leaves_a_pending_far_end_pending() {
    let mut f = Fixture::new([&[0.4, 1.0], &[1.0]], true);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let grid_start = f.fb.brep().edge(rail).unwrap().vertices[0];
    f.fb.fillet_vertex_mut(grid_start)
        .unwrap()
        .awaits_grid_rollover = true;
    let mut script = Script {
        side: Some(f.side),
        tangent: true,
        section_log: SectionLog::Calls,
        far_end: FarEnd::PendingJoin,
        ..Script::default()
    };
    let mut adjusted = Vec::new();
    f.context().process(id, &mut adjusted, &mut script).unwrap();
    assert_eq!(
        script.calls,
        [
            "convex",
            "find0",
            "split_geom",
            "copy_offset",
            "rail_x_edge",
            "corner",
            "corner",
            "recalc",
            "trim",
            "find1",
            "tangent",
            "rail_x_edge",
            "cross_sections",
            "trim"
        ]
    );
    assert!(!f.fb.fillet_vertex(grid_start).unwrap().awaits_grid_rollover);
    assert_eq!(script.far_ends.len(), 2);
    for &far in &script.far_ends {
        assert!(f.fb.fillet_vertex(far).unwrap().awaits_grid_rollover);
    }
    assert_eq!(adjusted, [FilletCornerId(41)]);
}

#[test]
fn typed_split_adapter_keeps_vertex_backlinks_cached_ends_and_copied_rail_data() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let original_start = f.context().start(rail).unwrap();
    let old_end = f.context().end(rail).unwrap();
    f.fb.brep_mut().edge_mut(rail).unwrap().tolerance = 0.123;
    let mut ops = Script::default();
    let (split, new) = f.context().split_rail(id, rail, &mut ops).unwrap();
    assert_eq!(
        f.fb.brep().edge(rail).unwrap().vertices,
        [original_start, split]
    );
    assert_eq!(f.context().start(new).unwrap(), split);
    assert_eq!(f.context().end(new).unwrap(), old_end);
    assert_eq!(f.fb.brep().vertex(split).unwrap().vertexuses.len(), 2);
    assert_eq!(f.fb.brep().vertex(old_end).unwrap().vertexuses.len(), 1);
    assert_eq!(f.fb.brep().edge(new).unwrap().tolerance, 0.123);
    assert_eq!(f.fb.brep().vertex(split).unwrap().tolerance, 0.123);
    assert_eq!(f.fb.brep().vertex(old_end).unwrap().tolerance, 0.123);
    assert!(f.fb.brep().edge(new).unwrap().curve.is_some());
    let (owner, _) = f.owners.edge_owner(new).unwrap();
    assert_eq!(
        f.fb.brep()
            .edge(new)
            .unwrap()
            .curve
            .as_ref()
            .unwrap()
            .owner(),
        Some(owner)
    );
    assert_eq!(f.owners.notifications.len(), 1);
    assert_eq!(
        f.fb.fillet_edge(new).unwrap().edge_type,
        FilletEdgeType::Rail
    );
    assert_eq!(
        f.fb.fillet_edge(new).unwrap().orig_face,
        f.fb.fillet_edge(rail).unwrap().orig_face
    );
}
#[test]
fn support_intersection_failure_marks_the_edge_and_keeps_existing_curve() {
    struct FailedIntersection;
    impl RecoveryOps for FailedIntersection {
        fn surface_intersection(
            &mut self,
            _: &Kernel,
            _: &mut FilletBrep,
            request: SupportIntersection<'_>,
        ) -> Result<Option<Curve>> {
            assert!(!request.skip_two_points_intersection);
            assert!(request.end.is_none());
            assert!(request.start_direction.is_none());
            assert!(request.end_direction.is_none());
            assert!(request.reference_point.is_none());
            Err(SolidError::sm_err("intersection"))
        }
    }
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let start = f.context().start(rail).unwrap();
    f.fb.fillet_vertex_mut(start)
        .unwrap()
        .set_status(FilStatus::Processed);
    let eus = f.fb.brep().edge(rail).unwrap().edgeuses.clone();
    for eu in eus {
        f.fb.set_edgeuse_fillet_geom(eu, Some(id)).unwrap();
    }
    assert!(f
        .context()
        .support_edge(rail, id, 1e-5, 1e-3, &mut FailedIntersection)
        .is_err());
    assert_eq!(
        f.fb.fillet_edge(rail).unwrap().status(),
        FilStatus::SurfIntFailure
    );
    assert!(f.fb.brep().edge(rail).unwrap().curve.is_some());
}

#[test]
fn support_recovery_intersects_trims_installs_and_notifies_the_actual_curve() {
    struct Intersection;
    impl RecoveryOps for Intersection {
        fn surface_intersection(
            &mut self,
            _: &Kernel,
            _: &mut FilletBrep,
            request: SupportIntersection<'_>,
        ) -> Result<Option<Curve>> {
            assert!(!request.skip_two_points_intersection);
            assert!(request.end.is_none());
            assert!(request.start_direction.is_none());
            assert!(request.end_direction.is_none());
            assert!(request.reference_point.is_none());
            Ok(Some(Line::from_points(Vec3::Z, -Vec3::Z, 3).into()))
        }
    }
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let start = f.context().start(rail).unwrap();
    let end = f.context().end(rail).unwrap();
    f.fb.brep_mut().vertex_mut(start).unwrap().point = Vec3::Z;
    f.fb.fillet_vertex_mut(start)
        .unwrap()
        .set_status(FilStatus::Processed);
    let eus = f.fb.brep().edge(rail).unwrap().edgeuses.clone();
    for eu in eus {
        f.fb.set_edgeuse_fillet_geom(eu, Some(id)).unwrap();
    }
    f.context()
        .support_edge(rail, id, 1e-5, 1e-3, &mut Intersection)
        .unwrap();
    assert_eq!(f.fb.brep().vertex(end).unwrap().point, Vec3::ZERO);
    assert_eq!(
        f.fb.fillet_vertex(end).unwrap().status(),
        FilStatus::Processed
    );
    let curve = f.fb.brep().edge(rail).unwrap().curve.as_ref().unwrap();
    assert_eq!(
        curve
            .evaluate_point(&f.k, curve.natural_interval().min())
            .unwrap(),
        Vec3::Z
    );
    assert_eq!(
        curve
            .evaluate_point(&f.k, curve.natural_interval().max())
            .unwrap(),
        Vec3::ZERO
    );
    assert_eq!(curve.owner(), Some(f.owners.edge_owner(rail).unwrap().0));
    assert_eq!(f.owners.notifications.len(), 1);
}

#[test]
fn offset_copy_uses_the_real_port_and_preserves_base_identity_and_options() {
    let f = Fixture::new([&[1.0], &[1.0]], false);
    let source = &f.solver.surfaces[0].as_ref().unwrap().surface;
    let (copy, status) = Missing.copy_offset(&f.k, source);
    status.unwrap();
    let copy = copy.unwrap();
    assert_eq!(copy.base_id, source.base_id);
    assert_eq!(copy.offset_distance(), source.offset_distance());
    assert_eq!(
        copy.surface.allow_extension(),
        source.surface.allow_extension()
    );
    assert_eq!(copy.surface.singularities(), source.surface.singularities());
    assert_eq!(
        copy.surface
            .evaluate_point(&f.k, crate::math::Point2::new(0.2, 0.3))
            .unwrap(),
        source
            .surface
            .evaluate_point(&f.k, crate::math::Point2::new(0.2, 0.3))
            .unwrap()
    );
}

#[test]
fn public_split_helper_rejects_a_missing_infinite_region_after_partial_edits() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let old_end = f.context().end(rail).unwrap();
    // The real constructor supplies this region. Explicitly corrupt the fixture
    // to exercise the builder's null guard after SplitRail moved the end use.
    assert!(f.fb.brep().infinite_region().is_some());
    f.fb.brep_mut().set_infinite_region_record(None);
    let outcome = super::super::super::p1::split_rail(&f.k, &mut f.fb, &mut f.owners, id, rail);
    // a typed blend failure keeps the status of the bare `Upstream` (#13790)
    assert_eq!(
        outcome.unwrap_err().upstream_status(),
        Some(SM_ERR_NULL_POINTER)
    );
    assert_ne!(f.context().end(rail).unwrap(), old_end);
    assert!(f.fb.brep().vertex(old_end).unwrap().vertexuses.is_empty());
    assert!(f.owners.notifications.is_empty());
}

#[test]
fn public_split_helper_uses_the_ported_edge_builder_and_actual_geometry_id() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let old_end = f.context().end(rail).unwrap();
    // Exercise the actual constructor rather than injecting a substitute region.
    assert!(f.fb.brep().infinite_region().is_some());
    let (middle, new_rail) =
        super::super::super::p1::split_rail(&f.k, &mut f.fb, &mut f.owners, id, rail).unwrap();
    assert_eq!(f.context().end(rail).unwrap(), middle);
    assert_eq!(f.context().start(new_rail).unwrap(), middle);
    assert_eq!(f.context().end(new_rail).unwrap(), old_end);
    assert_eq!(f.fb.brep().vertex(middle).unwrap().vertexuses.len(), 2);
    assert_eq!(f.fb.brep().vertex(old_end).unwrap().vertexuses.len(), 1);
    let primary = eu::primary_edgeuse(f.fb.brep(), new_rail).unwrap().unwrap();
    let mate = eu::mate(f.fb.brep(), primary).unwrap().unwrap();
    assert_eq!(f.fb.fillet_edgeuse(mate).unwrap().fillet_geom(), Some(id));
    assert_eq!(
        f.fb.fillet_edge(new_rail).unwrap().edge_type,
        FilletEdgeType::Rail
    );
    let owner = f.owners.edge_owner(new_rail).unwrap().0;
    assert_eq!(
        f.fb.brep()
            .edge(new_rail)
            .unwrap()
            .curve
            .as_ref()
            .unwrap()
            .owner(),
        Some(owner)
    );
    assert_eq!(f.owners.notifications.len(), 1);
}

#[test]
fn end_squeezing_uses_the_real_connect_intervals_port() {
    use super::super::{squeeze_rail, MissingClassification};
    let mut f = Fixture::new([&[0.01, 0.99, 1.0], &[1.0]], false);
    let rail = f.fb.geom(f.geom).unwrap().rail(0).unwrap();
    let small = squeeze_rail(
        &f.k,
        &mut f.fb,
        rail,
        0.001,
        false,
        &mut MissingClassification,
    )
    .unwrap();
    assert!(small.is_empty());
    let cc = f.fb.fillet_edge(rail).unwrap().curve_class().unwrap();
    assert_eq!(cc.size(), 1);
    assert_eq!(cc.sub_interval(0).unwrap().min(), 0.01);
    assert_eq!(cc.sub_interval(0).unwrap().max(), 0.99);
}

/// The squeeze tolerance of the grid squeeze tests: lengths in it are exact.
const SQUEEZE_TOL: f64 = 0.0625;

/// A rail along x classified as two intervals, one on its support (`Face`) and one off it
/// (`Unknown`), `face` and `off` squeeze tolerances long, the one on the support first or
/// last. Its start (`Some(false)`) or end (`Some(true)`) awaits a grid rollover.
fn support_and_off(
    k: &Kernel,
    face: f64,
    off: f64,
    face_first: bool,
    awaits: Option<bool>,
) -> (FilletBrep, EdgeId) {
    let mut fb = FilletBrep::new();
    let (first, second) = if face_first { (face, off) } else { (off, face) };
    let ends = [first * SQUEEZE_TOL, (first + second) * SQUEEZE_TOL];
    let e = rail(k, &mut fb, &ends, false);
    fb.fillet_edge_mut(e)
        .unwrap()
        .curve_class
        .as_mut()
        .unwrap()
        .at_mut(usize::from(face_first))
        .unwrap()
        .mid
        .set_class_object(PointClassType::Unknown, None);
    if let Some(at_end) = awaits {
        let [start, end] = fb.brep().edge(e).unwrap().vertices;
        let v = if at_end { end } else { start };
        fb.fillet_vertex_mut(v).unwrap().awaits_grid_rollover = true;
    }
    (fb, e)
}

/// Every interval of a rail's classification: its middle's class and its range.
fn intervals_of(fb: &FilletBrep, e: EdgeId) -> Vec<(PointClassType, f64, f64)> {
    fb.fillet_edge(e)
        .unwrap()
        .curve_class()
        .unwrap()
        .intervals()
        .iter()
        .map(|i| (i.mid.point_class(), i.interval.min(), i.interval.max()))
        .collect()
}

/// The intervals left by the squeeze of rail `e`, of a grid round (`on_grid`) or not,
/// through the real `connect_intervals`; none is an interior one to refine.
fn squeezed(
    k: &Kernel,
    fb: &mut FilletBrep,
    e: EdgeId,
    on_grid: bool,
) -> Vec<(PointClassType, f64, f64)> {
    use super::super::{squeeze_rail, MissingClassification};
    let small = squeeze_rail(k, fb, e, SQUEEZE_TOL, on_grid, &mut MissingClassification);
    assert_eq!(small, Ok(Vec::new()));
    intervals_of(fb, e)
}

/// A grid round's squeeze keeps a rail's only interval on its support (ten squeeze
/// tolerances long) and removes the short one off it (two), whichever comes first. Before,
/// with the one on the support first, the short end was squeezed first, which left the
/// other alone, unprotected and squeezed too: no interval was left. Control: off a grid
/// round both short ends go, as before.
#[test]
fn a_grid_squeeze_keeps_the_only_support_interval_in_either_order() {
    use PointClassType as P;
    let k = Kernel::default();
    for (face_first, kept) in [
        (true, (P::Face, 0.0, 0.625)),
        (false, (P::Face, 0.125, 0.75)),
    ] {
        let (mut fb, e) = support_and_off(&k, 10.0, 2.0, face_first, None);
        assert_eq!(
            squeezed(&k, &mut fb, e, true),
            [kept],
            "face first {face_first}"
        );
        // the classified domain is shortened to the interval kept
        let cc = fb.fillet_edge(e).unwrap().curve_class().unwrap();
        let domain = cc.interval();
        assert_eq!(
            (domain.min(), domain.max()),
            (kept.1, kept.2),
            "face first {face_first}"
        );
        let (mut fb, e) = support_and_off(&k, 10.0, 2.0, face_first, None);
        assert!(
            squeezed(&k, &mut fb, e, false).is_empty(),
            "face first {face_first}"
        );
    }
}

/// Controls of the grid squeeze's guard: a rail on its support alone is left as it is. In
/// either order, with neither interval on the support, or with the one on it within the
/// squeeze tolerance (the crossing and the end do not resolve separately), nothing is kept:
/// both short ends go, as off a grid round.
#[test]
fn a_grid_squeeze_keeps_no_interval_but_a_separate_support() {
    use PointClassType as P;
    let k = Kernel::default();
    let mut fb = FilletBrep::new();
    let e = rail(&k, &mut fb, &[0.625], false);
    assert_eq!(squeezed(&k, &mut fb, e, true), [(P::Face, 0.0, 0.625)]);
    for face_first in [true, false] {
        let off_only = |on_grid: bool| {
            let (mut fb, e) = support_and_off(&k, 10.0, 2.0, face_first, None);
            for i in 0..2 {
                fb.fillet_edge_mut(e)
                    .unwrap()
                    .curve_class
                    .as_mut()
                    .unwrap()
                    .at_mut(i)
                    .unwrap()
                    .mid
                    .set_class_object(P::Unknown, None);
            }
            squeezed(&k, &mut fb, e, on_grid)
        };
        let left = off_only(true);
        assert!(left.is_empty(), "face first {face_first}");
        assert_eq!(left, off_only(false), "face first {face_first}");
        let short = |on_grid: bool| {
            let (mut fb, e) = support_and_off(&k, 0.5, 2.0, face_first, None);
            squeezed(&k, &mut fb, e, on_grid)
        };
        let left = short(true);
        assert!(left.is_empty(), "face first {face_first}");
        assert_eq!(left, short(false), "face first {face_first}");
    }
}

/// A grid round's squeeze keeps the interval at an end awaiting its grid rollover as well as
/// the only one on the support, in either order: the short one off the support goes only
/// from the other end, and the pending rollover stays marked.
#[test]
fn a_grid_squeeze_keeps_a_pending_rollovers_interval_and_the_support() {
    use PointClassType as P;
    let k = Kernel::default();
    for face_first in [true, false] {
        let (face, off) = if face_first {
            ((P::Face, 0.0, 0.625), (P::Unknown, 0.625, 0.75))
        } else {
            ((P::Face, 0.125, 0.75), (P::Unknown, 0.0, 0.125))
        };
        for at_end in [false, true] {
            let (mut fb, e) = support_and_off(&k, 10.0, 2.0, face_first, Some(at_end));
            // the interval off the support is at the rail's end where the face is first
            let expected = match (at_end == face_first, face_first) {
                (false, _) => vec![face],
                (true, true) => vec![face, off],
                (true, false) => vec![off, face],
            };
            assert_eq!(
                squeezed(&k, &mut fb, e, true),
                expected,
                "face first {face_first}, at end {at_end}"
            );
            let [start, end] = fb.brep().edge(e).unwrap().vertices;
            let v = if at_end { end } else { start };
            assert!(fb.fillet_vertex(v).unwrap().awaits_grid_rollover);
        }
    }
}

/// Downstream of a grid round's squeeze, in either order: the refinement is handed the
/// rail's one interval on its support and no short interval, and the rollover then finds
/// both rails whole on their faces and does nothing. Before, with the one on the support
/// first, the rail reached both with no interval, and the rollover walked its segments.
#[test]
fn a_grid_squeeze_hands_the_support_interval_on_to_refinement_and_rollover() {
    use super::super::{finish_classification, ClassificationOps};
    use PointClassType as P;
    // a rail's intervals, as `intervals_of` reads them
    type Intervals = Vec<(PointClassType, f64, f64)>;
    struct Refine(Vec<(Vec<usize>, Intervals)>);
    impl ClassificationOps for Refine {
        fn refine(
            &mut self,
            _: &mut dyn crate::blend::fillet_solver::p1::FilletSolverOps,
            _: &Kernel,
            _: &mut Brep,
            fb: &mut FilletBrep,
            _: FilletGeomId,
            _: usize,
            rail: EdgeId,
            small: &[usize],
        ) -> Result<()> {
            self.0.push((small.to_vec(), intervals_of(fb, rail)));
            Ok(())
        }
    }
    // the fixture's squeeze tolerance is 1e-5: ten of them on the face, two off it
    for (face_first, ends, kept) in [
        (true, [1e-4, 1.2e-4], (P::Face, 0.0, 1e-4)),
        (false, [2e-5, 1.2e-4], (P::Face, 2e-5, 1.2e-4)),
    ] {
        let mut f = Fixture::new([&ends, &[1.0]], false);
        f.solver.grid_end = Some(VertexId::from_index(7));
        let id = f.geom;
        let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
        f.fb.fillet_edge_mut(rail)
            .unwrap()
            .curve_class
            .as_mut()
            .unwrap()
            .at_mut(usize::from(face_first))
            .unwrap()
            .mid
            .set_class_object(P::Unknown, None);
        let mut ops = Refine(Vec::new());
        finish_classification(
            &mut f.solver,
            &f.k,
            &mut f.target,
            &mut f.fb,
            id,
            0,
            rail,
            &mut ops,
        )
        .unwrap();
        assert_eq!(
            ops.0,
            [(Vec::<usize>::new(), vec![kept])],
            "face first {face_first}"
        );
        let mut script = Script::default();
        f.context().process(id, &mut vec![], &mut script).unwrap();
        assert!(
            script.calls.is_empty(),
            "face first {face_first}: {:?}",
            script.calls
        );
    }
}

fn on_target(v: VertexId) -> FilletClassObject {
    use crate::blend::fillet_classification::FilletBody;
    FilletClassObject::Topology(FilletBody::Target, EntityRef::Vertex(v))
}

/// The top face (z = 10) of a 10 mm box at its corner (10, 10, 10), the grid. `seam`, the
/// top's back edge there, is its boundary to the back face. The Join's `continuation` is the
/// back face's use of its other edge at the grid, N (x = y = 10, to the right face), which the
/// top does not share: a pending Join is named by N's use on the face beyond, never by the
/// boundary the rail crosses (`side_edgeuse_across_rolled_edge`). `side`, the top's right
/// edge there, borders no continuation. `other` is the seam's far corner.
struct GridBox {
    target: Brep,
    grid: VertexId,
    other: VertexId,
    top: FaceId,
    seam: EdgeId,
    side: EdgeId,
    continuation: EdgeuseId,
}

impl GridBox {
    fn new(k: &mut Kernel) -> Self {
        use crate::topology::vertex;
        let target =
            crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let corner = |x: f64, y: f64| {
            let at = Point3::new(x, y, 10.0);
            target
                .vertices()
                .ids()
                .find(|&v| vertex::point(&target, v).unwrap().distance(at) < 1e-9)
                .unwrap()
        };
        let joining = |from: VertexId, to: VertexId| {
            target
                .edges()
                .ids()
                .find(|&e| {
                    let ends = edge::start_end_vertices(&target, e).unwrap();
                    ends == (Some(from), Some(to)) || ends == (Some(to), Some(from))
                })
                .unwrap()
        };
        let (grid, other) = (corner(10.0, 10.0), corner(0.0, 10.0));
        let seam = joining(grid, other);
        let side = joining(grid, corner(10.0, 0.0));
        let seam_faces = edge::faces(&target, seam, None).unwrap();
        let side_faces = edge::faces(&target, side, None).unwrap();
        let top = *seam_faces.iter().find(|f| side_faces.contains(f)).unwrap();
        let back = *seam_faces.iter().find(|&&f| f != top).unwrap();
        let right = *side_faces.iter().find(|&&f| f != top).unwrap();
        // N: the back face's one edge at the grid besides the seam
        let n: Vec<EdgeId> = vertex::edges(&target, grid, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                e != seam
                    && edge::edgeuse_of_face(&target, e, Some(back))
                        .unwrap()
                        .is_some()
            })
            .collect();
        assert_eq!(n.len(), 1, "{n:?}");
        let n = n[0];
        // attached to the grid, the vertical edge down to (10, 10, 0)
        let far = match edge::start_end_vertices(&target, n).unwrap() {
            (Some(s), e) if s == grid => e,
            (s, Some(e)) if e == grid => s,
            ends => panic!("N does not end at the grid: {ends:?}"),
        };
        let down = Point3::new(10.0, 10.0, 0.0);
        assert!(vertex::point(&target, far.unwrap()).unwrap().distance(down) < 1e-9);
        // between the face beyond and the face across `side`, not on the top
        let n_faces = edge::faces(&target, n, None).unwrap();
        assert!(
            n_faces.len() == 2 && n_faces.contains(&back) && n_faces.contains(&right),
            "{n_faces:?}"
        );
        assert_eq!(edge::edgeuse_of_face(&target, n, Some(top)).unwrap(), None);
        let continuation = edge::edgeuse_of_face(&target, n, Some(back))
            .unwrap()
            .unwrap();
        assert_eq!(eu::face(&target, continuation).unwrap(), Some(back));
        assert_eq!(eu::edge(&target, continuation).unwrap(), Some(n));
        Self {
            target,
            grid,
            other,
            top,
            seam,
            side,
            continuation,
        }
    }
}

/// A rail on `b`'s top classified as unit intervals with middles `mids` (an `Edge` middle
/// on `b.seam`, a `Face` one on `b.top`: a class set with no object reads as `Unknown`).
/// Each boundary between two is a crossing of the seam, but boundary `touch` (interval
/// `touch - 1`'s end), classified to `vertex`. Its start (`Some(false)`) or end
/// (`Some(true)`) is a Join on `b.continuation` that awaits a grid rollover.
fn grid_rail(
    k: &Kernel,
    b: &GridBox,
    mids: &[PointClassType],
    touch: usize,
    vertex: FilletClassObject,
    awaits: Option<bool>,
) -> (FilletBrep, EdgeId) {
    use crate::blend::fillet_classification::FilletBody;
    let seam = FilletClassObject::Topology(FilletBody::Target, EntityRef::Edge(b.seam));
    let face = FilletClassObject::Topology(FilletBody::Target, EntityRef::Face(b.top));
    let mut fb = FilletBrep::new();
    let e = rail(k, &mut fb, &[1.0], false);
    fb.fillet_edge_mut(e)
        .unwrap()
        .set_original_face(Some(b.top));
    let n = mids.len();
    let mut cc = CurveClassification::new(k);
    cc.set_size(k, n).unwrap();
    let mut at = 0.0;
    for (i, &mid) in mids.iter().enumerate() {
        let ivl = cc.at_mut(i).unwrap();
        ivl.interval.set_min_max(at, at + 1.0).unwrap();
        at += 1.0;
        let object = match mid {
            PointClassType::Edge => Some(seam),
            PointClassType::Face => Some(face),
            _ => None,
        };
        ivl.mid.set_class_object(mid, object);
        for (boundary, point) in [(i, &mut ivl.start), (i + 1, &mut ivl.end)] {
            if boundary == touch {
                point.set_class_object(PointClassType::Vertex, Some(vertex));
            } else if boundary > 0 && boundary < n {
                point.set_class_object(PointClassType::Edge, Some(seam));
            }
        }
    }
    fb.fillet_edge_mut(e).unwrap().curve_class = Some(cc);
    if let Some(at_end) = awaits {
        let [start, end] = fb.brep().edge(e).unwrap().vertices;
        let v = if at_end { end } else { start };
        let join = fb.fillet_vertex_mut(v).unwrap();
        join.set_point_class(
            PointClassType::Edgeuse,
            Some(EntityRef::Edgeuse(b.continuation)),
        );
        join.awaits_grid_rollover = true;
    }
    (fb, e)
}

/// A rail's interval middles, the classes of each interval's end but the last's (where
/// `find_rollover_side_edge` reads the side edge) and their parameters.
fn shape(fb: &FilletBrep, e: EdgeId) -> (Vec<PointClassType>, Vec<PointClassType>, Vec<f64>) {
    let ivls = fb
        .fillet_edge(e)
        .unwrap()
        .curve_class()
        .unwrap()
        .intervals();
    let inner = &ivls[..ivls.len() - 1];
    (
        ivls.iter().map(|i| i.mid.point_class()).collect(),
        inner.iter().map(|i| i.end.point_class()).collect(),
        inner.iter().map(|i| i.interval.max()).collect(),
    )
}

/// A vertex classification replaced by an edge hit has two parameters:
/// one on the seam and the other on the rail, shared by both intervals.
#[test]
fn a_recovered_crossing_records_the_rail_parameter_on_both_sides() {
    use PointClassType as P;
    let mut k = Kernel::default();
    let fixture = GridBox::new(&mut k);
    let (to, grid, top) = (fixture.continuation, fixture.grid, fixture.top);
    for at_end in [false, true] {
        let mids = if at_end {
            [P::Face, P::Unknown]
        } else {
            [P::Unknown, P::Face]
        };
        let (mut fb, e) = grid_rail(&k, &fixture, &mids, 1, on_target(grid), Some(at_end));
        let [a, b] = fb.brep().edge(e).unwrap().vertices;
        fb.fillet_vertex_mut(if at_end { b } else { a })
            .unwrap()
            .set_point_class(P::Edgeuse, Some(EntityRef::Edgeuse(to)));
        let at = if at_end { 0.75 } else { 1.25 };
        let dir = if at_end { Vec3::Y } else { -Vec3::Y };
        let origin = Point3::new(7., 10., 10.) - dir * at;
        fb.brep_mut().edge_mut(e).unwrap().curve = Some(Line::create_canonical(origin, dir).into());
        super::super::resolve_join_crossing(&k, &fixture.target, &mut fb, e, top, grid).unwrap();
        let iv = fb
            .fillet_edge(e)
            .unwrap()
            .curve_class()
            .unwrap()
            .intervals();
        assert_eq!(iv[0].end.point_class(), P::Edge);
        assert_eq!(iv[0].interval.max(), at);
        assert_eq!(iv[1].interval.min(), at);
        assert_eq!(iv[0].end, iv[1].start);
        assert_eq!(iv[0].end.pre_snap_param(), at);
    }
}

/// A grid crossing at the pending Join's end (a touch of the grid vertex, a stretch in the
/// seam's zone, the crossing, then the face) is normalised also where the rail leaves its
/// face again toward its far end, at either end of the rail. Before, only a classification
/// of exactly three intervals was: the touch stayed the Join interval's end, which
/// `find_rollover_side_edge` refuses (`RolloverIntervalNotAtEdge`).
#[test]
fn a_grid_crossing_is_kept_where_the_rail_leaves_its_face_again_at_its_far_end() {
    use super::super::{join_intervals_on_face, resolve_grid_crossing};
    use PointClassType as P;
    let mut k = Kernel::default();
    let b = GridBox::new(&mut k);
    let grid = b.grid;
    for (mids, touch, at_end, crossings) in [
        (
            [P::Unknown, P::Edge, P::Face, P::Unknown],
            1,
            false,
            [2.0, 3.0],
        ),
        (
            [P::Unknown, P::Face, P::Edge, P::Unknown],
            3,
            true,
            [1.0, 2.0],
        ),
    ] {
        let (mut fb, e) = grid_rail(&k, &b, &mids, touch, on_target(grid), Some(at_end));
        resolve_grid_crossing(&b.target, &mut fb, e, b.top, grid).unwrap();
        join_intervals_on_face(&mut fb, e).unwrap();
        let (kinds, ends, at) = shape(&fb, e);
        assert_eq!(kinds, [P::Unknown, P::Face, P::Unknown], "at_end {at_end}");
        // every interval but the last ends on an edge, the crossing not the touch
        assert_eq!(ends, [P::Edge, P::Edge], "at_end {at_end}");
        assert_eq!(at, crossings, "at_end {at_end}");
        let cc = fb.fillet_edge(e).unwrap().curve_class().unwrap();
        let last = cc.intervals().last().unwrap();
        assert_eq!(last.start.point_class(), P::Edge, "at_end {at_end}");
        let [start, end] = fb.brep().edge(e).unwrap().vertices;
        let join = if at_end { end } else { start };
        assert!(fb.fillet_vertex(join).unwrap().awaits_grid_rollover);
    }
}

/// Control: the shallow crossing of three intervals, which passes through the grid
/// vertex's zone and crosses its seam later, keeps the crossing as before, in either order.
#[test]
fn a_three_interval_grid_crossing_keeps_its_crossing_in_either_order() {
    use super::super::{join_intervals_on_face, resolve_grid_crossing};
    use PointClassType as P;
    let mut k = Kernel::default();
    let b = GridBox::new(&mut k);
    let grid = b.grid;
    for (mids, touch, at_end, kinds, crossing) in [
        (
            [P::Unknown, P::Edge, P::Face],
            1,
            false,
            [P::Unknown, P::Face],
            2.0,
        ),
        (
            [P::Face, P::Edge, P::Unknown],
            2,
            true,
            [P::Face, P::Unknown],
            1.0,
        ),
    ] {
        let (mut fb, e) = grid_rail(&k, &b, &mids, touch, on_target(grid), Some(at_end));
        resolve_grid_crossing(&b.target, &mut fb, e, b.top, grid).unwrap();
        join_intervals_on_face(&mut fb, e).unwrap();
        assert_eq!(
            shape(&fb, e),
            (kinds.to_vec(), vec![P::Edge], vec![crossing]),
            "at_end {at_end}"
        );
    }
}

/// False matches are left as classified: a touch in another vertex's zone, a rail with no
/// pending Join or one at its other end, and an independent interior stretch that starts at
/// the grid vertex and crosses out of the face later, at either end of the rail.
#[test]
fn a_vertex_touch_that_is_not_the_joins_crossing_is_left_as_classified() {
    use super::super::resolve_grid_crossing;
    use PointClassType as P;
    let mut k = Kernel::default();
    let b = GridBox::new(&mut k);
    let grid = b.grid;
    let other = b.other;
    let crossing = [P::Unknown, P::Edge, P::Face, P::Unknown];
    for (mids, touch, vertex, awaits) in [
        (&crossing[..], 1, other, Some(false)),
        (&crossing[..], 1, grid, None),
        (&crossing[..], 1, grid, Some(true)),
        (
            &[P::Unknown, P::Face, P::Edge, P::Unknown, P::Face][..],
            2,
            grid,
            Some(false),
        ),
        (
            &[P::Face, P::Unknown, P::Edge, P::Face, P::Unknown][..],
            3,
            grid,
            Some(true),
        ),
    ] {
        let (mut fb, e) = grid_rail(&k, &b, mids, touch, on_target(vertex), awaits);
        let before = shape(&fb, e);
        resolve_grid_crossing(&b.target, &mut fb, e, b.top, grid).unwrap();
        assert_eq!(shape(&fb, e), before, "{mids:?} touching at {touch}");
    }
}

/// A vertex-only grid touch (the rail meets its face's boundary at the grid vertex, with no
/// stretch in a seam's zone) records no crossing to keep: it is left as classified, with or
/// without a separate departure toward the far end, at either end of the rail, and the Join
/// stays pending. The side edge walk refuses that touch as the Join interval's boundary
/// (`RolloverIntervalNotAtEdge`) for any interval count. Control: with a stretch in the
/// seam's zone, the same far departure keeps the crossing.
#[test]
fn a_vertex_only_grid_touch_is_left_as_classified_with_or_without_a_far_departure() {
    use super::super::{join_intervals_on_face, resolve_grid_crossing};
    use PointClassType as P;
    let mut k = Kernel::default();
    let b = GridBox::new(&mut k);
    let grid = b.grid;
    for (mids, touch, at_end) in [
        (&[P::Unknown, P::Face, P::Unknown][..], 1, false),
        (&[P::Unknown, P::Face][..], 1, false),
        (&[P::Unknown, P::Face, P::Unknown][..], 2, true),
        (&[P::Face, P::Unknown][..], 1, true),
    ] {
        let (mut fb, e) = grid_rail(&k, &b, mids, touch, on_target(grid), Some(at_end));
        let before = shape(&fb, e);
        resolve_grid_crossing(&b.target, &mut fb, e, b.top, grid).unwrap();
        join_intervals_on_face(&mut fb, e).unwrap();
        assert_eq!(shape(&fb, e), before, "{mids:?} touching at {touch}");
        let [start, end] = fb.brep().edge(e).unwrap().vertices;
        let join = if at_end { end } else { start };
        assert!(fb.fillet_vertex(join).unwrap().awaits_grid_rollover);
        // placed, the Join is processed; a start off its face waits for its own corner
        fb.fillet_vertex_mut(join)
            .unwrap()
            .set_status(FilStatus::Processed);
        if mids[0] != P::Unknown {
            fb.fillet_vertex_mut(start)
                .unwrap()
                .set_status(FilStatus::Processed);
        }
        let cc = fb.fillet_edge(e).unwrap().curve_class().unwrap();
        let walk = crate::blend::fillet_solver::p2::find_rollover_side_edge(
            &k,
            &fb,
            &mut Brep::new(),
            cc,
            e,
            &uv_line(0.0),
            &plane(),
            true,
            1.0e-3,
            &|_: FilletClassObject| None,
            &mut crate::blend::fillet_solver::p2::RolloverSideEdge::default(),
        );
        assert_eq!(
            walk,
            Err(SolidError::blend_solver(
                "blend::fillet_solver::p2::find_rollover_side_edge",
                Solver::RolloverIntervalNotAtEdge { index: touch - 1 }
            )),
            "{mids:?} touching at {touch}"
        );
    }
    // control: a stretch in the seam's zone, then the crossing, and a far departure
    for (mids, touch, at_end) in [
        (&[P::Unknown, P::Edge, P::Face, P::Unknown][..], 1, false),
        (&[P::Unknown, P::Face, P::Edge, P::Unknown][..], 3, true),
    ] {
        let (mut fb, e) = grid_rail(&k, &b, mids, touch, on_target(grid), Some(at_end));
        resolve_grid_crossing(&b.target, &mut fb, e, b.top, grid).unwrap();
        join_intervals_on_face(&mut fb, e).unwrap();
        let (kinds, ends, _) = shape(&fb, e);
        assert_eq!(kinds, [P::Unknown, P::Face, P::Unknown], "at_end {at_end}");
        assert_eq!(ends, [P::Edge, P::Edge], "at_end {at_end}");
    }
}

/// The real support's boundary at a box corner: of the corner's three edges only the one
/// between support A and face beyond B ([`grid_boundary`]) carries the Join's crossing. A
/// touch, stretch and crossing of that edge is kept, and the Join interval is then bounded
/// by it, the edge the rollover walk reads. The same crossing of A's other edge there is
/// left as classified, as is one where the Join names A itself (no boundary shared with it).
#[test]
fn a_grid_crossing_is_kept_only_across_the_boundary_shared_with_the_face_beyond() {
    use super::super::{grid_boundary, resolve_grid_crossing};
    use crate::blend::fillet_classification::FilletBody;
    use crate::topology::{edge, vertex};
    use PointClassType as P;
    let mut k = Kernel::default();
    let b = GridBox::new(&mut k);
    let target = &b.target;
    let corner = b.grid;
    let at_corner = vertex::edges(target, corner, None).unwrap();
    assert_eq!(at_corner.len(), 3);
    // support A, its boundary to the face beyond B, and A's other edge at the corner
    let (a, shared, other) = (b.top, b.seam, b.side);
    let on = |e: EdgeId, f: FaceId| edge::edgeuse_of_face(target, e, Some(f)).unwrap();
    assert!(at_corner.contains(&shared) && at_corner.contains(&other));
    assert!(on(shared, a).is_some() && on(other, a).is_some());
    let beyond = b.continuation;
    let support = on(other, a).unwrap();
    for at_end in [false, true] {
        let (mids, touch, cross) = if at_end {
            ([P::Face, P::Edge, P::Unknown], 2, 1)
        } else {
            ([P::Unknown, P::Edge, P::Face], 1, 2)
        };
        for (named, join_on, kept) in [
            (shared, beyond, true),
            (other, beyond, false),
            (shared, support, false),
        ] {
            let case = format!("at_end {at_end}, crossing {named:?}, Join on {join_on:?}");
            let (mut fb, e) = grid_rail(&k, &b, &mids, touch, on_target(corner), Some(at_end));
            let crossing = FilletClassObject::Topology(FilletBody::Target, EntityRef::Edge(named));
            let classified = fb.fillet_edge_mut(e).unwrap();
            let cc = classified.curve_class.as_mut().unwrap();
            // the stretch in the named edge's zone (interval 1 either way), then its crossing
            cc.at_mut(1)
                .unwrap()
                .mid
                .set_class_object(P::Edge, Some(crossing));
            for (i, its_end) in [(cross - 1, true), (cross, false)] {
                let ivl = cc.at_mut(i).unwrap();
                let point = if its_end {
                    &mut ivl.end
                } else {
                    &mut ivl.start
                };
                point.set_class_object(P::Edge, Some(crossing));
            }
            let [start, end] = fb.brep().edge(e).unwrap().vertices;
            let join = if at_end { end } else { start };
            fb.fillet_vertex_mut(join)
                .unwrap()
                .set_point_class(P::Edgeuse, Some(EntityRef::Edgeuse(join_on)));
            let witness = grid_boundary(target, a, corner, fb.fillet_vertex(join).unwrap());
            assert_eq!(
                witness.unwrap(),
                (join_on == beyond).then_some(shared),
                "{case}"
            );
            let before = shape(&fb, e);
            resolve_grid_crossing(target, &mut fb, e, a, corner).unwrap();
            if !kept {
                assert_eq!(shape(&fb, e), before, "{case}");
                continue;
            }
            let kinds = if at_end {
                [P::Face, P::Unknown]
            } else {
                [P::Unknown, P::Face]
            };
            let at = if at_end { 1.0 } else { 2.0 };
            assert_eq!(
                shape(&fb, e),
                (kinds.to_vec(), vec![P::Edge], vec![at]),
                "{case}"
            );
            // the Join interval's bound on the face side, where the walk reads its edge
            let cc = fb.fillet_edge(e).unwrap().curve_class().unwrap();
            let ivls = cc.intervals();
            let bound = if at_end {
                ivls.last().unwrap().start
            } else {
                ivls.first().unwrap().end
            };
            assert_eq!(bound.object(), Some(crossing), "{case}");
            assert!(
                fb.fillet_vertex(join).unwrap().awaits_grid_rollover,
                "{case}"
            );
        }
    }
}

/// The classifier names any edge of the face, and the rollover rolls over the edge the
/// Join's crossing names. A stretch or a crossing at the grid on `side`, the top's right
/// edge, which borders no continuation of the Join (it runs on the back face across `seam`),
/// is not the Join's crossing. In each layout of the two tests above, the repair leaves it
/// as classified. After the whole resolution both consumers run (`resolve_grid_crossings`),
/// the Join's interval still ends at the touch, which `find_rollover_side_edge` refuses
/// (`RolloverIntervalNotAtEdge`) rather than roll over `side`. Before, either was taken for
/// the crossing. Control: on `seam`, the same layouts end the Join's interval at the
/// crossing. Either way the Join stays pending on its continuation.
#[test]
fn a_grid_crossing_on_an_edge_to_no_continuation_is_not_the_joins() {
    use super::super::{resolve_grid_crossing, resolve_grid_crossings};
    use crate::blend::fillet_classification::FilletBody;
    use PointClassType as P;
    let mut k = Kernel::default();
    let b = GridBox::new(&mut k);
    let on = |e: EdgeId| {
        Some(FilletClassObject::Topology(
            FilletBody::Target,
            EntityRef::Edge(e),
        ))
    };
    let classes = |fb: &FilletBrep, e: EdgeId| {
        let cc = fb.fillet_edge(e).unwrap().curve_class().unwrap();
        cc.intervals().to_vec()
    };
    for (mids, touch, at_end) in [
        (&[P::Unknown, P::Edge, P::Face, P::Unknown][..], 1, false),
        (&[P::Unknown, P::Face, P::Edge, P::Unknown][..], 3, true),
        (&[P::Unknown, P::Edge, P::Face][..], 1, false),
        (&[P::Face, P::Edge, P::Unknown][..], 2, true),
    ] {
        // the stretch's interval, and the crossing's boundary (the interval it starts)
        let n = mids.len();
        let (stretch, crossing) = if at_end { (n - 2, n - 2) } else { (1, 2) };
        for (on_stretch, on_crossing) in [
            (b.side, b.side),
            (b.seam, b.side),
            (b.side, b.seam),
            (b.seam, b.seam),
        ] {
            let build = || {
                let (mut fb, e) = grid_rail(&k, &b, mids, touch, on_target(b.grid), Some(at_end));
                let record = fb.fillet_edge_mut(e).unwrap();
                let cc = record.curve_class.as_mut().unwrap();
                cc.at_mut(stretch)
                    .unwrap()
                    .mid
                    .set_class_object(P::Edge, on(on_stretch));
                cc.at_mut(crossing - 1)
                    .unwrap()
                    .end
                    .set_class_object(P::Edge, on(on_crossing));
                cc.at_mut(crossing)
                    .unwrap()
                    .start
                    .set_class_object(P::Edge, on(on_crossing));
                (fb, e)
            };
            let valid = on_stretch == b.seam && on_crossing == b.seam;
            let case = format!(
                "{mids:?} at_end {at_end}, stretch on seam {}, crossing on seam {}",
                on_stretch == b.seam,
                on_crossing == b.seam
            );

            let (mut fb, e) = build();
            let before = classes(&fb, e);
            resolve_grid_crossing(&b.target, &mut fb, e, b.top, b.grid).unwrap();
            assert_eq!(classes(&fb, e) == before, !valid, "{case}");

            let (mut fb, e) = build();
            resolve_grid_crossings(&k, &b.target, &mut fb, e, b.top, b.grid).unwrap();
            let ivls = classes(&fb, e);
            let read = if at_end {
                ivls.last().unwrap().start
            } else {
                ivls[0].end
            };
            let expected = if valid {
                (P::Edge, on(b.seam))
            } else {
                (P::Vertex, Some(on_target(b.grid)))
            };
            assert_eq!((read.point_class(), read.object()), expected, "{case}");
            let [start, end] = fb.brep().edge(e).unwrap().vertices;
            let join = fb.fillet_vertex(if at_end { end } else { start }).unwrap();
            assert!(join.awaits_grid_rollover, "{case}");
            assert_eq!(
                join.point_class_object(),
                Some(EntityRef::Edgeuse(b.continuation)),
                "{case}"
            );
        }
    }
}

/// [`grid_boundary`] takes no witness from a Join named on the shared boundary itself (its
/// contact lies on that boundary: the rail starts on its support's boundary, not off it).
/// A grid Join is named by the continuation's use on the face beyond
/// (`side_edgeuse_across_rolled_edge`: N, never the boundary T1 the rail crosses). Named so,
/// by the back face's use of the corner's third edge (`GridBox::continuation`), the shallow
/// crossing is kept across the seam through the whole resolution, at either end of the rail.
/// Named by the seam's own use on the back face, the Join's interval still ends at the touch,
/// which the walk refuses. Either way the Join stays pending on the edge use it names.
#[test]
fn a_joins_crossing_is_kept_when_named_on_its_continuation_not_on_the_boundary_itself() {
    use super::super::{grid_boundary, resolve_grid_crossings};
    use crate::blend::fillet_classification::FilletBody;
    use PointClassType as P;
    let mut k = Kernel::default();
    let b = GridBox::new(&mut k);
    let back = eu::face(&b.target, b.continuation).unwrap().unwrap();
    // the negative control: the seam's own use on the face beyond
    let on_boundary = edge::edgeuse_of_face(&b.target, b.seam, Some(back))
        .unwrap()
        .unwrap();
    assert_ne!(on_boundary, b.continuation);
    let on_seam = Some(FilletClassObject::Topology(
        FilletBody::Target,
        EntityRef::Edge(b.seam),
    ));
    for (mids, touch, at_end, kinds, crossing) in [
        (
            [P::Unknown, P::Edge, P::Face],
            1,
            false,
            [P::Unknown, P::Face],
            2.0,
        ),
        (
            [P::Face, P::Edge, P::Unknown],
            2,
            true,
            [P::Face, P::Unknown],
            1.0,
        ),
    ] {
        for (named, kept) in [(on_boundary, false), (b.continuation, true)] {
            let case = format!("at_end {at_end}, Join on {named:?}");
            let (mut fb, e) = grid_rail(&k, &b, &mids, touch, on_target(b.grid), Some(at_end));
            let [start, end] = fb.brep().edge(e).unwrap().vertices;
            let join = if at_end { end } else { start };
            fb.fillet_vertex_mut(join)
                .unwrap()
                .set_point_class(P::Edgeuse, Some(EntityRef::Edgeuse(named)));
            let witness = grid_boundary(&b.target, b.top, b.grid, fb.fillet_vertex(join).unwrap());
            assert_eq!(witness.unwrap(), kept.then_some(b.seam), "{case}");
            resolve_grid_crossings(&k, &b.target, &mut fb, e, b.top, b.grid).unwrap();
            let cc = fb.fillet_edge(e).unwrap().curve_class().unwrap();
            let ivls = cc.intervals().to_vec();
            // the Join interval's bound on the face side, where the walk reads its edge
            let bound = if at_end {
                ivls.last().unwrap().start
            } else {
                ivls[0].end
            };
            if kept {
                assert_eq!(
                    shape(&fb, e),
                    (kinds.to_vec(), vec![P::Edge], vec![crossing]),
                    "{case}"
                );
                assert_eq!(bound.object(), on_seam, "{case}");
            } else {
                assert_eq!(
                    (bound.point_class(), bound.object()),
                    (P::Vertex, Some(on_target(b.grid))),
                    "{case}"
                );
            }
            let record = fb.fillet_vertex(join).unwrap();
            assert!(record.awaits_grid_rollover, "{case}");
            assert_eq!(
                record.point_class_object(),
                Some(EntityRef::Edgeuse(named)),
                "{case}"
            );
        }
    }
}

#[test]
fn split_preserves_tolerances_smaller_than_the_zone_default() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let end = f.context().end(rail).unwrap();
    f.fb.brep_mut().edge_mut(rail).unwrap().tolerance = 1e-12;
    f.fb.brep_mut().vertex_mut(end).unwrap().tolerance = 1e-12;
    let (middle, new_rail) = f
        .context()
        .split_rail(id, rail, &mut Script::default())
        .unwrap();
    assert_eq!(f.fb.brep().edge(new_rail).unwrap().tolerance, 1e-12);
    assert_eq!(f.fb.brep().vertex(middle).unwrap().tolerance, 1e-12);
    assert_eq!(f.fb.brep().vertex(end).unwrap().tolerance, 1e-12);
}

#[test]
fn public_support_helper_uses_the_real_surface_intersection() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let start = f.context().start(rail).unwrap();
    let end = f.context().end(rail).unwrap();
    f.fb.brep_mut().vertex_mut(start).unwrap().point = Vec3::Z;
    f.fb.fillet_vertex_mut(start)
        .unwrap()
        .set_status(FilStatus::Processed);
    let eus = f.fb.brep().edge(rail).unwrap().edgeuses.clone();
    for (eu, normal) in eus.into_iter().zip([Vec3::X, Vec3::Y]) {
        let mut geom = FilletGeom::new(&f.k, None, FilletGeomType::Default).unwrap();
        geom.set_fillet_surface(Some(Plane::from_normal(Point3::ZERO, normal).into()));
        let g = f.fb.add_geom(geom);
        f.fb.set_edgeuse_fillet_geom(eu, Some(g)).unwrap();
    }
    super::super::super::p1::compute_support_edge(
        &f.k,
        &mut f.fb,
        &mut f.owners,
        rail,
        id,
        1e-5,
        1e-3,
    )
    .unwrap();
    assert_eq!(f.fb.brep().vertex(end).unwrap().point, Vec3::ZERO);
    assert_eq!(
        f.fb.fillet_vertex(end).unwrap().status(),
        FilStatus::Processed
    );
    let curve = f.fb.brep().edge(rail).unwrap().curve.as_ref().unwrap();
    assert!(
        (curve
            .evaluate_point(&f.k, curve.natural_interval().min())
            .unwrap()
            - Vec3::Z)
            .length()
            < 1e-12
    );
    assert!(
        curve
            .evaluate_point(&f.k, curve.natural_interval().max())
            .unwrap()
            .length()
            < 1e-12
    );
    assert_eq!(curve.owner(), Some(f.owners.edge_owner(rail).unwrap().0));
    assert_eq!(f.owners.notifications.len(), 1);
}

#[test]
fn rollover_trim_uses_the_live_solver_at_its_nonzero_id() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let solver_id = FilletSolverId(37);
    f.fb.geom_mut(id).unwrap().solver = Some(solver_id);
    f.fb.geom_mut(id).unwrap().set_fillet_surface(Some(
        Plane::new(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            crate::math::Vec2::new(1.0, 1.0),
            &crate::geom::extent2d::Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        )
        .into(),
    ));
    Missing.trim_rails(&mut f.context(), id).unwrap();
    for rail in f.fb.geom(id).unwrap().rails.into_iter().flatten() {
        let primary = eu::primary_edgeuse(f.fb.brep(), rail).unwrap().unwrap();
        let uv =
            f.fb.brep()
                .edgeuse(primary)
                .unwrap()
                .uv_trim_curve
                .as_ref()
                .unwrap();
        assert_eq!(
            uv.evaluate_point(&f.k, 0.25).unwrap(),
            Point3::new(0.25, 0.0, 0.0)
        );
    }
    assert!(matches!(
        f.fb.trim_rail_curves_with_solver(&f.k, id, FilletSolverId(0), &f.solver, &f.target),
        Err(SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. })
    ));
}

#[test]
fn rollover_corner_vertex_delegates_to_the_available_geom_port() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    f.fb.geom_mut(id).unwrap().solver = Some(FilletSolverId(37));
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let start = f.context().start(rail).unwrap();
    let r = Missing.corner_vertex(&mut f.context(), start, id);
    // the fixture's corner table is empty: the vertex's corner is not in it
    // a typed blend failure keeps the status of the bare `Upstream` (#13790)
    assert_eq!(r.unwrap_err().upstream_status(), Some(SM_ERR_NULL_POINTER));
}

#[test]
fn rollover_topology_split_preserves_actual_solver_id_and_partial_edits() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    let solver_id = FilletSolverId(37);
    f.fb.geom_mut(id).unwrap().solver = Some(solver_id);
    f.solver.executive = Some(crate::blend::fillet_solver::p1::FilletExecutiveRef);
    for rail in f.fb.geom(id).unwrap().rails.into_iter().flatten() {
        f.fb.fillet_edge_mut(rail)
            .unwrap()
            .set_fillet_edge_type(FilletEdgeType::Rail);
        let uses = f.fb.brep().edge(rail).unwrap().edgeuses.clone();
        for eu in uses {
            f.fb.set_edgeuse_fillet_geom(eu, Some(id)).unwrap();
            let vu = f.fb.brep().edgeuse(eu).unwrap().vertexuse.unwrap();
            let vertex = f.fb.brep().vertexuse(vu).unwrap().vertex.unwrap();
            f.fb.brep_mut()
                .vertex_mut(vertex)
                .unwrap()
                .vertexuses
                .push(vu);
            f.fb.brep_mut().vertexuse_mut(vu).unwrap().owner = VertexuseOwner::Edgeuse(Some(eu));
            f.fb.insert_fillet_vertexuse(vu, crate::blend::fillet_geom::p1::FilletVertexuse::new());
        }
    }
    let rail = f.fb.geom(id).unwrap().rail(0).unwrap();
    let end_use = f.fb.brep().edge(rail).unwrap().edgeuses[1];
    let count = f.fb.geoms().len();
    let err = Missing.topology_split(&mut f.context(), id).unwrap_err();
    // a defect with its reason (#15034) that keeps the bare `Upstream`'s status (#13790)
    assert_eq!(
        (err.operation(), err.blend_failure(), err.upstream_status()),
        (
            "blend::fillet_geom::p5::FilletBrep::make_rail_edgeuse",
            Some(&BlendFailure::Defect {
                why: crate::blend::fillet_geom::p5::SOLVER_NO_EU
            }),
            Some(SM_ERR_NULL_POINTER)
        ),
        "{err:?}"
    );
    let new_geom = f.fb.geoms().last().unwrap();
    assert_eq!(f.fb.geoms().len(), count + 1);
    assert_eq!(new_geom.fillet_solver(), Some(solver_id));
    assert_eq!(new_geom.fillet_geom_type(), FilletGeomType::Default);
    assert!(!f.fb.brep().edge(rail).unwrap().edgeuses.contains(&end_use));
    assert_eq!(f.fb.brep().edgeuse(end_use).unwrap().edge, None);
}

#[test]
fn rollover_recalc_uses_the_real_solver_and_reports_missing_edge_curve() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let id = f.geom;
    f.fb.geom_mut(id).unwrap().solver = Some(FilletSolverId(37));
    let err = Missing
        .recalc(&mut f.context(), id, false, Some(Vec3::Y))
        .unwrap_err();
    assert_eq!(
        (
            err.operation(),
            err.kind() == crate::error::ErrorKind::StageFailed && err.is_defect(),
            err.upstream_status()
        ),
        (
            "blend::fillet_geom::p3::FilletBrep::re_calc_fillet_geom",
            true,
            Some(SM_ERR_NULL_POINTER)
        ),
        "{err:?}"
    );
}

#[test]
fn landed_p3_refinement_is_a_noop_without_small_intervals_and_restores_errors() {
    use super::super::{ClassificationOps, MissingClassification};
    let mut f = Fixture::new([&[0.3, 0.31, 1.0], &[1.0]], false);
    let rail = f.fb.geom(f.geom).unwrap().rail(0).unwrap();
    MissingClassification
        .refine(
            &mut f.solver,
            &f.k,
            &mut f.target,
            &mut f.fb,
            f.geom,
            0,
            rail,
            &[],
        )
        .unwrap();
    let error = MissingClassification
        .refine(
            &mut f.solver,
            &f.k,
            &mut f.target,
            &mut f.fb,
            f.geom,
            0,
            rail,
            &[1],
        )
        .unwrap_err();
    assert_eq!(
        error,
        SolidError::blend_solver(
            "blend::fillet_solver::p3::refine_rail_curve_classification",
            crate::error::blend::SolverFailure::ShortIntervalsNotRemoved { count: 1 }
        )
    );
    let cc = f.fb.fillet_edge(rail).unwrap().curve_class().unwrap();
    assert_eq!(cc.size(), 3);
    assert_eq!(cc.sub_interval(1).unwrap().min(), 0.3);
    assert_eq!(cc.sub_interval(1).unwrap().max(), 0.31);
}

#[test]
fn landed_p3_rail_intersection_reports_the_actual_missing_face_use() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let rail = f.fb.geom(f.geom).unwrap().rail(0).unwrap();
    let vertex = edge::vertex(f.fb.brep(), rail).unwrap().unwrap();
    let a = f.target.add_vertex(Vec3::ZERO).unwrap();
    let b = f.target.add_vertex(Vec3::X).unwrap();
    let side = f.target.add_edge(a, b).unwrap();
    let geom = f.geom;
    let error = Missing
        .rail_x_edge(&mut f.context(), vertex, geom, 0, rail, side, None)
        .unwrap_err();
    assert_eq!(
        error,
        SolidError::blend_solver(
            "blend::fillet_solver::p3::calc_rail_x_edge",
            crate::error::blend::SolverFailure::SideEdgeNotOnRailFace
        )
    );
    assert!(f.owners.notifications.is_empty());
}

#[test]
fn a_rail_without_classification_is_the_callers_input() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let rail = f.fb.geom(f.geom).unwrap().rail(1).unwrap();
    f.fb.fillet_edge_mut(rail).unwrap().set_curve_class(None);
    let id = f.geom;
    let mut script = Script::default();
    let error = f
        .context()
        .process(id, &mut vec![], &mut script)
        .unwrap_err();
    assert_eq!(
        error,
        SolidError::blend_solver(OP, Solver::RailNotClassified { which: 1 })
    );
    assert_eq!(error.kind(), crate::error::ErrorKind::InvalidInput);
    assert!(!error.is_defect(), "{error:?}");
    assert_eq!(error.upstream_status(), Some(SM_ERR_NULL_POINTER));
    assert!(script.calls.is_empty());
}

#[test]
fn an_edge_bounding_no_material_has_no_concavity() {
    let mut f = Fixture::new([&[1.0], &[1.0]], false);
    let a = f.target.add_vertex(Vec3::ZERO).unwrap();
    let b = f.target.add_vertex(Vec3::X).unwrap();
    let wire = f.target.add_edge(a, b).unwrap();
    assert!(!super::super::edge_bounds_material(&f.target, wire).unwrap());
    let error = super::super::is_concave_edge(&f.k, &mut f.target, wire).unwrap_err();
    assert_eq!(
        error,
        SolidError::blend_solver(OP, Solver::EdgeBoundsNoMaterial { edge: wire })
    );
    assert_eq!(error.kind(), crate::error::ErrorKind::Unsupported);
    assert!(!error.is_defect(), "{error:?}");
    assert_eq!(error.upstream_status(), Some(crate::error::SM_ERR));
}

#[test]
fn a_crossing_that_does_not_drop_and_one_too_far_off_keep_one_status_and_split_the_cause() {
    // end_sections_fit's single upstream test `!success || distance > 10 tol` became two
    // causes: the failed drop (checked first) and the drop that lands too far off.
    let missed = SolidError::blend_solver(OP, Solver::CrossingDoesNotDropOnEndSection);
    let far = SolidError::blend_solver(
        OP,
        Solver::CrossingOffEndSection {
            distance: 2e-4,
            limit: 1e-4,
        },
    );
    assert_eq!(missed.kind(), crate::error::ErrorKind::NotFound);
    assert_eq!(far.kind(), crate::error::ErrorKind::NotWithinTolerance);
    for e in [&missed, &far] {
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
    }
    assert_ne!(missed, far);
}

/// A rail's classification intervals.
type Intervals = Vec<crate::intersect::curve_class::p1::CurveInterval<FilletClassObject>>;

/// Each rail classified as given for its face: what the classifier reports over the actual
/// geometry. The fit check asks its context nothing else.
struct ScriptedClasses(Vec<(FaceId, Intervals)>);

impl super::super::RailClassificationContext for ScriptedClasses {
    fn rail_curve(&self, rail: EdgeId) -> FilletClassObject {
        FilletClassObject::Curve(
            crate::blend::fillet_classification::FilletBody::Pseudo,
            rail,
        )
    }
    fn rail_mate_uv_curve(&self, _: &Brep, _: EdgeuseId) -> Option<FilletClassObject> {
        None
    }
    fn classify(
        &mut self,
        k: &Kernel,
        _: &mut Brep,
        _: &Brep,
        face: FaceId,
        class: &mut CurveClassification<FilletClassObject>,
    ) -> Result<()> {
        let (_, intervals) = self
            .0
            .iter()
            .find(|(on, _)| *on == face)
            .ok_or_else(|| SolidError::sm_err("no rail is classified on this face"))?;
        class.set_size(k, intervals.len())?;
        for (index, interval) in intervals.iter().enumerate() {
            *class.at_mut(index)? = *interval;
        }
        Ok(())
    }
    fn corner_type(&self, _: FilletCornerId) -> Result<FilletCornerType> {
        Err(SolidError::sm_err("the fit check resolves no corner"))
    }
    fn corners(&self) -> CornerLookup<'_> {
        CornerLookup::default()
    }
}

/// The fit check of a round along the front top edge `fil` (y = 0) of a 10 mm box, one rail
/// on the top face (z = 10), the other on the front face, its solver's grid vertex the top's
/// far corner (10, 10, 10) when `on_grid`. The top rail runs from x = 11 to x = 1: it passes
/// half the solver's tolerance from the corner at x = 10 and crosses the top's back edge
/// `seam` (y = 10) shallowly at x = 9.99, 0.01 into the span of `fil`. The classifier counts
/// that stretch in the seam's zone on the face, from a touch of the corner. The rail starts
/// at a Join named by the back face's use of the corner's vertical edge (x = y = 10), its
/// continuation beyond `seam`, which awaits the grid rollover when `pending`. The judgement,
/// `seam`, and whether the rail's own classification and its Join are as they were.
fn grid_touch_judged(on_grid: bool, pending: bool) -> (super::super::RailsFit, EdgeId, bool) {
    use crate::blend::fillet_classification::FilletBody;
    use crate::topology::vertex;
    use PointClassType as P;
    let mut k = Kernel::default();
    let mut target =
        crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
            .unwrap();
    let point = Point3::new;
    let corner = |at: Point3| {
        target
            .vertices()
            .ids()
            .find(|&v| vertex::point(&target, v).unwrap().distance(at) < 1e-9)
            .unwrap()
    };
    let joining = |from: VertexId, to: VertexId| {
        target
            .edges()
            .ids()
            .find(|&e| {
                let ends = edge::start_end_vertices(&target, e).unwrap();
                ends == (Some(from), Some(to)) || ends == (Some(to), Some(from))
            })
            .unwrap()
    };
    let grid = corner(point(10.0, 10.0, 10.0));
    let fil = joining(
        corner(point(0.0, 0.0, 10.0)),
        corner(point(10.0, 0.0, 10.0)),
    );
    let seam = joining(grid, corner(point(0.0, 10.0, 10.0)));
    let fil_faces = edge::faces(&target, fil, None).unwrap();
    let seam_faces = edge::faces(&target, seam, None).unwrap();
    let top = *fil_faces.iter().find(|f| seam_faces.contains(f)).unwrap();
    let front = *fil_faces.iter().find(|&&f| f != top).unwrap();
    let back = *seam_faces.iter().find(|&&f| f != top).unwrap();
    let mut solver = FilletSolver::new(1e-5, 1e-3, 0.017);
    solver.edgeuses[0] = edge::edgeuse_of_face(&target, fil, Some(top)).unwrap();
    solver.grid_end = on_grid.then_some(grid);

    let approach = 0.5 * solver.approx_tol_3d;
    let across = |x: f64| point(x, 10.0 + approach / 0.01 * (x - 9.99), 10.0);
    let mut fb = FilletBrep::new();
    let mut geom = FilletGeom::new(&k, None, FilletGeomType::Default).unwrap();
    let mut rails = Vec::new();
    let mut spans = Vec::new();
    for (side, (face, from, to)) in [
        (top, across(11.0), across(1.0)),
        (front, point(9.0, 0.0, 5.0), point(1.0, 0.0, 5.0)),
    ]
    .into_iter()
    .enumerate()
    {
        let r = rail(&k, &mut fb, &[1.0], false);
        let line: Curve = Line::from_points(from, to, 3).into();
        spans.push(line.natural_interval());
        fb.brep_mut().edge_mut(r).unwrap().curve = Some(line);
        let record = fb.fillet_edge_mut(r).unwrap();
        record.set_original_face(Some(face));
        geom.set_rail(side, Some(r));
        rails.push(r);
    }
    solver.fillet_geoms.push(fb.add_geom(geom));
    let [join, _] = fb.brep().edge(rails[0]).unwrap().vertices;
    // the continuation beyond `seam`: N, the back face's other edge at the grid (x = y = 10),
    // between the back and the right face, not on the top
    let n = joining(grid, corner(point(10.0, 10.0, 0.0)));
    let n_faces = edge::faces(&target, n, None).unwrap();
    assert!(
        n_faces.len() == 2
            && n_faces.contains(&back)
            && !n_faces.contains(&top)
            && !n_faces.contains(&front),
        "{n_faces:?}"
    );
    let continuation = edge::edgeuse_of_face(&target, n, Some(back)).unwrap();
    assert!(continuation.is_some());
    let record = fb.fillet_vertex_mut(join).unwrap();
    record.set_point_class(P::Edgeuse, continuation.map(EntityRef::Edgeuse));
    record.awaits_grid_rollover = pending;

    // off the top up to the touch of the corner at x = 10, then on it; the other on its face
    let at_grid = Some(on_target(grid));
    let mut script = Vec::new();
    for (index, face) in [top, front].into_iter().enumerate() {
        let natural = spans[index];
        let touch = (index == 0).then(|| natural.evaluate(0.1));
        let cuts: Vec<f64> = [Some(natural.min()), touch, Some(natural.max())]
            .into_iter()
            .flatten()
            .collect();
        let mut cc = CurveClassification::<FilletClassObject>::new(&k);
        cc.set_size(&k, cuts.len() - 1).unwrap();
        for (i, pair) in cuts.windows(2).enumerate() {
            let ivl = cc.at_mut(i).unwrap();
            ivl.interval.set_min_max(pair[0], pair[1]).unwrap();
        }
        let on_face = FilletClassObject::Topology(FilletBody::Target, EntityRef::Face(face));
        let ivl = cc.at_mut(cuts.len() - 2).unwrap();
        ivl.mid.set_class_object(P::Face, Some(on_face));
        if touch.is_some() {
            let ivl = cc.at_mut(0).unwrap();
            ivl.end.set_class_object(P::Vertex, at_grid);
            let ivl = cc.at_mut(1).unwrap();
            ivl.start.set_class_object(P::Vertex, at_grid);
        }
        script.push((face, cc.intervals().to_vec()));
    }

    let caller = |pseudo: &FilletBrep| {
        let record = pseudo.fillet_edge(rails[0]).unwrap();
        record.curve_class().unwrap().intervals().to_vec()
    };
    let before = caller(&fb);
    let judged = FilletSolver::rails_fit_their_faces_judged_with_ops(
        &mut solver,
        &k,
        &mut target,
        &mut fb,
        &mut ScriptedClasses(script),
        false,
    )
    .unwrap();
    let still_pending = fb.fillet_vertex(join).unwrap().awaits_grid_rollover;
    (
        judged,
        seam,
        caller(&fb) == before && still_pending == pending,
    )
}

/// The fit check judges a grid round's rail by the crossing its rollover recovers
/// (`resolve_grid_crossings`), not by the classifier's touch of the grid vertex. The grid is
/// the corner of the face on the side edge at the filleted edge's end: judged by the touch,
/// the rail of `grid_touch_judged` left past that end and fit, while its rollover rolls over
/// the back edge it actually crosses in the span. Judged by that crossing, it leaves the face
/// between the ends across the back edge, the side edge the rollover reads. Controls: with
/// no grid end, or a Join that awaits no rollover, the touch is judged as classified, as
/// before. Either way the rail's own classification and its Join stay the caller's.
#[test]
fn the_fit_judges_a_grid_touch_by_the_crossing_its_rollover_recovers() {
    use super::super::RailsFit;
    let (judged, seam, kept) = grid_touch_judged(true, true);
    assert_eq!(
        judged,
        RailsFit {
            fit: false,
            rolls_over: false,
            into_material: false,
            boundaries_into_material: false,
            left_across: vec![Some(seam)],
            return_across: Vec::new(),
            continued_cliffs: Vec::new(),
            wraps_past_both_ends: false,
            concave_overflow_trim: false,
            across_cliff_join: false,
        }
    );
    assert!(kept);
    for (on_grid, pending) in [(false, true), (true, false)] {
        let (judged, _, kept) = grid_touch_judged(on_grid, pending);
        let case = format!("on_grid {on_grid}, pending {pending}: {judged:?}");
        assert!(judged.fit && judged.left_across.is_empty(), "{case}");
        assert!(kept, "{case}");
    }
}
