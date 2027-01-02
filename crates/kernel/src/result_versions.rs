//! What each family of the kernel's modelling operations makes, numbered: a change to the kernel
//! that makes another result of the same input (another face split, another fillet surface) raises
//! its family's number in [`RESULT_VERSIONS`]. It does so by adding one file to
//! `result_versions/pending/` (its `README.md`), never by editing the table. A change that only makes
//! features build that failed raises nothing: a failed feature is saved without a tag, so another
//! build evaluates it again when it opens the design. A feature can also succeed after a refusal,
//! with a second choice: a fillet reduced to the radius that fits, a loft blended instead, a sketch
//! kept with a warning that its constraints conflict. It is saved with a tag, so a change that
//! makes the refused result raises the number.
//!
//! The router marks the families each operation it runs belongs to ([`crate::which`]), on the thread
//! that runs it. A design's evaluation reads what one feature used ([`take_used`]) and keeps it with
//! that feature's saved result as its tag ([`tag`]): a build whose numbers for those families are
//! the same made the same result, so a saved model another build computed holds for every feature
//! before the first one whose tag differs.

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

use solidcraft_kernel_api::OpKind;

/// A family of modelling operations whose results are numbered together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Family {
    /// Primitives, extrusions, revolutions, sweeps and lofts.
    Make,
    /// Joins, cuts and intersections.
    Boolean,
    /// Fillets and chamfers.
    Blend,
    /// Shells, thickening, face offsets and moves, drafts, Delete Face's heals; and surface
    /// extensions (Surface Extend, and the sheet ends Midsurface carries with it), which move a
    /// face's edges out along its surface ([`crate::extend_surface`]).
    Offset,
    /// Splits.
    Split,
    /// Reading and writing exchange files (STEP), and bodies built from a record taken apart.
    Exchange,
    /// What a sketch feature makes of its curves, constraints and links: the solve, offsets and
    /// profiles. No kernel operation belongs to it: the design's evaluation names it in each
    /// sketch feature's tag.
    Sketch,
}

impl Family {
    /// Every family, in the order of [`RESULT_VERSIONS`].
    pub const ALL: [Family; 7] = [Family::Make, Family::Boolean, Family::Blend, Family::Offset, Family::Split, Family::Exchange, Family::Sketch];

    /// The family's stable name, as a saved tag writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Family::Make => "make",
            Family::Boolean => "boolean",
            Family::Blend => "blend",
            Family::Offset => "offset",
            Family::Split => "split",
            Family::Exchange => "exchange",
            Family::Sketch => "sketch",
        }
    }

    /// The family `op` belongs to: `None` for the operations whose results are not numbered
    /// (queries, tessellation, curves and the other helpers).
    #[must_use]
    pub const fn of(op: OpKind) -> Option<Family> {
        match op {
            OpKind::Box
            | OpKind::Cylinder
            | OpKind::Sphere
            | OpKind::Torus
            | OpKind::Wedge
            | OpKind::Extrude
            | OpKind::Revolve
            | OpKind::Sweep
            | OpKind::Loft => Some(Family::Make),
            OpKind::Boolean => Some(Family::Boolean),
            OpKind::Fillet | OpKind::Chamfer => Some(Family::Blend),
            OpKind::Shell | OpKind::Thicken | OpKind::OffsetFaces | OpKind::TransformFace | OpKind::Draft => Some(Family::Offset),
            OpKind::Split => Some(Family::Split),
            // A body built from a record taken apart is read, as an exchange file is.
            OpKind::Exchange | OpKind::Assemble => Some(Family::Exchange),
            OpKind::Points
            | OpKind::Query
            | OpKind::Planar
            | OpKind::Hatch
            | OpKind::Projection
            | OpKind::Affine
            | OpKind::Curves
            | OpKind::Developables
            | OpKind::Threads
            | OpKind::Dxf
            | OpKind::Sections
            | OpKind::Tessellate
            | OpKind::Runtime
            | OpKind::Profiles
            | OpKind::ControlNets
            | OpKind::Datum
            | OpKind::Measure
            | OpKind::MeshFit
            | OpKind::TSplines => None,
        }
    }

    /// The family a saved tag names `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Family> {
        Family::ALL.into_iter().find(|f| f.name() == name)
    }

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// Each family's result number as of the last release. Never edit it: a change that makes a
/// family's operations give another result for the same input adds one file to
/// `result_versions/pending/` (its `README.md`), and the release folds those files into this table
/// (`scripts/fold-result-versions-pending.sh`, run by `scripts/fold-format-pending.sh`).
const BASE: [(Family, u32); Family::ALL.len()] = [
    (Family::Make, 429),
    (Family::Boolean, 414),
    (Family::Blend, 918),
    (Family::Offset, 998),
    (Family::Split, 337),
    (Family::Exchange, 279),
    (Family::Sketch, 85),
];

