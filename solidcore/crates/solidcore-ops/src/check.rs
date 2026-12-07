//! The kernel's validity check: `SmBrep::ValidatePointers`, then `AssertValid` over the whole
//! topology graph, reported a line per failed test.

use std::fmt::Write as _;

use solidcore::geom::assert_array::{obj_type_string, AssertArray, AssertReport};
use solidcore::geom::tol::ANG_TOL_DEG;
use solidcore::topology::brep::validation::{
    check_brep_local, check_brep_scoped, check_brep_unskipped, BrepCheck,
    CheckLevel as KernelCheckLevel,
};

/// What a check holds the tolerance pass to: [`ValidityScope::Stitched`] for a body a stitch produced.
pub use solidcore::topology::brep::validation::ValidityScope;
use solidcore::topology::edgeuse::p1::blend_gap_samples;
use solidcore::topology::NamingScheme;
use solidcore::topology::{EdgeId, FaceId};
use solidcore::EntityRef;
use solidcore::SolidError;

use crate::body::Body;
use crate::order::Order;
use crate::session::{measure_body, measure_body_mapped, read_body};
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
        let lv = kernel_level(level);
        // the body's own naming scheme: the copy the check runs on is named afresh
        let guard = self.lock();
        let unknown = guard.naming() == NamingScheme::Unknown;
        let trusted_record = guard.trusted_record();
        drop(guard);
        report(measure_body("check", self, |k, b| {
            if trusted_record {
                b.set_validate_only(true);
            }
            if !unknown && lv.code() > 0 {
                take_blend_gaps_side_by_side(k, b, lv, scope);
            }
            answer(unknown, || check_brep_scoped(k, b, lv, scope))
        })?)
    }

    /// Runs the validity check while continuing through `AssertValid` even if `ValidatePointers`
    /// fails, so repairs that clear pointer failures can distinguish newly introduced `AssertValid`
    /// defects from pre-existing ones.
    ///
    /// # Errors
    /// Those of [`Body::check`].
    pub fn check_unskipped(&self, level: CheckLevel) -> Result<CheckReport> {
        let lv = kernel_level(level);
        let guard = self.lock();
        let unknown = guard.naming() == NamingScheme::Unknown;
        let trusted_record = guard.trusted_record();
        drop(guard);
        let c = measure_body("check unskipped", self, |k, b| {
            if trusted_record {
                b.set_validate_only(true);
            }
            answer(unknown, || {
                check_brep_unskipped(k, b, lv, ValidityScope::Body)
            })
        })?;
        let c = match c {
            Ok(c) => c,
            Err(r) => return Err(r.error()),
        };
        let mut text = String::new();
        let mut failures = 0usize;
        collect(&c.pointer_reports, &mut text, &mut failures);
        if !c.pointers.is_passed() && failures == 0 {
            failures += 1;
            let _ = writeln!(text, "SmBrep::ValidatePointers failed without a report");
        }
        if let Some(ok) = c.assert_valid {
            let av_before = failures;
            collect(&c.reports, &mut text, &mut failures);
            if !ok && failures == av_before {
                failures += 1;
                text.push_str("SmBrep::AssertValid failed without a report\n");
            }
        }
        Ok(CheckReport { failures, text })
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
        report(measure_body_mapped("check local", self, |k, b, map| {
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
            answer(unknown, || check_brep_local(k, b, lv, &faces, &edges))
        })?)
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
    b: &solidcore::topology::Brep,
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

/// The kernel's check `c` as the capi reports it.
fn report(c: std::result::Result<BrepCheck, Refusal>) -> Result<CheckReport> {
    let c = match c {
        Ok(c) => c,
        Err(r) => return Err(r.error()),
    };
    let mut text = String::new();
    let mut failures = 0usize;
    collect(&c.pointer_reports, &mut text, &mut failures);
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
        collect(&c.reports, &mut text, &mut failures);
        if !ok && failures == 0 {
            failures += 1;
            text.push_str("SmBrep::AssertValid failed without a report\n");
        }
    }
    Ok(CheckReport { failures, text })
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
fn report_line(r: &AssertReport) -> String {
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
    s
}

/// The capi's `collect()`: appends the failed reports of `list`, one line each, and counts them;
/// SMLib's warnings ([`AssertReport::is_warning`]: `SmBrep` test 21, "Suspicious Shell Count", a
/// body of several faces with one shell each, is one) are neither.
fn collect(list: &AssertArray, out: &mut String, failures: &mut usize) {
    for r in list.reports().iter().filter(|r| !r.ok && !r.is_warning()) {
        *failures += 1;
        out.push_str(&report_line(r));
        out.push('\n');
    }
}
