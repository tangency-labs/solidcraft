//! The kernel's validity check: `SmBrep::ValidatePointers`, then `AssertValid` over the whole
//! topology graph, reported a line per failed test.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use solidcore::geom::assert_array::{obj_type_string, AssertArray, AssertReport, ObjectKey};
use solidcore::geom::tol::ANG_TOL_DEG;
use solidcore::math::Point3;
use solidcore::query::self_intersection::{
    find_non_adjacent_crossing, SelfIntersectionProbeOptions,
};
use solidcore::topology::brep::validation::{
    check_brep_local, check_brep_past_tolerances, check_brep_scoped, edge_of_report_key,
    reported_face, vertex_of_report_key, BrepCheck, CheckLevel as KernelCheckLevel, FailureClass,
};

/// What a check holds the tolerance pass to: [`ValidityScope::Stitched`] for a body a stitch produced.
pub use solidcore::topology::brep::validation::ValidityScope;
use solidcore::topology::edgeuse::p1::blend_gap_samples;
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::Brep;
use solidcore::topology::NamingScheme;
use solidcore::topology::{EdgeId, FaceId};
use solidcore::EntityRef;
use solidcore::SolidError;

use crate::body::Body;
use crate::order::Order;
use crate::session::{measure_body_mapped, measure_body_taken, read_body};
use crate::{Error, Result};

/// How many of solidcore's tests to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckLevel {
    /// The fewest: topology and pointers, no geometry.
    Basic = 0,
    /// Adds the geometry checks (gaps between vertices, edges and faces against tolerances).
    Geometry = 1,
    /// Every test, the slow ones too.
    All = 2,
}

/// What solidcore's check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    /// Failed tests; 0 means solidcore finds the body valid.
    pub failures: usize,
    /// One line per failed test, such as
    /// `SmBrep::Test #82 Tolerance: Vertex tolerance relative to brep tolerance (offset=2, tolerance=0.01) [owner SmVertex]`.
    /// A line about a face names it as `[face N]`, one about an edge, its uses, trims or curve
    /// ends with `[edge N]`, and one about a vertex with `[vertex N at X Y Z]`: N is its place in
    /// the body's own face, edge or vertex order ([`Body::own_order`]), and X Y Z the vertex's
    /// point, digits enough to read the same numbers back.
    pub text: String,
}

impl CheckReport {
    /// Whether no test failed.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.failures == 0
    }

    /// The number of each failed test, line by line (`SmBrep::Test #82 …` is 82); a line without
    /// one is left out.
    #[must_use]
    pub fn failed_tests(&self) -> Vec<u32> {
        self.text
            .lines()
            .filter_map(|l| {
                let rest = l.split_once("Test #")?.1;
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                digits.parse().ok()
            })
            .collect()
    }
}

impl std::fmt::Display for CheckReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_valid() {
            f.write_str("valid")
        } else {
            write!(f, "{} failed tests:\n{}", self.failures, self.text)
        }
    }
}

/// An edge of a body that runs through the inside of one of its faces ([`Body::first_crossing`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    /// The edge's index in the body's record.
    pub edge: Option<usize>,
    /// The face's index in the body's record.
    pub face: Option<usize>,
    /// A point where the edge passes through the face, in mm.
    pub at: [f64; 3],
}

/// Two faces of a body that share no edge and cross ([`Body::first_faces_crossing`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacesCrossing {
    /// The faces' indices in the body's record.
    pub faces: [Option<usize>; 2],
    /// A point of the curve along which they cross, in mm.
    pub at: [f64; 3],
}

/// Two faces of a body that run into each other ([`Body::faces_run_into`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacesMeet {
    /// The face asked about, by its index in the body's record.
    pub face: usize,
    /// The face it runs into, by its index in the body's record.
    pub other: usize,
    /// A point inside both, in mm.
    pub at: [f64; 3],
}

impl crate::session::Answer for Vec<FacesMeet> {}

/// A face of a body that passes through another ([`Body::faces_through_others`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceCrossing {
    /// The face asked about, by its index in the body's record.
    pub face: usize,
    /// The face it passes through, by its index in the body's record.
    pub through: usize,
    /// A point where they cross, inside both, in mm.
    pub at: [f64; 3],
}

/// What [`Body::faces_through_others`] finds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FacesThrough {
    /// The crossings, one for each curve in which two faces cross.
    pub crossings: Vec<FaceCrossing>,
    /// The pairs of faces (by record index) whose intersection could not be computed.
    pub unread: Vec<(usize, usize)>,
}

impl crate::session::Answer for FacesThrough {}