/// The result changes no release has folded yet, one per file in `result_versions/pending/`:
/// `(family, file name, why)`, by file name (listed by `build.rs`, which refuses a file that names
/// no family of `BASE`).
pub const PENDING: &[(&str, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/result_versions_pending.rs"));

/// Each family's result number: its `BASE` number plus one for each of its [`PENDING`] changes.
/// Two changes to one family each add a file, so they never conflict, and each raises the
/// number. A saved tag only holds when its number is this build's, so the number need only
/// change, never be dense: two changes in one release raise it by two. Never lower or reuse one: a
/// revert keeps its pending file.
pub const RESULT_VERSIONS: &[(Family, u32)] = &NUMBERS;

const NUMBERS: [(Family, u32); Family::ALL.len()] = with_pending(BASE);

/// `table` with each family's number raised once for every [`PENDING`] change that names it.
const fn with_pending(mut table: [(Family, u32); Family::ALL.len()]) -> [(Family, u32); Family::ALL.len()] {
    let mut i = 0;
    while i < table.len() {
        let mut j = 0;
        while j < PENDING.len() {
            if same(PENDING[j].0, table[i].0.name()) {
                table[i].1 += 1;
            }
            j += 1;
        }
        i += 1;
    }
    table
}

/// Whether `a` and `b` are the same text, in a const context.
const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// This build's number for `family`.
#[must_use]
pub fn version(family: Family) -> u32 {
    RESULT_VERSIONS.iter().find(|(f, _)| *f == family).map_or(0, |(_, v)| *v)
}

/// The families some work used, as [`take_used`] gives them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Used(u8);

impl Used {
    /// Whether no numbered family was used.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether `family` was used.
    #[must_use]
    pub const fn has(self, family: Family) -> bool {
        self.0 & family.bit() != 0
    }

    /// These and `family`.
    #[must_use]
    pub const fn with(self, family: Family) -> Used {
        Used(self.0 | family.bit())
    }

    /// The families used, in [`Family::ALL`] order.
    pub fn families(self) -> impl Iterator<Item = Family> {
        Family::ALL.into_iter().filter(move |f| self.has(*f))
    }
}

thread_local! {
    static USED: Cell<u8> = const { Cell::new(0) };
}

/// Marks `op`'s family used on this thread ([`crate::which`] calls it for every operation it routes).
pub(crate) fn mark(op: OpKind) {
    if let Some(family) = Family::of(op) {
        mark_family(family);
    }
}

/// Marks `family` used on this thread, for work no routed operation stands for (an operation
/// that does not go through [`crate::which`]).
pub fn mark_family(family: Family) {
    USED.with(|u| u.set(u.get() | family.bit()));
}

/// Marks `used` on this thread: the families work on a helper thread used, taken there with
/// [`take_used`] ([`Shared`]).
fn mark_used(used: Used) {
    USED.with(|u| u.set(u.get() | used.0));
}

/// The families that work shared out over several threads used, for the thread that shared it out
/// ([`crate::map_on_threads`]).
#[derive(Default)]
pub(crate) struct Shared(AtomicU8);

impl Shared {
    /// Runs `work` on this thread and keeps the families it used here, also where it panics. The
    /// families this thread had marked before stay marked on it.
    pub(crate) fn keep<R>(&self, work: impl FnOnce() -> R) -> R {
        struct Keep<'a>(&'a Shared, Used);
        impl Drop for Keep<'_> {
            fn drop(&mut self) {
                self.0.0.fetch_or(take_used().0, Ordering::Relaxed);
                mark_used(self.1);
            }
        }
        let _keep = Keep(self, take_used());
        work()
    }

    /// Marks what was kept on this thread, once the work is done.
    pub(crate) fn land(self) {
        mark_used(Used(self.0.into_inner()));
    }
}

