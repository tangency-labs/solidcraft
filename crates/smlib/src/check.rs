//! SMLib's own validity check: `SmBrep::ValidatePointers`, then `AssertValid` over the whole
//! topology graph. Tests run it on every SMLib result and every import.

use crate::{Brep, Result, core};

/// How many of SMLib's tests to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckLevel {
    /// The fewest: topology and pointers, no geometry.
    Basic = 0,
    /// Adds the geometry checks (gaps between vertices, edges and faces against tolerances).
    Geometry = 1,
    /// Every test, the slow ones too.
    All = 2,
}

/// What SMLib's check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    /// Failed tests; 0 means SMLib finds the body valid.
    pub failures: usize,
    /// One line per failed test, such as
    /// `SmBrep::Test #82 Tolerance: Vertex tolerance relative to brep tolerance (offset=2, tolerance=0.01) [owner SmVertex]`.
    pub text: String,
}

impl CheckReport {
    pub fn is_valid(&self) -> bool {
        self.failures == 0
    }

    /// The number of each failed test, line by line (`SmBrep::Test #82 …` is 82); a line without
    /// one is left out.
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
        if self.is_valid() { f.write_str("valid") } else { write!(f, "{} failed tests:\n{}", self.failures, self.text) }
    }
}

impl Brep {
    /// Runs SMLib's validity check at `level`. A body that fails it is still `Ok`, with the
    /// failures in the report; `Err` means the check could not run.
    pub fn check(&self, level: CheckLevel) -> Result<CheckReport> {
        core::check(self.core(), level)
    }

    /// [`Brep::check`] of a body a stitch produced: a gap past half a vertex's tolerance (or an
    /// edge's own) is taken up to the sum of the two zones it spans where the tolerance ball
    /// that covers it is proven to reach no topology it does not bound. Every other test is
    /// [`Brep::check`]'s.
    pub fn check_stitched(&self, level: CheckLevel) -> Result<CheckReport> {
        core::check_scoped(self.core(), level, solidcore_ops::check::ValidityScope::Stitched)
    }

    /// [`Brep::check`], for a caller whose only other answer is a refusal (#38626): a body refused
    /// for its edges' gaps to their faces and nothing else is judged again by the edges' trims, as
    /// the check can take a point of an edge to the wrong fold of a wavy face. Never for a choice
    /// between two ways of building ([`solidcore_ops::Body::check_or_by_trims`]).
    pub fn check_or_by_trims(&self, level: CheckLevel) -> Result<CheckReport> {
        core::check_or_by_trims(self.core(), level)
    }

    /// [`Brep::check`]'s tests of faces `faces` with their loops and of edges `edges` with the
    /// vertices at their ends (indices in the body's face and edge orders), and none other: not
    /// the pointer check, the tolerance pass or the tests of the body as a whole, its regions and
    /// shells. For an edit of a body that passed [`Brep::check`], with `faces` the faces it changed
    /// (and those beside an edge it changed) and `edges` the edges it changed, it is the whole
    /// check's verdict on what the edit made, in the time those entities take; it proves nothing of
    /// the rest. An index past the faces or edges is [`crate::Error::Argument`].
    pub fn check_local(&self, faces: &[usize], edges: &[usize], level: CheckLevel) -> Result<CheckReport> {
        core::check_local(self.core(), faces, edges, level)
    }

    /// The corners of face `face`'s surface (an index in the body's face order) where its u and
    /// v directions are parallel, as points: what the check's first surface test refuses
    /// (`SmSurface::Test #1 Bad Surf FlatCorner`). Empty when it has none; a corner where a side
    /// collapses to a point is none. An index past the faces is [`crate::Error::Argument`].
    pub fn face_flat_corners(&self, face: usize) -> Result<Vec<[f64; 3]>> {
        core::face_flat_corners(self.core(), face)
    }

    /// Whether a UV trim has a span that reads as one point by its face's surface at the middle
    /// of the trim. [`Brep::check`] also asks that the span is one point on the surface itself,
    /// so it can pass a trim this names.
    pub fn has_trim_pole_at_middle(&self) -> Result<bool> {
        core::has_trim_pole_at_middle(self.core())
    }

    /// [`Brep::check`] of a body nobody else reads, which it takes: the token over this thread's
    /// work ([`crate::stop`]) stops it ([`crate::Error::Cancelled`]). A check left part way may
    /// leave the body's caches half-built, so it runs only on a body it consumes.
    ///
    /// The check runs on this body itself, with no copy of it: nothing reads it afterwards.
    pub fn check_owned(self, level: CheckLevel) -> Result<CheckReport> {
        core::check_owned(self.body, level)
    }

