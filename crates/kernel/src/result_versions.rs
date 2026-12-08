//! What each family of the kernel's modelling operations makes, numbered: a change to the kernel
//! that makes another result of the same input (another face split, another fillet surface, a body
//! made where one was refused) raises its family's number in [`RESULT_VERSIONS`].
//!
//! The router marks the families each operation it runs belongs to ([`crate::which`]), on the thread
//! that runs it. A design's evaluation reads what one feature used ([`take_used`]) and keeps it with
//! that feature's saved result as its tag ([`tag`]): a build whose numbers for those families are
//! the same made the same result, so a saved model another build computed holds for every feature
//! before the first one whose tag differs.

use std::cell::Cell;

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
    /// Shells, thickening, face offsets and moves, drafts.
    Offset,
    /// Splits.
    Split,
    /// Reading and writing exchange files (STEP), and bodies built from a record taken apart.
    Exchange,
}

impl Family {
    /// Every family, in the order of [`RESULT_VERSIONS`].
    pub const ALL: [Family; 6] = [Family::Make, Family::Boolean, Family::Blend, Family::Offset, Family::Split, Family::Exchange];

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
            | OpKind::ControlNets => None,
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

/// Each family's result number. Raise a family's number in the change that makes its operations
/// give another result for the same input; never lower or reuse one.
pub const RESULT_VERSIONS: &[(Family, u32)] =
    &[(Family::Make, 1), (Family::Boolean, 2), (Family::Blend, 1), (Family::Offset, 1), (Family::Split, 2), (Family::Exchange, 1)];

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
        USED.with(|u| u.set(u.get() | family.bit()));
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
        assert_eq!(from_tag([("boolean", 1)]), None);
        assert_eq!(from_tag([("split", 1)]), None);
        assert_eq!(from_tag([]), Some(Used::default()));
    }
}
