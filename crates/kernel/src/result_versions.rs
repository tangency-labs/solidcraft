//! What each family of the kernel's modelling operations makes, numbered, as a saved result's
//! tag keeps it: a build whose number for each family a feature used is the same made the same
//! result, so a saved model another build computed holds for every feature before the first one
//! whose tag differs.
//!
//! Every family's number is scx's results epoch (`scx_epoch::EPOCH`, the digest scx keeps of its
//! own kernel source), its first eight hex digits, mixed with those of the digest of the reader of
//! bodies saved before scx (`solidcraft_solidcore_compat::SOURCE`), plus those of the digest of this
//! repository's own modelling source ([`set_source`]): any change to one of the three gives every
//! family another number, and nobody has to raise one by hand. A saved result holds only from a
//! build with all three the same. The adapter does
//! not mark which families each operation belongs to, so every feature counts as using every
//! family ([`take_used`]): never a result kept from a build that may make another, at the cost of
//! replaying a feature that used no kernel operation when scx changes.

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
    /// Reading and writing exchange files (STEP).
    Exchange,
    /// What a sketch feature makes of its curves, constraints and links: the solve, offsets and
    /// profiles. No kernel operation belongs to it: the design's evaluation names it in each
    /// sketch feature's tag.
    Sketch,
}

impl Family {
    /// Every family.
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

    /// The family a saved tag names `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Family> {
        Family::ALL.into_iter().find(|f| f.name() == name)
    }

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The number of this repository's own modelling source: `None` in the lock when that source could
/// not be hashed, and nothing in it when no program recorded one (a test or an example).
static SOURCE: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();

/// Records the digest of this repository's modelling source, which each program carries and hands on
/// when it starts (`solidcraft_io::set_evaluation_source`). scx's epoch does not see a change of our
/// own code: without this a design saved by the build before would keep the old result as this
/// build's, and nothing would be said. The first call wins.
pub fn set_source(digest: &str) {
    let _ = SOURCE.set(digits(digest));
}

/// The first eight hex digits of `digest`; `None` when it has none (`"unknown"`).
fn digits(digest: &str) -> Option<u32> {
    digest.get(..8).and_then(|h| u32::from_str_radix(h, 16).ok())
}

/// The first eight hex digits of `epoch` and of `reader`, combined bit by bit (exclusive or), plus
/// the number `source` of our own modelling source: another one of any of the three gives another
/// number.
fn number(epoch: &str, reader: &str, source: Option<u32>) -> u32 {
    (digits(epoch).unwrap_or(0) ^ digits(reader).unwrap_or(0)).wrapping_add(source.unwrap_or(0))
}

/// [`version`] for a build whose modelling source has the number `source`.
fn number_with(source: Option<u32>) -> u32 {
    number(scx_epoch::EPOCH, solidcraft_solidcore_compat::SOURCE, source)
}

/// This build's number for `family`: [`number`] of scx's results epoch, the reader's digest and our
/// own modelling source ([`set_source`]).
#[must_use]
pub fn version(_family: Family) -> u32 {
    number_with(SOURCE.get().copied().flatten())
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

/// The families used on this thread since the last call: every family, since the adapter does not
/// mark them per operation (module notes).
#[must_use]
pub fn take_used() -> Used {
    Family::ALL.into_iter().fold(Used::default(), Used::with)
}

/// Marks `family` used on this thread. Nothing to keep: [`take_used`] gives every family, as the
/// adapter does not mark them per operation (module notes).
pub fn mark_family(family: Family) {
    let _ = family;
}

/// Marks `used` on this thread (main: the families work on a helper thread used, so the
/// evaluation that handed it the work names them too). Nothing to keep: [`take_used`] gives every
/// family, as the adapter does not mark them per operation (module notes).
pub fn mark_used(used: Used) {
    let _ = used;
}

/// `used` with this build's number for each family: what a saved result keeps as its tag.
#[must_use]
pub fn tag(used: Used) -> Vec<(&'static str, u32)> {
    used.families().map(|f| (f.name(), version(f))).collect()
}

/// The families a saved tag names, when every number in it is this build's: a result this build
/// makes the same. `None` when a family is not this build's number or not known to it, and always
/// in a program whose own source could not be hashed: it can't tell which build made a result.
#[must_use]
pub fn from_tag<'a>(tag: impl IntoIterator<Item = (&'a str, u64)>) -> Option<Used> {
    held(tag, SOURCE.get().copied())
}

/// [`from_tag`] with what [`SOURCE`] holds given.
fn held<'a>(tag: impl IntoIterator<Item = (&'a str, u64)>, source: Option<Option<u32>>) -> Option<Used> {
    if source == Some(None) {
        return None;
    }
    let mut used = Used::default();
    for (name, saved) in tag {
        let family = Family::named(name)?;
        if u64::from(number_with(source.flatten())) != saved {
            return None;
        }
        used = used.with(family);
    }
    Some(used)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_holds_only_with_this_builds_numbers() {
        let used = take_used();
        assert_eq!(used.families().count(), Family::ALL.len());
        let saved: Vec<(&str, u64)> = tag(used).into_iter().map(|(f, v)| (f, u64::from(v))).collect();
        assert_eq!(from_tag(saved.iter().copied()), Some(used));
        assert_eq!(from_tag([("offset", u64::from(version(Family::Offset)) + 1)]), None, "another number");
        assert_eq!(from_tag([("warp", 1)]), None, "a family this build does not know");
        assert_eq!(from_tag([]), Some(Used::default()));
    }

    /// A build whose reader of bodies saved before scx is another one, on the same scx, may make
    /// another body of an old design, so its saved results are not this build's.
    #[test]
    fn a_tag_of_a_build_with_another_reader_does_not_hold() {
        let (epoch, reader) = (scx_epoch::EPOCH, solidcraft_solidcore_compat::SOURCE);
        assert_eq!((reader.len(), number(epoch, reader, None)), (32, version(Family::Make)));
        let other = format!("{:08x}{}", u32::from_str_radix(&reader[..8], 16).unwrap() ^ 1, &reader[8..]);
        assert_eq!(from_tag([("make", u64::from(number(epoch, &other, None)))]), None);
        assert_ne!(crate::results_key(), crate::results_key_of(&crate::scx_epoch(), &other));
    }

    /// A change of our own modelling source on the same scx gives every step another number, so a
    /// result the build before saved is made again; the same source keeps it. A program whose source
    /// could not be hashed keeps none, not even one with its own number.
    #[test]
    fn a_result_holds_only_with_the_same_modelling_source() {
        let one = digits("0000000a5c").unwrap();
        let other = digits("fffffff05c").unwrap();
        assert_eq!((one, other), (10, 0xffff_fff0));
        let saved = |source| [("blend", u64::from(number_with(source)))];
        let blend = Some(Used::default().with(Family::Blend));
        assert_eq!(held(saved(Some(one)), Some(Some(one))), blend);
        assert_eq!(held(saved(Some(one)), Some(Some(other))), None, "our source changed");
        assert_eq!(held(saved(Some(other)), Some(Some(other))), blend, "past the largest number");
        assert_eq!(digits("unknown"), None);
        assert_eq!(held(saved(None), Some(None)), None, "the source could not be hashed");
        assert_eq!(held(saved(None), None), blend, "no program: a test");
    }
}