/// The families used on this thread since the last call, and starts over.
#[must_use]
pub fn take_used() -> Used {
    Used(USED.with(|u| u.replace(0)))
}

/// `used` with this build's number for each family: what a saved result keeps as its tag.
#[must_use]
pub fn tag(used: Used) -> Vec<(&'static str, u32)> {
    used.families().map(|f| (f.name(), version(f))).collect()
}

/// The families a saved tag names, when every number in it is this build's: a result this build
/// makes the same. `None` when a family is not this build's number or not known to it.
#[must_use]
pub fn from_tag<'a>(tag: impl IntoIterator<Item = (&'a str, u64)>) -> Option<Used> {
    let mut used = 0;
    for (name, number) in tag {
        let family = Family::named(name)?;
        if u64::from(version(family)) != number {
            return None;
        }
        used |= family.bit();
    }
    Some(Used(used))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_family_has_one_number() {
        for family in Family::ALL {
            assert_eq!(RESULT_VERSIONS.iter().filter(|(f, _)| *f == family).count(), 1, "{}", family.name());
        }
        assert_eq!(RESULT_VERSIONS.len(), Family::ALL.len());
    }

    /// A family's number is its base number plus its pending changes, and every pending change
    /// names a family by the name a saved tag writes, which `build.rs` reads as the variant's name
    /// in lowercase.
    #[test]
    fn a_number_is_the_base_plus_the_pending_changes() {
        for (family, base) in BASE {
            assert_eq!(family.name(), format!("{family:?}").to_ascii_lowercase());
            let pending = PENDING.iter().filter(|(f, _, _)| *f == family.name()).count();
            assert_eq!(version(family), base + u32::try_from(pending).unwrap(), "{}", family.name());
        }
        for (family, file, why) in PENDING {
            assert!(Family::named(family).is_some(), "{file}: {family}");
            assert!(file.starts_with(&format!("{family}-")) && !why.is_empty(), "{file}");
        }
        let mut table = BASE;
        table[0].1 = 7;
        assert_eq!(with_pending(table)[0].1, 7 + u32::try_from(PENDING.iter().filter(|(f, _, _)| *f == "make").count()).unwrap());
        assert!(same("boolean", "boolean") && !same("boolean", "blend") && !same("make", "makes"));
    }

    #[test]
    fn the_families_used_are_taken_once() {
        let _ = take_used();
        mark(OpKind::Fillet);
        mark(OpKind::Boolean);
        mark(OpKind::Query);
        let used = take_used();
        assert_eq!(used.families().collect::<Vec<_>>(), vec![Family::Boolean, Family::Blend]);
        assert_eq!(tag(used), vec![("boolean", version(Family::Boolean)), ("blend", version(Family::Blend))]);
        assert!(take_used().is_empty());
        mark_family(Family::Sketch);
        assert_eq!(tag(take_used()), vec![("sketch", version(Family::Sketch))]);
    }

    /// A surface extension is numbered with the offset family: a change to what it makes adds an
    /// `offset-` file to `result_versions/pending/`.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_surface_extension_marks_the_offset_family() {
        use solidcraft_kernel_api::record::Vec3;
        let sheet = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let _ = take_used();
        let opts = crate::ExtendOptions {
            mode: crate::ExtendMode::Natural,
            limit: crate::ExtendLimit::Distance(1.0),
            neighbours: false,
            angle: 0.0,
            face: None,
            corners: crate::RuledCorners::Mitre,
            direction: None,
        };
        let _ = crate::extend_surface(&sheet, &[], &opts);
        assert_eq!(take_used().families().collect::<Vec<_>>(), vec![Family::Offset]);
    }

    /// A Thicken whose thickness varies is a slab (the offset family) cut back by a boolean: both
    /// number it (#34045). A solid is refused, and marks them all the same.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_tapered_thicken_marks_the_offset_and_boolean_families() {
        use solidcraft_kernel_api::record::Vec3;
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let _ = take_used();
        let _ = crate::thicken_tapered(&solid, Vec3::new(0.0, 0.0, 0.0), 1.0, Vec3::new(1.0, 0.0, 0.0), 2.0, false);
        assert_eq!(take_used().families().collect::<Vec<_>>(), vec![Family::Boolean, Family::Offset]);
    }

    /// Surface Extend up to a body that grows its target ([`crate::extend_surface_growing_target`])
    /// is of the offset family too: the crate root's own function marks it, not the adapter's
    /// re-export, which marked none. A refused extension (no edge picked) marks it all the same.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_surface_extension_growing_its_target_marks_the_offset_family() {
        use solidcraft_kernel_api::record::Vec3;
        let sheet = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let target = crate::box_solid(Vec3::new(3.0, 0.0, 0.0), Vec3::new(4.0, 1.0, 1.0)).unwrap();
        let _ = take_used();
        let opts = crate::ExtendOptions {
            mode: crate::ExtendMode::Natural,
            limit: crate::ExtendLimit::UpToBody(&target),
            neighbours: false,
            angle: 0.0,
            face: None,
            corners: crate::RuledCorners::Mitre,
            direction: None,
        };
        let _ = crate::extend_surface_growing_target(&sheet, &[], &opts);
        assert_eq!(take_used().families().collect::<Vec<_>>(), vec![Family::Offset]);
    }

    #[test]
    fn a_tag_holds_only_with_this_builds_numbers() {
        let _ = take_used();
        mark(OpKind::Shell);
        let used = take_used();
        let saved: Vec<(&str, u64)> = tag(used).into_iter().map(|(f, v)| (f, u64::from(v))).collect();
        assert_eq!(from_tag(saved.iter().copied()), Some(used));
        assert_eq!(from_tag([("offset", u64::from(version(Family::Offset)) + 1)]), None, "another number");
        assert_eq!(from_tag([("warp", 1)]), None, "a family this build does not know");
        // The exact plane/cone rim result changed for both families.
        assert_eq!(from_tag([("boolean", 2)]), None);
        assert_eq!(from_tag([("split", 2)]), None);
        assert_eq!(from_tag([]), Some(Used::default()));
    }

    /// A mutual trim is a split: run through the router ([`crate::mutual_trim`]), it marks the
    /// split family, so a saved mutual trim's tag names the split family's number and a later
    /// change to splits evaluates it again. Two 20 × 10 sheets crossing at right angles.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_mutual_trim_is_marked_a_split() {
        use solidcraft_kernel_api::TrimKeep;
        use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Vec2, Vec3};
        let rect = |plane: &Plane, u0: f64, v0: f64, u1: f64, v1: f64| {
            let outer = Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]);
            crate::patch_region(plane, &Region2 { outer, holes: vec![] }).unwrap()
        };
        let floor = rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0);
        let wall = rect(&Plane::YZ, 0.0, -10.0, 10.0, 10.0);
        let _ = take_used();
        let (keep_floor, keep_wall) = (TrimKeep::Side(Vec3::new(5.0, 5.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 5.0)));
        crate::mutual_trim(&floor, &wall, keep_floor, keep_wall, false).unwrap();
        assert!(take_used().has(Family::Split));
        // A wall that stops 3 short of the floor (z = 3…10), extended up to it to meet: the
        // extension up to the other surface is the trim's, of the split family, so a change to
        // how far it extends (one `split-` file) evaluates a saved trim again.
        let short = rect(&Plane::YZ, 0.0, 3.0, 10.0, 10.0);
        assert!(crate::mutual_trim(&floor, &short, keep_floor, keep_wall, false).is_err());
        let _ = take_used();
        crate::mutual_trim(&floor, &short, keep_floor, keep_wall, true).unwrap();
        assert!(take_used().has(Family::Split));
    }
}