/// Why [`Body::check`] could not run.
enum Refusal {
    /// A test the kernel has not ported (its [`SolidError::Unported`]).
    Unported(&'static str),
    /// A body whose geometry owners' identities the check cannot know.
    Naming,
    /// An entity with no copy in the body's copy: the copy broke its own contract.
    Exception,
}

impl Refusal {
    /// As the operation's error.
    fn error(&self) -> Error {
        match self {
            Refusal::Unported(upstream) => Error::Unported(upstream),
            Refusal::Naming => Error::Unsupported("the body names its geometry owners by its maker's keys, which the check cannot know"),
            Refusal::Exception => Error::Exception,
        }
    }
}

/// A check that could not run is a failed call: the failure callback gets it.
impl crate::session::Answer for std::result::Result<BrepCheck, Refusal> {
    fn refusal(&self) -> Option<Error> {
        self.as_ref().err().map(Refusal::error)
    }
}

impl Body {
    /// Runs the kernel's validity check at `level`, on a copy of the body (the check takes the
    /// kernel's `&mut Brep`; a panic in it leaves the body as it was). A body that fails it is
    /// still `Ok`, with the failures in the report; `Err` means the check could not run.
    ///
    /// # Errors
    /// [`Error::Unported`] while a test it reaches is unported, [`Error::Unsupported`] for a
    /// body named by its maker's keys (each handed to the failure callback);
    /// [`Error::Exception`] if the kernel skipped the topology test after a clean pointer check;
    /// those of the session's call.
    pub fn check(&self, level: CheckLevel) -> Result<CheckReport> {
        self.check_scoped(level, ValidityScope::Body)
    }

    /// [`Body::check`] with the tolerance pass held to `scope`: [`ValidityScope::Body`] is
    /// [`Body::check`]; [`ValidityScope::Stitched`] for a body a stitch produced, whose edges'
    /// tolerances the stitch set.
    ///
    /// # Errors
    /// Those of [`Body::check`].
    pub fn check_scoped(&self, level: CheckLevel, scope: ValidityScope) -> Result<CheckReport> {
        let (checked, owners) = self.kernel_check(level, scope)?;
        report(checked, &owners)
    }

    /// The tests that fail in this body in more places than in `before`, the body it was made from,
    /// each by the kernel's name (`SmSurface::Test #1 Bad Surf FlatCorner`): the kernel's own
    /// comparison ([`BrepCheck::failures_beyond`]), by the test and the kind of thing it is about,
    /// not which one. Empty where this body fails nothing `before` does not. Runs [`Body::check`]'s
    /// check on both.
    ///
    /// # Errors
    /// Those of [`Body::check`].
    pub fn fails_beyond(&self, before: &Body, level: CheckLevel) -> Result<Vec<String>> {
        let found = |b: &Body| -> Result<BrepCheck> {
            b.kernel_check(level, ValidityScope::Body)?
                .0
                .map_err(|r| r.error())
        };
        let (now, was) = (found(self)?, found(before)?);
        Ok(now
            .failures_beyond(&was)
            .into_iter()
            .map(|(class, _)| class_name(&now, class))
            .collect())
    }

    /// The kernel's check of a copy of the body, or why it was refused, and the faces and edges
    /// its failures are about.
    fn kernel_check(
        &self,
        level: CheckLevel,
        scope: ValidityScope,
    ) -> Result<(std::result::Result<BrepCheck, Refusal>, Owners)> {
        let lv = kernel_level(level);
        // the body's own naming scheme: the copy the check runs on is named afresh
        let guard = self.lock();
        let unknown = guard.naming() == NamingScheme::Unknown;
        let trusted_record = guard.trusted_record();
        drop(guard);
        let mut owners = Owners::default();
        let checked = measure_body_mapped("check", self, |k, b, map| {
            if trusted_record {
                b.set_validate_only(true);
            }
            if !unknown && lv.code() > 0 {
                take_blend_gaps_side_by_side(k, b, lv, scope);
            }
            let checked = answer(unknown, || check_brep_scoped(k, b, lv, scope))?;
            if let Ok(c) = &checked {
                if c.failures().next().is_some() {
                    owners = Owners::of(b, map, &self.own_order(), c);
                }
            }
            Ok(checked)
        })?;
        Ok((checked, owners))
    }

    /// Whether a UV trim of the body reads as having a span of one point by its face's surface
    /// at the middle of the trim
    /// ([`solidcore::topology::brep::validation::has_trim_pole_at_middle`]), which the check's
    /// own test no longer takes on its own.
    ///
    /// # Errors
    /// Those of the session's call on the body.
    pub fn has_trim_pole_at_middle(&self) -> Result<bool> {
        read_body("trim poles", self, |k, b| {
            solidcore::topology::brep::validation::has_trim_pole_at_middle(k, b)
        })
    }

