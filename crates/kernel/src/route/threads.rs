//! The router's thread catalogue ([`solidcraft_kernel_api::threads::Threads`]), as
//! `solidcraft_kernel::threads`: the catalogue of standard threads with the facts of each series,
//! the sizes of a series (as a side takes them, by their numbers, the size a cylinder takes), a
//! thread found by its designation with its dimensions, form and tolerance classes (and the starts,
//! hand and class the designation gives), its full spelling, the limits of size of one class, the
//! tap drills, the one drill a tapped hole takes and the drills it accepts, the radii a thread spans
//! and whether a face takes it, the basic groove of one side with its geometry and the section that
//! cuts it, the groove and face diameter of a modelled thread, and a custom thread's designation.
//! The Hole and Thread tools read their threads here.

/// The thread record's values and refusals, named here so that app code reaches them through the
/// kernel and not through solidcore (docs/design/kernel-layer.md §3).
pub use solidcore_record::threads::{
    CatalogueItem, CatalogueThread, ClassLimits, CustomProfile, DefaultDrill, DrillClass, DrillTable, FitRule, TapDrill, TapDrillFrom, ThreadClass,
    ThreadDimensions, ThreadFamily, ThreadGroove, ThreadGroup, ThreadItem, ThreadProfile, ThreadRefusal, ThreadSide, ThreadUnit, TipStandard,
};
use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::threads::Threads;

use super::{Which, which};
use crate::backend::Solidcore;

/// The kernel that holds the thread catalogue.
fn kernel() -> Solidcore {
    match which(OpKind::Threads) {
        Which::Solidcore => Solidcore,
    }
}

/// Every item of the catalogue, in its order, with the catalogue's names for it and for its group
/// and the facts of its series (its family of series, its sides, its unit, its profile, whether it
/// has sizes off its lists, the standard of its chamfered tip): the standards' series, then
/// `Custom` alone in the last group.
#[must_use]
pub fn items() -> Vec<CatalogueItem> {
    kernel().items()
}

/// One item of the catalogue, as [`items`] lists it.
#[must_use]
pub fn item(item: ThreadItem) -> CatalogueItem {
    kernel().item(item)
}

/// The threads of `item` by their designations, in the catalogue's order: by major diameter, then
/// from the coarsest pitch. [`find`] gives the view of each. None for `Custom`, which lists no
/// sizes.
#[must_use]
pub fn designations(item: ThreadItem) -> Vec<String> {
    kernel().designations(item)
}

/// The threads of `item` as a side takes them, by their designations, in the catalogue's order:
/// ISO 7-1's R threads on a shaft and each size's Rc and then its Rp in a hole; any other item's
/// designations made on that side. None for `Custom`.
#[must_use]
pub fn designations_on(item: ThreadItem, side: ThreadSide) -> Vec<String> {
    kernel().designations_on(item, side)
}

/// The thread `item` lists with this basic major diameter and pitch, millimetres (each to 1e-9
/// mm), by its designation as listed (`M8`, not `M8x1.25`).
#[must_use]
pub fn size_of(item: ThreadItem, major_mm: f64, pitch_mm: f64) -> Option<String> {
    kernel().size_of(item, major_mm, pitch_mm)
}

/// The threads `item` lists at this basic major diameter, millimetres (to 1e-9 mm), by their
/// designations, in the catalogue's order: from the coarsest pitch.
#[must_use]
pub fn sizes_at(item: ThreadItem, major_mm: f64) -> Vec<String> {
    kernel().sizes_at(item, major_mm)
}

/// The largest basic major diameter of the threads `item` lists, millimetres (68 for ISO metric
/// coarse); none for `Custom`.
#[must_use]
pub fn largest_major(item: ThreadItem) -> Option<f64> {
    kernel().largest_major(item)
}