    /// [`Brep::check_stitched`] on a body nobody else reads, which it takes: stopped by the token
    /// over this thread's work ([`crate::stop`]) just like [`Brep::check_owned`].
    pub fn check_owned_stitched(self, level: CheckLevel) -> Result<CheckReport> {
        core::check_owned_scoped(self.body, level, solidcore_ops::check::ValidityScope::Stitched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stopped token stops the check of a body the check owns, and never the check of a body
    /// others read (solidcore#3247): stopped part way, it could leave that body's caches half-built.
    #[test]
    fn a_stopped_token_stops_an_owned_check_and_never_a_shared_one() {
        let b = Brep::make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
        let mine = b.try_clone().unwrap();
        let mine_stitched = b.try_clone().unwrap();
        let stop = crate::stop::Stop::new();
        stop.stop();
        let shared = stop.within(|| b.check(CheckLevel::All));
        assert!(shared.is_ok_and(|r| r.is_valid()));
        let owned = stop.within(|| mine.check_owned(CheckLevel::All));
        let owned_stitched = stop.within(|| mine_stitched.check_owned_stitched(CheckLevel::All));
        assert!(matches!(owned_stitched, Err(crate::Error::Cancelled(_))));
        assert!(matches!(owned, Err(crate::Error::Cancelled("check"))), "{owned:?}");
        let mine = b.try_clone().unwrap();
        assert!(mine.check_owned(CheckLevel::All).is_ok_and(|r| r.is_valid()), "no token, no stop");
    }

    /// The check of some faces and edges of a box passes at every level; an index past its faces
    /// or edges is an argument error.
    #[test]
    fn a_local_check_of_a_box_passes() {
        let b = Brep::make_box([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
        for level in [CheckLevel::Basic, CheckLevel::Geometry, CheckLevel::All] {
            for (faces, edges) in [(&[0][..], &[][..]), (&[1, 2], &[0, 5]), (&[0, 1, 2, 3, 4, 5], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11])] {
                let r = b.check_local(faces, edges, level).unwrap();
                assert!(r.is_valid(), "{faces:?} {edges:?}, {level:?}: {r}");
            }
        }
        assert!(matches!(b.check_local(&[6], &[], CheckLevel::All), Err(crate::Error::Argument)));
        assert!(matches!(b.check_local(&[], &[12], CheckLevel::All), Err(crate::Error::Argument)));
        // a box's faces have square corners; a face past them is an argument error
        for f in 0..6 {
            assert!(b.face_flat_corners(f).unwrap().is_empty(), "face {f}");
        }
        assert!(matches!(b.face_flat_corners(6), Err(crate::Error::Argument)));
    }

    #[test]
    fn a_box_is_valid_at_every_level() {
        let b = Brep::make_box([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
        for level in [CheckLevel::Basic, CheckLevel::Geometry, CheckLevel::All] {
            let r = b.check(level).unwrap();
            assert!(r.is_valid(), "{level:?}: {r}");
            assert_eq!(r.text, "");
        }
    }

    #[test]
    fn every_primitive_is_valid_at_every_level() {
        let o = [1.0, 2.0, 3.0];
        let bodies = [
            ("cylinder", Brep::make_cylinder(o, 15.0, 50.0).unwrap()),
            ("sphere", Brep::make_sphere(o, 12.0).unwrap()),
            ("frustum", Brep::make_cone(o, 10.0, 4.0, 20.0).unwrap()),
            ("cone", Brep::make_cone(o, 10.0, 0.0, 20.0).unwrap()),
            ("torus", Brep::make_torus(o, 22.0, 4.0).unwrap()),
        ];
        for (name, b) in &bodies {
            for level in [CheckLevel::Basic, CheckLevel::Geometry, CheckLevel::All] {
                let r = b.check(level).unwrap();
                assert!(r.is_valid(), "{name}, {level:?}: {r}");
            }
        }
    }

    #[test]
    fn a_copy_and_a_native_file_round_trip_stay_valid() {
        let b = Brep::make_box([0.0; 3], [2.0, 3.0, 4.0]).unwrap();
        assert!(b.try_clone().unwrap().check(CheckLevel::All).unwrap().is_valid());
        let dir = std::env::temp_dir().join(format!("solidcraft-smlib-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("box.smb");
        b.write(&path, false).unwrap();
        let back = Brep::read(&path, false).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let r = back.check(CheckLevel::All).unwrap();
        assert!(r.is_valid(), "{r}");
    }
}