    /// The first edge of the body that runs through the inside of one of its faces
    /// ([`solidcore::topology::brep::validation::crossing::first_crossing`]): two of its faces
    /// cross. Not part of [`Body::check`], which runs after every feature: this costs a
    /// curve/surface solve for each edge lying against a face it does not bound, so it is asked
    /// for on its own (a check on request, a certified export). The edge and the face are given
    /// as indices in the record `order` is the [`Order`] of (`None` for one it does not name).
    ///
    /// # Errors
    /// Those of the session's call on the body.
    pub fn first_crossing(&self, order: &Order) -> Result<Option<Crossing>> {
        self.crossing_by(
            order,
            solidcore::topology::brep::validation::crossing::first_crossing,
        )
    }

    /// [`Body::first_crossing`] of every face, a sheet's too
    /// ([`solidcore::topology::brep::validation::crossing::first_crossing_of_any_face`]): of a sheet
    /// body, whose faces bound no solid, [`Body::first_crossing`] tells nothing.
    ///
    /// # Errors
    /// Those of the session's call on the body.
    pub fn first_sheet_crossing(&self, order: &Order) -> Result<Option<Crossing>> {
        self.crossing_by(
            order,
            solidcore::topology::brep::validation::crossing::first_crossing_of_any_face,
        )
    }

    /// The crossing `find` finds first, in the indices of the record `order` is of.
    fn crossing_by(
        &self,
        order: &Order,
        find: fn(
            &solidcore::Kernel,
            &Brep,
        ) -> solidcore::Result<
            Option<solidcore::topology::brep::validation::crossing::Crossing>,
        >,
    ) -> Result<Option<Crossing>> {
        read_body("crossing faces", self, |k, b| {
            let found = find(k, b)?;
            Ok(found.map(|c| Crossing {
                edge: order.edges.iter().position(|e| *e == c.edge),
                face: order.faces.iter().position(|f| *f == c.face),
                at: [c.at.x, c.at.y, c.at.z],
            }))
        })
    }

    /// The first two faces of the body that share no edge and cross inside both of them
    /// ([`solidcore::query::self_intersection::find_non_adjacent_crossing`]), sheets included, also
    /// where no edge runs through a face, which [`Body::first_crossing`] needs. Faces that only
    /// touch do not cross. `marks` holds each face's marks, in the order of the record `order` is
    /// the [`Order`] of: two faces with a mark in common are not compared. At most `max_pairs` pairs
    /// of faces whose boxes meet are intersected; a crossing past them is not found, nor one
    /// between two faces the kernel cannot intersect.
    ///
    /// # Errors
    /// Those of the session's call on the body and of copying it.
    pub fn first_faces_crossing(
        &self,
        order: &Order,
        marks: &[Vec<u32>],
        max_pairs: usize,
    ) -> Result<Option<FacesCrossing>> {
        let options = SelfIntersectionProbeOptions::default()
            .with_max_pair_tests(max_pairs)
            .with_marks(order.faces.iter().copied().zip(marks.iter().cloned()));
        read_body("crossing face pairs", self, |k, b| {
            let mut copy = b.clone_for_trial_keeping_definitions()?;
            let found = k.with_diagnostic_query(|query| {
                find_non_adjacent_crossing(query, &mut copy, &options)
            })?;
            Ok(found.map(|c| {
                let at = c.point();
                FacesCrossing {
                    faces: c
                        .faces()
                        .map(|face| order.faces.iter().position(|f| *f == face)),
                    at: [at.x, at.y, at.z],
                }
            }))
        })
    }

    /// Where each of the record faces `faces` passes through another face of the body, a sheet's
    /// included ([`solidcore::topology::brep::validation::crossing::faces_through_others`]): one
    /// for each curve in which two of them cross. Faces that share an edge, touch, or end on one
    /// another do not cross. It costs a surface/surface solve for each pair whose boxes meet, so
    /// it is asked for the faces an operation changed, not after every feature for all.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the record's faces; those of the session's call on
    /// the body, a stop among them.
    pub fn faces_through_others(&self, order: &Order, faces: &[usize]) -> Result<FacesThrough> {
        let ids = faces
            .iter()
            .map(|&f| crate::order::face(order, f))
            .collect::<Result<Vec<_>>>()?;
        read_body("faces through others", self, |k, b| {
            let found =
                solidcore::topology::brep::validation::crossing::faces_through_others(k, b, &ids)?;
            let index = |f: FaceId| order.faces.iter().position(|x| *x == f);
            Ok(FacesThrough {
                crossings: found
                    .crossings
                    .iter()
                    .filter_map(|c| {
                        Some(FaceCrossing {
                            face: index(c.face)?,
                            through: index(c.through)?,
                            at: [c.at.x, c.at.y, c.at.z],
                        })
                    })
                    .collect(),
                unread: found
                    .unread
                    .iter()
                    .filter_map(|(f, g)| Some((index(*f)?, index(*g)?)))
                    .collect(),
            })
        })
    }