/// A size of `item` by its basic major diameter and pitch, millimetres: the listed one's
/// designation where one matches ([`size_of`]), else for an item with sizes off its lists
/// (`off_list_sizes`) its family's spelling (`M8.5x1`, each number to six decimals, which `find`
/// reads back as the same size).
///
/// # Errors
///
/// `ThreadRefusal::NotFound` for an item that has its listed sizes alone and for millimetre numbers
/// of more than six decimals; the kernel's refusal of numbers that are no length above zero or that
/// make no thread of the item.
pub fn write_size(item: ThreadItem, major_mm: f64, pitch_mm: f64) -> Result<String, ThreadRefusal> {
    kernel().write_size(item, major_mm, pitch_mm)
}

/// The size of `item` a cylinder of `diameter_mm` takes on a side, by the standards' sizes, basic
/// diameters and tap drills: a shaft the size of nearest basic major diameter; a hole, by
/// `FitRule::Nominal`, the size it is drawn at the basic major diameter of (to 1e-6 mm), else the
/// one of nearest tap drill, by `FitRule::DrillOnly` the drill alone. Past the series' largest size
/// its family's sizes beyond it at their coarsest pitch are candidates too (a 100 mm shaft of ISO
/// metric coarse takes `M100x6`). `None` outside every size's basic span and for `Custom`.
#[must_use]
pub fn fit(item: ThreadItem, diameter_mm: f64, side: ThreadSide, rule: FitRule) -> Option<String> {
    kernel().fit(item, diameter_mm, side, rule)
}

/// The thread a designation names, with what the designation says besides the size (its starts,
/// its hand, a class): the catalogue's own spelling (`1/4-20 UNC`, `M8`), any spelling the
/// thread's family accepts (`M8x1.25`, `1-1/8-7 UNC`), an internal pipe thread (`Rc 1/2`,
/// `Rp 1/2`), a size off the catalogue's lists the kernel works out by its family's rule
/// (`M7x0.9`, `1/4-21 UNS`, `Tr 25x5`), or a custom thread, a standard's profile at the diameter
/// and pitch its designation gives (`Custom 10x1.5x60`, `Custom Tr20x2.5`); `listed` is false
/// for the last three. A class may follow a hyphen or ISO 965-1's dash, an en dash
/// (`M20 × 2 – 5H`); the designation is read as its standard writes it.
///
/// # Errors
///
/// `ThreadRefusal::NotFound` where the kernel reads the text as no thread;
/// `ThreadRefusal::NotAClass` for an ISO metric size followed by an end shaped as a class that is
/// no class of ISO 965-1 (`M8-5g`); `ThreadRefusal::SymbolMismatch` for a unified callout whose
/// symbol names another series than its size and pitch stand in (`1/4-20 UNF`, found
/// `1/4-20 UNC`); `ThreadRefusal::RepeatedClass` for an ISO metric class written the same for both
/// diameters (`M8-6g6g`); any other refusal is the kernel's, for numbers that make no thread or
/// working out the thread's dimensions.
pub fn find(designation: &str) -> Result<CatalogueThread, ThreadRefusal> {
    kernel().find(designation)
}

/// The full designation of the thread a designation names: its size as [`find`] spells it, then
/// a hyphen and `class` where one is given, then `-LH` for a left hand (`M8x1-6g-LH`,
/// `1/4-20 UNC-2A-LH`).
///
/// # Errors
///
/// As [`find`].
pub fn spell(designation: &str, class: Option<&str>, left_hand: bool) -> Result<String, ThreadRefusal> {
    kernel().spell(designation, class, left_hand)
}

/// Whether a face of `diameter_mm` takes the thread a designation names on a side: within one
/// pitch of the thread's diameters (a shaft of its major, a hole of its internal minor to major),
/// or [`fit`] on the thread's series, with the thread itself among its sizes, picks a size of the
/// thread's basic major diameter for it by `FitRule::Nominal`.
///
/// # Errors
///
/// As [`find`].
pub fn fits(designation: &str, side: ThreadSide, diameter_mm: f64) -> Result<bool, ThreadRefusal> {
    kernel().fits(designation, side, diameter_mm)
}