    /// Whether the body passes through itself at one of `count` planes between each two neighbours
    /// of `planes`, each a point and a normal
    /// ([`solidcore::topology::brep::validation::slices::crosses_between`]). It finds walls that
    /// pass through each other where no edge does, which [`Body::first_crossing`] does not.
    ///
    /// # Errors
    /// Those of the session's call on the body and of cutting it.
    pub fn crosses_between(&self, planes: &[([f64; 3], [f64; 3])], count: u32) -> Result<bool> {
        let planes: Vec<_> = planes
            .iter()
            .map(|(p, n)| ((*p).into(), (*n).into()))
            .collect();
        read_body("crossing slices", self, |k, b| {
            solidcore::topology::brep::validation::slices::crosses_between(k, b, &planes, count)
        })
    }

    /// The faces that the record faces `faces` (`order`, the [`Order`] of this body's record) run
    /// into, faces sharing no edge with them that they cross or lie on
    /// ([`solidcore::topology::brep::validation::crossing::faces_run_into`]): for an edit that
    /// moved `faces` of a sound body without looking at the rest of it. [`Body::check`] compares
    /// no face with another, so it lets such a body pass.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the record's faces, or naming one the body does not
    /// have; the kernel's error.
    pub fn faces_run_into(&self, order: &Order, faces: &[usize]) -> Result<Vec<FacesMeet>> {
        let mut picked = Vec::new();
        for &i in faces {
            let f = crate::order::face(order, i)?;
            if self.lock().face(f).is_err() {
                return Err(Error::Argument);
            }
            picked.push(f);
        }
        read_body("faces running into others", self, |k, b| {
            let found =
                solidcore::topology::brep::validation::crossing::faces_run_into(k, b, &picked)?;
            let index = |f| order.faces.iter().position(|g| *g == f);
            Ok(found
                .iter()
                .filter_map(|m| {
                    Some(FacesMeet {
                        face: index(m.face)?,
                        other: index(m.other)?,
                        at: [m.at.x, m.at.y, m.at.z],
                    })
                })
                .collect())
        })
    }

    /// [`Body::check_scoped`] of a body nobody else reads, which it takes: the check runs on the
    /// body's own B-rep rather than on a copy of it (the copy [`Body::check_scoped`] makes so
    /// that the body it was asked about keeps nothing of the check). For a caller that made
    /// this body as a copy to check: the same tests on the same B-rep, so the same report, with
    /// one copy of the body fewer. A test reported on an edge names it by its index in this
    /// body's edge order, as [`Body::check_scoped`] names the body's own.
    ///
    /// # Errors
    /// Those of [`Body::check`].
    pub fn check_scoped_taken(
        self,
        level: CheckLevel,
        scope: ValidityScope,
    ) -> Result<CheckReport> {
        self.checked_taken(level, scope, check_brep_scoped, report)
    }

    /// [`Body::check_scoped_taken`] that does not stop at an edge or a vertex held too wide for
    /// the body's tolerance (`SmBrep` tests 59 and 82): the pointer check reports those and
    /// skips `AssertValid`, so every other fault of the body stays hidden behind them. Where
    /// they are all it found, the report has their lines and then `AssertValid`'s, without the
    /// "skipped" line. For any other body it is the report of [`Body::check_scoped_taken`].
    ///
    /// # Errors
    /// Those of [`Body::check`].
    pub fn check_past_tolerances_taken(self, level: CheckLevel) -> Result<CheckReport> {
        self.checked_taken(
            level,
            ValidityScope::Body,
            check_brep_past_tolerances,
            report_past_tolerances,
        )
    }

    /// `check` run on this body's own B-rep, said by `said`.
    fn checked_taken(
        self,
        level: CheckLevel,
        scope: ValidityScope,
        check: KernelCheck,
        said: Said,
    ) -> Result<CheckReport> {
        let lv = kernel_level(level);
        let guard = self.lock();
        let unknown = guard.naming() == NamingScheme::Unknown;
        let trusted_record = guard.trusted_record();
        drop(guard);
        let mut owners = Owners::default();
        let checked = measure_body_taken("check", self, |k, b| {
            if trusted_record {
                b.set_validate_only(true);
            }
            if !unknown && lv.code() > 0 {
                take_blend_gaps_side_by_side(k, b, lv, scope);
            }
            let checked = answer(unknown, || check(k, b, lv, scope))?;
            if let Ok(c) = &checked {
                if c.failures().next().is_some() {
                    owners = Owners::own(b, c);
                }
            }
            Ok(checked)
        })?;
        said(checked, &owners)
    }

    /// Diagnose a tight UV trim on a result whose ordinary full check already
    /// refused it. Return its edge in the supplied record order, if exact.
    ///
    /// # Errors
    /// As for a session check on a copy of this body.
    pub fn tight_uv_trim_edge(&self, order: &Order) -> Result<Option<usize>> {
        let guard = self.lock();
        let known = guard.naming() != NamingScheme::Unknown;
        let trusted = guard.trusted_record();
        drop(guard);
        if !known {
            return Ok(None);
        }
        measure_body_mapped("locate refused UV trim", self, |k, copy, map| {
            if trusted {
                copy.set_validate_only(true);
            }
            let check = check_brep_scoped(k, copy, KernelCheckLevel::Level2, ValidityScope::Body)?;
            let Some(edge) = check.tight_uv_trim_edge(copy) else {
                return Ok(None);
            };
            let Ok(Some(EntityRef::Edge(source))) = map.get_at(Some(EntityRef::Edge(edge))) else {
                return Ok(None);
            };
            Ok(order.edges.iter().position(|id| *id == source))
        })
    }

    /// The tests [`Body::check`] runs of some of the body's entities and of no other
    /// ([`check_brep_local`]): the faces record indices `faces` name through `order` (the
    /// [`Order`] of this body's record), with their loops, and the edges `edges` names, with the
    /// vertices at their ends and the tolerance pass on their uses (the gaps between each edge,
    /// its vertices and its faces); not the pointer check, the tolerance pass on other edges or
    /// the body's, regions' and shells' own tests. For an edit of a body that passed
    /// [`Body::check`], with `faces` the faces it changed (and those beside an edge it changed)
    /// and `edges` the edges it changed, it runs every test of the whole check on what the edit
    /// made but those body-wide ones, in the time those entities take rather than the body's; it
    /// proves nothing of the rest.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the record's faces or edges, or naming one the body
    /// does not have; those of [`Body::check`].
    pub fn check_local(
        &self,
        order: &Order,
        faces: &[usize],
        edges: &[usize],
        level: CheckLevel,
    ) -> Result<CheckReport> {
        let lv = kernel_level(level);
        let (picked_faces, picked_edges) = {
            let b = self.lock();
            let mut fs: Vec<FaceId> = Vec::new();
            for &i in faces {
                let f = crate::order::face(order, i)?;
                if b.face(f).is_err() {
                    return Err(Error::Argument);
                }
                fs.push(f);
            }
            let mut es: Vec<EdgeId> = Vec::new();
            for &i in edges {
                let e = crate::order::edge(order, i)?;
                if b.edge(e).is_err() {
                    return Err(Error::Argument);
                }
                es.push(e);
            }
            (fs, es)
        };
        let unknown = self.lock().naming() == NamingScheme::Unknown;
        let mut owners = Owners::default();
        let checked = measure_body_mapped("check local", self, |k, b, map| {
            // the copy's ids are its own: the entities are mapped to their copies
            let faces = crate::split::copies_of(map, &picked_faces, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            });
            let edges = crate::split::copies_of(map, &picked_edges, EntityRef::Edge, |e| match e {
                EntityRef::Edge(x) => Some(x),
                _ => None,
            });
            let (Some(faces), Some(edges)) = (faces, edges) else {
                return Ok(Err(Refusal::Exception));
            };
            let checked = answer(unknown, || check_brep_local(k, b, lv, &faces, &edges))?;
            if let Ok(c) = &checked {
                if c.failures().next().is_some() {
                    owners = Owners::of(b, map, &self.own_order(), c);
                }
            }
            Ok(checked)
        })?;
        report(checked, &owners)
    }

    /// Those of the record faces `faces` (`order`, the [`Order`] of this body's record) with a
    /// loop that runs across itself, in the order given
    /// ([`solidcore::topology::face::assert_tests::loop_crosses_itself`]): a bow-tie loop, which
    /// [`Body::check`] lets pass, since its test of crossing loops (test 38) compares two loops.
    /// Runs on a copy; the body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the record's faces, or naming one the body does not
    /// have; the kernel's error.
    pub fn faces_with_crossing_loop(&self, order: &Order, faces: &[usize]) -> Result<Vec<usize>> {
        let picked = {
            let b = self.lock();
            let mut fs: Vec<FaceId> = Vec::new();
            for &i in faces {
                let f = crate::order::face(order, i)?;
                if b.face(f).is_err() {
                    return Err(Error::Argument);
                }
                fs.push(f);
            }
            fs
        };
        let crossing = measure_body_mapped("faces with crossing loop", self, |k, b, map| {
            let Some(copies) =
                crate::split::copies_of(map, &picked, EntityRef::Face, |e| match e {
                    EntityRef::Face(f) => Some(f),
                    _ => None,
                })
            else {
                return Err(SolidError::InvalidInput {
                    operation: "faces_with_crossing_loop",
                    reason: "a face has no copy",
                });
            };
            let mut found = Vec::new();
            for (at, f) in copies.into_iter().enumerate() {
                if solidcore::topology::face::assert_tests::loop_crosses_itself(k, b, f)? {
                    found.push(at);
                }
            }
            Ok(found)
        })?;
        Ok(crossing
            .into_iter()
            .filter_map(|at| faces.get(at).copied())
            .collect())
    }