/// The radii the thread a designation names spans on a side, (inner, outer), millimetres, from its
/// basic dimensions: an external thread from its root to its major radius, an internal one from
/// its minor radius to its root (the knuckle thread's DIN 405's: root d - P, internal minor
/// d - 0.9 P, internal major d + 0.1 P).
///
/// # Errors
///
/// As [`find`]; the kernel's refusal working out the dimensions.
pub fn span(designation: &str, side: ThreadSide) -> Result<(f64, f64), ThreadRefusal> {
    kernel().span(designation, side)
}

/// The limits of size of the thread a designation names, in one of its classes: in the unit of its
/// standard and in millimetres, with where they come from.
///
/// # Errors
///
/// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread;
/// `ThreadRefusal::ClassNotOffered` where the thread has no class of that name and side;
/// `ThreadRefusal::Invalid` for a taper pipe thread, which is toleranced by gauging and has no
/// limits of size.
pub fn limits(designation: &str, class: &ThreadClass) -> Result<ClassLimits, ThreadRefusal> {
    kernel().limits(designation, class)
}

/// The tap drills of the thread a designation names: every drill of every table that has the
/// thread. Empty for a thread the kernel holds no drill for.
///
/// # Errors
///
/// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread; any other
/// refusal is the kernel's, working out the drills.
pub fn tap_drills(designation: &str) -> Result<Vec<TapDrill>, ThreadRefusal> {
    kernel().tap_drills(designation)
}

/// The basic groove of one side of the thread a designation names, millimetres and radians: the
/// standard's basic profile of that side's member with straight flanks and flat crests and roots,
/// the polygon a screw sweep cuts. A taper thread's radii are at its gauge plane, with its taper,
/// its gauge length (from the small end of the external thread) and its thread length.
///
/// # Errors
///
/// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread;
/// `ThreadRefusal::Invalid` for the knuckle thread, whose round form is no polygon.
pub fn groove(designation: &str, side: ThreadSide) -> Result<ThreadGroove, ThreadRefusal> {
    kernel().groove(designation, side)
}

/// The groove a modelled thread of one side of the thread a designation names is cut with,
/// millimetres and radians, its face first set to [`modelled_crest_diameter`]: with no class the
/// basic groove ([`groove`]); with a class of the side, by its name and side as the thread's view
/// lists them, the thread at the middle of the class's limits of size with the basic groove's
/// flanks (a crest or root the class leaves open on one side or both moves with the flanks, but not
/// past the limit given). The class is `class`; a class the designation writes is not read.
///
/// # Errors
///
/// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread;
/// `ThreadRefusal::ClassNotOffered` where the thread has no class of that name and side;
/// `ThreadRefusal::Invalid` for a class of the other side, for any class of a taper thread (it is
/// toleranced by gauging) and for the knuckle thread, whose round form is no polygon.
pub fn modelled_groove(designation: &str, side: ThreadSide, class: Option<&ThreadClass>) -> Result<ThreadGroove, ThreadRefusal> {
    kernel().modelled_groove(designation, side, class)
}

/// The diameter the face of a modelled thread of one side of the thread a designation names is set
/// to before its groove is cut, millimetres: the crest of [`modelled_groove`]. With no class a
/// shaft's basic major diameter or a hole's basic minor diameter (a taper thread's at its gauge
/// plane, where its face is a cone); with a class the middle of the class's limits of that
/// diameter.
///
/// # Errors
///
/// As [`modelled_groove`].
pub fn modelled_crest_diameter(designation: &str, side: ThreadSide, class: Option<&ThreadClass>) -> Result<f64, ThreadRefusal> {
    kernel().modelled_crest_diameter(designation, side, class)
}

/// The one drill to make a tapped hole of the thread a designation names with, millimetres: the
/// handbook's drill for classes 1B and 2B nearest 75 per cent of thread, else ISO 2306's or the Pg
/// rule's, else the internal minor diameter to 0.001 mm (a taper thread's at the small end).
///
/// # Errors
///
/// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread; any other
/// refusal is the kernel's, working out the drill.
pub fn default_tap_drill(designation: &str) -> Result<f64, ThreadRefusal> {
    kernel().default_tap_drill(designation)
}