    /// The flat corners of record face `face`'s surface (`order`): the corners of its natural
    /// domain where its u and v derivatives are parallel, to the angle the surface's check holds
    /// them to ([`ANG_TOL_DEG`]; `Surface::flat_corners`, test #1 of a surface's check), as
    /// points; empty for a face without a surface or with none. A corner where a derivative
    /// vanishes (a side collapsed to a point) is no flat corner. The body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; the kernel's error.
    pub fn face_flat_corners(&self, order: &Order, face: usize) -> Result<Vec<[f64; 3]>> {
        let f = crate::order::face(order, face)?;
        read_body("face_flat_corners", self, |k, b| {
            let Some(surface) = b.face(f)?.surface.as_ref() else {
                return Ok(Vec::new());
            };
            let found = surface.flat_corners(k, ANG_TOL_DEG, true)?;
            let points = found.points.unwrap_or([solidcore::Vec3::UNDEF; 4]);
            Ok(FLAT_CORNER_BITS
                .iter()
                .zip(points)
                .filter(|(bit, p)| found.flags & **bit != 0 && !p.is_undef())
                .map(|(_, p)| [p.x, p.y, p.z])
                .collect())
        })
    }
}

/// [`FlatCorners::flags`](solidcore::surface::surface::p7::FlatCorners::flags)'s bit for each corner of
/// [`FlatCorners::points`](solidcore::surface::surface::p7::FlatCorners::points), in that order.
const FLAT_CORNER_BITS: [u32; 4] = [1, 2, 4, 8];

/// The kernel's level for `level`.
const fn kernel_level(level: CheckLevel) -> KernelCheckLevel {
    match level {
        CheckLevel::Basic => KernelCheckLevel::Level0,
        CheckLevel::Geometry => KernelCheckLevel::Level1,
        CheckLevel::All => KernelCheckLevel::Level2,
    }
}

/// Takes the edge/face gap samples a check of `b` would take of the edges on its procedural
/// blend faces ([`blend_gap_samples`]) side by side, on the session's kernels, into the memos `k`
/// reads; the check then reads each one from there instead of taking them one after another.
///
/// Each sample drops every point of a round's rail onto the round's exact definition, a station
/// solve per point, and is a function of the geometry and kernel inputs its key names only
/// ([`solidcore::topology::edgeuse::p1::BlendGapSample::take`]): taken on another kernel, it is
/// the sample the check takes. So the check's result is the same; only its time differs. The
/// check after a round that meets an earlier one (two rim rounds sharing a rail) took three
/// such samples of about 120 ms each, one after another.
///
/// Nothing here can change the check: a sample that fails to be taken is left to the check,
/// which takes it as before (and meets the same failure).
fn take_blend_gaps_side_by_side(
    k: &mut solidcore::Kernel,
    b: &Brep,
    level: KernelCheckLevel,
    scope: ValidityScope,
) {
    let stitched = scope == ValidityScope::Stitched;
    let Ok(samples) = blend_gap_samples(k, b, level.code(), stitched) else {
        return;
    };
    if samples.len() < 2 {
        return;
    }
    // the workers read and keep `k`'s memos for the call, then have their own back
    let memos = k.shared_memos();
    let _ = crate::session::run_parallel(k, samples, |wk, sample| {
        let own = wk.shared_memos();
        wk.share_memos(&memos);
        // (a failure is the check's to meet: the other samples are still taken)
        let _ = sample.take(wk);
        wk.share_memos(&own);
        Ok(())
    });
}

/// The kernel's check `run`, or why it cannot run: a body whose naming is `unknown`, or a test
/// not ported.
fn answer(
    unknown: bool,
    run: impl FnOnce() -> solidcore::Result<BrepCheck>,
) -> solidcore::Result<std::result::Result<BrepCheck, Refusal>> {
    if unknown {
        return Ok(Err(Refusal::Naming));
    }
    match run() {
        Err(e @ SolidError::Unported { upstream, .. }) => {
            // the refusal keeps the kernel's code ([`crate::session::noted`])
            drop(crate::session::noted(
                &e,
                Refusal::Unported(upstream).error(),
            ));
            Ok(Err(Refusal::Unported(upstream)))
        }
        r => r.map(Ok),
    }
}