/// The one drill to make a tapped hole of the thread a designation names with
/// ([`default_tap_drill`]), with the unit of the table it comes from and that table: the federal
/// handbook's drills in inches, ISO 2306's in millimetres; millimetres and no table for the Pg
/// rule, ISO 2306's rule for a size its tables do not list and an internal minor diameter.
///
/// # Errors
///
/// As [`default_tap_drill`].
pub fn default_drill(designation: &str) -> Result<DefaultDrill, ThreadRefusal> {
    kernel().default_drill(designation)
}

/// The drills a tapped hole of the thread a designation names accepts, (smallest, largest),
/// millimetres, by the standards: in a class whose limits give it, the class's internal minor
/// diameter limits (1/4-20 UNC 2B: 4.9784 to 5.2578; M8 6H: 6.647 to 6.912); with no class, from
/// the basic minor diameter to the standard's tap drill (M8: 6.646835 to 6.8); a taper thread,
/// from its drill to its internal minor diameter at the gauge plane.
///
/// # Errors
///
/// As [`find`]; `ThreadRefusal::ClassNotOffered` where the thread has no class of that name and
/// side; `ThreadRefusal::Invalid` for a class of the external thread.
pub fn tap_drill_range(designation: &str, class: Option<&ThreadClass>) -> Result<(f64, f64), ThreadRefusal> {
    kernel().tap_drill_range(designation, class)
}

/// A groove's axial width at radius `r`, millimetres: its pitch less the tooth there.
#[must_use]
pub fn groove_width(g: &ThreadGroove, r: f64) -> f64 {
    kernel().groove_width(g, r)
}

/// A groove's (-z, +z) extents at radius `r`, millimetres, its root flat centred on z = 0.
#[must_use]
pub fn groove_extents(g: &ThreadGroove, r: f64) -> (f64, f64) {
    kernel().groove_extents(g, r)
}

/// A groove's major radius, millimetres: an external groove's crest, an internal one's root.
#[must_use]
pub fn groove_major_r(g: &ThreadGroove) -> f64 {
    kernel().groove_major_r(g)
}

/// The same groove where the thread's major diameter is `major_diameter`, millimetres: every
/// radius moved by as much as the major radius (a taper thread's groove along its cone).
#[must_use]
pub fn groove_at_major(g: &ThreadGroove, major_diameter: f64) -> ThreadGroove {
    kernel().groove_at_major(g, major_diameter)
}

/// The major diameter where a thread of a groove starts at its free end, millimetres: a taper
/// external thread's at its small end, its gauge length before the gauge plane; an internal one's
/// and a parallel thread's, the groove's own.
#[must_use]
pub fn groove_start_major(g: &ThreadGroove) -> f64 {
    kernel().groove_start_major(g)
}

/// How far a groove's cutting section reaches past the face or the crest into air, millimetres:
/// 0.05 P out from an external thread and 0.1 P in from an internal one, never more than half the
/// distance past the crest at which the groove would meet its neighbouring turn (an ISO thread
/// takes the whole 0.05 P or 0.1 P, a 90 degree V's narrower crest P/32).
#[must_use]
pub fn groove_reach(g: &ThreadGroove) -> f64 {
    kernel().groove_reach(g)
}

/// The section a screw sweep carries to cut a groove from a face of radius `face_r`: its (radius,
/// axial) points, millimetres, the root flat centred on z = 0, inner radius at -z first, then outer
/// at -z, outer at +z and inner at +z; and its axial width at its outermost radius into the air. A
/// parallel groove's runs from its root out past the face or its crest by its reach
/// ([`groove_reach`]); a taper groove's past its crest by its reach, its edge on the cone of its
/// own taper (taper / 2 in radius per unit length along +z: pass the taper negated for a thread
/// whose diameters grow towards -z). A width that reaches a pitch makes no thread.
#[must_use]
pub fn groove_section(g: &ThreadGroove, face_r: f64) -> (Vec<[f64; 2]>, f64) {
    kernel().groove_section(g, face_r)
}

/// The designation of a custom thread (the item `Custom`) of a profile at a major diameter and a
/// pitch in millimetres, each to six decimals: a V's `Custom <d>x<P>x<angle>` (`Custom 10x1.5x60`),
/// another profile's `Custom <symbol><d>x<P>` (`Custom Tr20x2.5`).
///
/// # Errors
///
/// The kernel's refusal of the numbers: a V's angle outside 20 to 90 degrees, a diameter or pitch
/// not above zero, a pitch above the diameter or too coarse for it.
pub fn custom_designation(profile: CustomProfile, major_mm: f64, pitch_mm: f64) -> Result<String, ThreadRefusal> {
    kernel().custom_designation(profile, major_mm, pitch_mm)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The router gives what the catalogue gives: the same thread, its 2B limits and its drills.
    #[test]
    fn a_routed_thread_is_the_catalogues() {
        let routed = find("1/4-20 UNC").unwrap();
        assert_eq!(routed, solidcore_ops::threads::find("1/4-20 UNC").unwrap());
        let two_b = routed.classes.iter().find(|c| c.name == "2B" && c.side == ThreadSide::Internal).unwrap();
        assert_eq!(limits("1/4-20 UNC", two_b).unwrap(), solidcore_ops::threads::limits("1/4-20 UNC", two_b).unwrap());
        assert_eq!(tap_drills("1/4-20 UNC").unwrap(), solidcore_ops::threads::tap_drills("1/4-20 UNC").unwrap());
        assert_eq!(designations(ThreadItem::Unc), solidcore_ops::threads::designations(ThreadItem::Unc));
        assert_eq!(items(), solidcore_ops::threads::items());
        assert!(find("a screw").is_err());
    }

    /// The router's groove and default drill are the catalogue's, and so is a size off its lists.
    #[test]
    fn a_routed_groove_drill_and_custom_size_are_the_catalogues() {
        for side in [ThreadSide::External, ThreadSide::Internal] {
            assert_eq!(groove("M8", side), solidcore_ops::threads::groove("M8", side));
        }
        assert_eq!(default_tap_drill("1/4-20 UNC"), Ok(5.1054));
        assert_eq!(default_tap_drill("M8"), solidcore_ops::threads::default_tap_drill("M8"));
        let custom = find("M7x0.9").unwrap();
        assert!(!custom.listed);
        assert_eq!(custom, solidcore_ops::threads::find("M7x0.9").unwrap());
        assert!(groove("Rd 40 x 1/6", ThreadSide::External).is_err());
    }

    /// The router's modelled groove and face diameter are the catalogue's, in a class and with no
    /// class; with no class the face is the basic crest (an M6 shaft's 6 mm), and a class of the other
    /// side is refused.
    #[test]
    fn a_routed_modelled_groove_and_face_are_the_catalogues() {
        let six_g = ThreadClass { name: "6g".to_string(), side: ThreadSide::External };
        for (side, class) in [(ThreadSide::External, Some(&six_g)), (ThreadSide::External, None), (ThreadSide::Internal, None)] {
            assert_eq!(modelled_groove("M6", side, class), solidcore_ops::threads::modelled_groove("M6", side, class));
            assert_eq!(modelled_crest_diameter("M6", side, class), solidcore_ops::threads::modelled_crest_diameter("M6", side, class));
        }
        assert_eq!(modelled_crest_diameter("M6", ThreadSide::External, None), Ok(6.0));
        assert_eq!(modelled_groove("M6", ThreadSide::External, None), groove("M6", ThreadSide::External));
        let refused = modelled_groove("M6", ThreadSide::Internal, Some(&six_g));
        assert!(matches!(refused, Err(ThreadRefusal::Invalid { .. })), "{refused:?}");
    }

    /// The router passes a custom thread through as the catalogue gives it: the last item, `Custom`, lists no
    /// sizes; `Custom Tr20x2.5` is unlisted with no classes, its grooves are the catalogue's, and its one drill is
    /// its internal basic minor diameter, D1 = 20 - 2.5 = 17.5 mm; a V's angle below 20 degrees is refused.
    #[test]
    fn a_routed_custom_thread_is_the_catalogues() {
        let last = items().pop().unwrap();
        assert_eq!((last.item, last.name.as_str()), (ThreadItem::Custom, "Custom"));
        assert!(designations(ThreadItem::Custom).is_empty());
        let routed = find("Custom Tr20x2.5").unwrap();
        assert_eq!(routed, solidcore_ops::threads::find("Custom Tr20x2.5").unwrap());
        assert!(!routed.listed && routed.classes.is_empty());
        for side in [ThreadSide::External, ThreadSide::Internal] {
            assert_eq!(groove("Custom Tr20x2.5", side), solidcore_ops::threads::groove("Custom Tr20x2.5", side));
        }
        assert_eq!(tap_drills("Custom Tr20x2.5").map(|drills| drills.len()), Ok(1));
        assert_eq!(default_tap_drill("Custom Tr20x2.5"), Ok(17.5));
        assert!(matches!(find("Custom 10x1.5x19"), Err(ThreadRefusal::Invalid { .. })));
    }

    /// The router's series facts, sizes, fit, drills, spelling and groove geometry are the catalogue's: ISO 7-1's holes
    /// Rc and Rp, ISO 261's M8 by its numbers and `M8.5x1` written off its lists, M12 for a 12 mm hole drawn at its
    /// nominal, M8 in 6H drilled from 6.647 to 6.912 mm (ISO 965-1), and a designation read as its standard writes it
    /// (`1/4-20 UNF` is UNC's 1/4-20).
    #[test]
    fn a_routed_series_and_its_sizes_are_the_catalogues() {
        use solidcore_ops::threads as ops;
        assert_eq!(item(ThreadItem::BsptR), ops::item(ThreadItem::BsptR));
        let (shaft, hole) = (ThreadSide::External, ThreadSide::Internal);
        assert_eq!(designations_on(ThreadItem::BsptR, hole), ops::designations_on(ThreadItem::BsptR, hole));
        assert_eq!(size_of(ThreadItem::IsoMetricCoarse, 8.0, 1.25).as_deref(), Some("M8"));
        assert_eq!(sizes_at(ThreadItem::IsoMetricFine, 8.0), ops::sizes_at(ThreadItem::IsoMetricFine, 8.0));
        assert_eq!(largest_major(ThreadItem::IsoMetricCoarse), Some(68.0));
        assert_eq!(write_size(ThreadItem::IsoMetricCoarse, 8.5, 1.0).as_deref(), Ok("M8.5x1"));
        assert_eq!(fit(ThreadItem::IsoMetricCoarse, 12.0, hole, FitRule::Nominal).as_deref(), Some("M12"));
        assert_eq!(fits("M8", hole, 6.8), ops::fits("M8", hole, 6.8));
        assert_eq!(span("M8", shaft), ops::span("M8", shaft));
        assert_eq!(default_drill("1/4-20 UNC"), ops::default_drill("1/4-20 UNC"));
        let six_h = ThreadClass { name: "6H".to_string(), side: hole };
        assert_eq!(tap_drill_range("M8", Some(&six_h)), Ok((6.647, 6.912)));
        assert_eq!(spell("M8x1", Some("6g"), true).as_deref(), Ok("M8x1-6g-LH"));
        assert_eq!(custom_designation(CustomProfile::V(60.0), 10.0, 1.5).as_deref(), Ok("Custom 10x1.5x60"));
        let symbol = ThreadRefusal::SymbolMismatch { named: ThreadItem::Unf, found: "1/4-20 UNC".to_string() };
        assert_eq!(find("1/4-20 UNF"), Err(symbol));
        let g = groove("M10", shaft).unwrap();
        assert_eq!(groove_width(&g, 4.5), ops::groove_width(&g, 4.5));
        assert_eq!(groove_extents(&g, 4.5), ops::groove_extents(&g, 4.5));
        assert_eq!(groove_major_r(&g), g.crest_r);
        assert_eq!(groove_at_major(&g, 11.0), ops::groove_at_major(&g, 11.0));
        assert_eq!(groove_start_major(&g), 10.0);
        assert_eq!(groove_reach(&g), ops::groove_reach(&g));
        assert_eq!(groove_section(&g, 5.0), ops::groove_section(&g, 5.0));
    }
}