/// One of the kernel's checks of a B-rep.
type KernelCheck = fn(
    &mut solidcore::Kernel,
    &mut Brep,
    KernelCheckLevel,
    ValidityScope,
) -> solidcore::Result<BrepCheck>;

/// How a check's answer is said ([`report`]).
type Said = fn(std::result::Result<BrepCheck, Refusal>, &Owners) -> Result<CheckReport>;

/// The places of a checked body's entities in the order the check's reports name them by.
type Places = BTreeMap<EntityRef, usize>;

/// The place of each of `entities` in turn, `None` for one the checked body does not have.
fn places(entities: impl Iterator<Item = Option<EntityRef>>) -> Places {
    let placed = entities.enumerate();
    placed.filter_map(|(i, e)| Some((e?, i))).collect()
}

/// The face, the edge and the vertex, by their places in the body's own order, that the objects
/// a check names stand for: a face itself, an edge, its uses and their trims, and the curve
/// the edge owns, and a vertex itself.
#[derive(Default)]
struct Owners {
    faces: BTreeMap<ObjectKey, usize>,
    edges: BTreeMap<ObjectKey, usize>,
    vertices: BTreeMap<ObjectKey, (usize, Point3)>,
}

impl Owners {
    /// The owners of the keys `check`'s failed reports name, by the identities the check ran on
    /// `b`, a copy of the body that `map` maps the faces, edges and vertices of `originals` to,
    /// gives them.
    fn of(b: &Brep, map: &CopyBrepMap<EntityRef>, originals: &Order, check: &BrepCheck) -> Self {
        let copy = |original| map.get_at(Some(original)).ok().flatten();
        let faces = originals.faces.iter().map(|f| copy(EntityRef::Face(*f)));
        let edges = originals.edges.iter().map(|e| copy(EntityRef::Edge(*e)));
        let vertices = originals
            .vertices
            .iter()
            .map(|v| copy(EntityRef::Vertex(*v)));
        Self::named(b, check, &places(faces), &places(edges), &places(vertices))
    }

    /// [`Owners::of`] for a check that ran on the body itself ([`Body::check_scoped_taken`]):
    /// each face, edge and vertex is its own original.
    fn own(b: &Brep, check: &BrepCheck) -> Self {
        let faces = b.face_list().iter().map(|f| Some(EntityRef::Face(*f)));
        let edges = b.edge_list().iter().map(|e| Some(EntityRef::Edge(*e)));
        let vertices = b.vertex_list().iter().map(|v| Some(EntityRef::Vertex(*v)));
        Self::named(b, check, &places(faces), &places(edges), &places(vertices))
    }

    /// The owners in `check`'s failed reports, `faces`, `edges` and `vertices` giving the places
    /// of `b`'s.
    fn named(
        b: &Brep,
        check: &BrepCheck,
        faces: &Places,
        edges: &Places,
        vertices: &Places,
    ) -> Self {
        let mut owners = Self::default();
        for r in check.failures() {
            if let (Some(key), Some(face)) = (r.owner, reported_face(r)) {
                if let Some(place) = faces.get(&EntityRef::Face(face)) {
                    owners.faces.insert(key, *place);
                }
            }
            if let Some(key) = r.owner {
                let vertex = vertex_of_report_key(b, key).map(EntityRef::Vertex);
                let point = vertex_of_report_key(b, key).and_then(|v| b.vertex(v).ok());
                let place = vertex.and_then(|v| vertices.get(&v));
                if let (Some(place), Some(v)) = (place, point) {
                    owners.vertices.insert(key, (*place, v.point));
                }
            }
            for key in [r.owner, r.other, r.reporter].into_iter().flatten() {
                let edge = edge_of_report_key(b, key).map(EntityRef::Edge);
                if let Some(place) = edge.and_then(|e| edges.get(&e)) {
                    owners.edges.insert(key, *place);
                }
            }
        }
        owners
    }

    /// The face `r` is about: its owner, where that is one.
    fn face_of(&self, r: &AssertReport) -> Option<usize> {
        self.faces.get(&r.owner?).copied()
    }

    /// The edge `r` is about: the first of its owner, other and reporter object that is one.
    fn edge_of(&self, r: &AssertReport) -> Option<usize> {
        [r.owner, r.other, r.reporter]
            .into_iter()
            .flatten()
            .find_map(|key| self.edges.get(&key).copied())
    }

    /// The vertex `r` is about and its point: its owner, where that is one.
    fn vertex_of(&self, r: &AssertReport) -> Option<(usize, Point3)> {
        self.vertices.get(&r.owner?).copied()
    }
}

/// The kernel's check `c` as the capi reports it.
fn report(c: std::result::Result<BrepCheck, Refusal>, owners: &Owners) -> Result<CheckReport> {
    let c = match c {
        Ok(c) => c,
        Err(r) => return Err(r.error()),
    };
    let mut text = String::new();
    let mut failures = 0usize;
    collect(&c.pointer_reports, owners, &mut text, &mut failures);
    if !c.pointers.is_passed() && failures == 0 {
        failures += 1;
        let _ = writeln!(text, "SmBrep::ValidatePointers failed without a report");
    }
    if failures > 0 {
        // The capi does not run AssertValid after a failed pointer check. check_brep runs it
        // when the pointer check failed without a report; that result is dropped here, as the
        // capi never computes it.
        text.push_str("AssertValid skipped: ValidatePointers failed\n");
    } else {
        let Some(ok) = c.assert_valid else {
            // the kernel's own contract broken: AssertValid runs after a clean pointer check
            return Err(Error::Exception);
        };
        collect(&c.reports, owners, &mut text, &mut failures);
        if !ok && failures == 0 {
            failures += 1;
            text.push_str("SmBrep::AssertValid failed without a report\n");
        }
    }
    Ok(CheckReport { failures, text })
}

/// [`report`] of [`check_brep_past_tolerances`]: where `AssertValid` ran although the pointer
/// check reported failures, its lines follow theirs.
fn report_past_tolerances(
    c: std::result::Result<BrepCheck, Refusal>,
    owners: &Owners,
) -> Result<CheckReport> {
    match c {
        Ok(c) if c.assert_valid.is_some() && c.pointers.is_passed() => {
            let mut text = String::new();
            let mut failures = 0usize;
            collect(&c.pointer_reports, owners, &mut text, &mut failures);
            let widths = failures;
            collect(&c.reports, owners, &mut text, &mut failures);
            if c.assert_valid == Some(false) && failures == widths {
                failures += 1;
                text.push_str("SmBrep::AssertValid failed without a report\n");
            }
            Ok(CheckReport { failures, text })
        }
        c => report(c, owners),
    }
}

/// A failure class of `check` by the kernel's name for its test, without the values it found.
fn class_name(check: &BrepCheck, class: FailureClass) -> String {
    let of_class = |r: &&AssertReport| {
        class
            == FailureClass::Report {
                reporting_type: r.reporting_type,
                list_index: r.list_index,
                test_index: r.test_index,
                owner_type: r.owner_type,
            }
    };
    match (check.failures().find(of_class), class) {
        (Some(r), _) => format!(
            "{}::Test #{} {}",
            obj_type_string(r.reporting_type),
            r.test_index,
            r.name
        ),
        (None, FailureClass::Pointers(_)) => "SmBrep::ValidatePointers".to_owned(),
        (None, FailureClass::AssertValidSkipped) => "AssertValid skipped".to_owned(),
        (None, FailureClass::AssertValidWithoutReport | FailureClass::Report { .. }) => {
            "SmBrep::AssertValid".to_owned()
        }
    }
}

/// The capi's `text()`: an empty string reads as `?`.
fn text(s: &str) -> &str {
    if s.is_empty() {
        "?"
    } else {
        s
    }
}

/// The capi's `line()`: `<reporting type>::Test #<n> <name>: <message> [owner <type>]`, the owner
/// tag only when the report names the owner's type.
fn report_line(r: &AssertReport, owners: &Owners) -> String {
    let msg = r.format_log_message();
    let mut s = format!(
        "{}::Test #{} {}: {}",
        text(obj_type_string(r.reporting_type)),
        r.test_index,
        text(r.name),
        text(&msg)
    );
    if let Some(owner) = r.owner_type_string.filter(|o| !o.is_empty()) {
        s.push_str(" [owner ");
        s.push_str(owner);
        s.push(']');
    }
    if let Some(face) = owners.face_of(r) {
        let _ = write!(s, " [face {face}]");
    }
    if let Some(edge) = owners.edge_of(r) {
        let _ = write!(s, " [edge {edge}]");
    }
    if let Some((vertex, p)) = owners.vertex_of(r) {
        let _ = write!(s, " [vertex {vertex} at {} {} {}]", p.x, p.y, p.z);
    }
    s
}

/// The capi's `collect()`: appends the failed reports of `list`, one line each, and counts them;
/// SMLib's warnings ([`AssertReport::is_warning`]: `SmBrep` test 21, "Suspicious Shell Count", a
/// body of several faces with one shell each, is one) are neither.
fn collect(list: &AssertArray, owners: &Owners, out: &mut String, failures: &mut usize) {
    for r in list.reports().iter().filter(|r| !r.ok && !r.is_warning()) {
        *failures += 1;
        out.push_str(&report_line(r, owners));
        out.push('\n');
    }
}
