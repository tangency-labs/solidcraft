//! Screw threads from the kernel's catalogue: its items (series) with their names, groups and the
//! facts of each series, the threads of an item (as a side takes them, by their numbers), a thread
//! found by its designation with the same view whatever its family (its dimensions in the unit of
//! its standard and in millimetres, its form, its tolerance classes and how well founded it is,
//! and what the designation says besides the size), its full spelling, its limits of size in one
//! class, its tap drills, the one drill a tapped hole takes and the drills it accepts, the radii it
//! spans, the size a cylinder takes and whether a face takes a thread, the basic groove of one
//! side, the polygon a screw sweep cuts, with its geometry (its width and extents at a radius, the
//! same groove at another major diameter, where a taper thread starts, how far its cutting section
//! reaches into air and that section), and the groove a modelled thread is cut with (in a
//! tolerance class, at the middle of the class) with the diameter its face is set to first.
//!
//! A designation is any the kernel reads as its standard writes it: a catalogue thread in any
//! spelling its family takes, an internal pipe thread Rc or Rp, or a size off the catalogue's lists
//! that the kernel works out by its family's rule (`M7x0.9`, `1/4-21 UNS`, `Tr 25x5`), with a lead
//! (`M16xPh3P1.5`), a class (`1/4-20 UNC-2A`, after a hyphen or ISO 965-1's dash) and `LH` as the
//! thread and hole tools write them; or a custom thread of the last item, `Custom`, written
//! `Custom <d>x<P>x<angle>` for a V and `Custom <symbol><d>x<P>` for another profile, in
//! millimetres (`Custom 10x1.5x60`, `Custom Tr20x2.5`), which the
//! kernel builds as any other thread: no classes, one tap drill.
//!
//! A recipe of kernel calls (`solidcore::threads::catalogue`, which works out each number from the
//! rules of the standards): the kernel finds the thread and gives its numbers, and
//! [`solidcore_convert::threads`] turns them into the record's. It computes no number itself.
//!
//! Every function that can refuse returns its refusal as data, a [`ThreadRefusal`]: the kernel's
//! thread failure (what it is about and why), a class the thread does not offer, or what a
//! designation writes that its standard does not (a class that is none, a class written twice, a
//! unified symbol of another series than its size's). A client words a refusal for its users.

use solidcore::threads::{catalogue, custom};
use solidcore_convert::threads as convert;
use solidcore_record::threads::{
    CatalogueItem, CatalogueThread, ClassLimits, CustomProfile, DefaultDrill, FitRule, TapDrill,
    ThreadClass, ThreadGroove, ThreadItem, ThreadRefusal, ThreadSide,
};

/// Every item of the catalogue, in its order, with the catalogue's names for it and for its group
/// and the facts of its series.
#[must_use]
pub fn items() -> Vec<CatalogueItem> {
    catalogue::Item::ALL
        .into_iter()
        .map(convert::record_catalogue_item)
        .collect()
}

/// One item of the catalogue, as [`items`] lists it: its names and the facts of its series.
#[must_use]
pub fn item(item: ThreadItem) -> CatalogueItem {
    convert::record_catalogue_item(convert::item(item))
}

/// The threads of `item` by their designations, in the catalogue's order: by major diameter, then
/// from the coarsest pitch. [`find`] gives the view of each. Empty for `Custom`, which lists no
/// sizes.
#[must_use]
pub fn designations(item: ThreadItem) -> Vec<String> {
    convert::item(item)
        .threads()
        .into_iter()
        .map(catalogue::Thread::designation)
        .collect()
}

/// The threads of `item` as a side takes them, by their designations, in the catalogue's order:
/// ISO 7-1's R threads on a shaft and each size's Rc and then its Rp in a hole; any other item's
/// designations made on that side (a size with a class of the side, or with no class at all).
/// Empty for `Custom`.
#[must_use]
pub fn designations_on(item: ThreadItem, side: ThreadSide) -> Vec<String> {
    convert::item(item).designations_on(convert::side(side))
}

/// The thread `item` lists with this basic major diameter and pitch, millimetres (each to 1e-9
/// mm), by its designation as listed (`M8`, not `M8x1.25`); `None` where it lists none.
#[must_use]
pub fn size_of(item: ThreadItem, major_mm: f64, pitch_mm: f64) -> Option<String> {
    convert::item(item)
        .size_of(major_mm, pitch_mm)
        .map(catalogue::Thread::designation)
}

/// The threads `item` lists at this basic major diameter, millimetres (to 1e-9 mm), by their
/// designations, in the catalogue's order: from the coarsest pitch.
#[must_use]
pub fn sizes_at(item: ThreadItem, major_mm: f64) -> Vec<String> {
    convert::item(item)
        .sizes_at(major_mm)
        .into_iter()
        .map(catalogue::Thread::designation)
        .collect()
}

/// The largest basic major diameter of the threads `item` lists, millimetres; `None` for `Custom`,
/// which lists none.
#[must_use]
pub fn largest_major(item: ThreadItem) -> Option<f64> {
    convert::item(item).largest_major()
}

/// A size of `item` by its basic major diameter and pitch, millimetres: the designation of the
/// thread it lists with them ([`size_of`]); else, for an item with sizes off its lists
/// ([`CatalogueItem::off_list_sizes`]), its family's spelling (`M8.5x1`, `Tr 25x5`, `1/4-21 UNS`).
///
/// # Errors
///
/// [`ThreadRefusal::NotFound`] for an item that has its listed sizes alone, for millimetre numbers
/// of more than six decimals and for inch numbers that make no inch size; the kernel's refusal of
/// numbers that are no length above zero or that the family's rule makes no thread of.
pub fn write_size(item: ThreadItem, major_mm: f64, pitch_mm: f64) -> Result<String, ThreadRefusal> {
    convert::item(item)
        .write_size(major_mm, pitch_mm)
        .map_err(|e| convert::record_refusal(&e))
}

/// The thread a designation names, as data, with what the designation says besides the size (its
/// starts, its hand, a class): the catalogue's own spelling (`1/4-20 UNC`, `M8`), any spelling the
/// thread's family accepts (`M8x1.25`, `1-1/8-7 UNC`), an internal pipe thread (`Rc 1/2`,
/// `Rp 1/2`), a size off the catalogue's lists (`M7x0.9`, `1/4-21 UNS`, `Tr 25x5`), which the
/// kernel works out by its family's rule, or a custom thread (`Custom 10x1.5x60`)
/// ([`CatalogueThread::listed`] is false for the last three). A class may follow ISO 965-1's
/// dash, an en dash (`M20 × 2 – 5H`). The designation is read as its standard writes it
/// (`solidcore::threads::catalogue::read_as_written`).
///
/// # Errors
///
/// [`ThreadRefusal::NotFound`] where the kernel reads the text as no thread; the kernel's
/// refusal where it reads it as numbers that make no thread (a lead that is no whole number of
/// pitches, a pitch too coarse for the diameter, a custom V's angle outside 20 to 90 degrees), and
/// working out the thread's dimensions; [`ThreadRefusal::NotAClass`] for an ISO metric size
/// followed by an end shaped as a class that is no class of ISO 965-1 (`M8-5g`);
/// [`ThreadRefusal::SymbolMismatch`] for a unified callout whose symbol names another series than
/// its size and pitch stand in (`1/4-20 UNF`, which is `1/4-20 UNC`); and
/// [`ThreadRefusal::RepeatedClass`] for an ISO metric class written the same for both diameters
/// (`M8-6g6g`).
pub fn find(designation: &str) -> Result<CatalogueThread, ThreadRefusal> {
    let reading =
        catalogue::read_as_written(designation).map_err(|m| convert::record_misread(&m))?;
    let dimensions = reading
        .thread
        .dimensions()
        .map_err(|e| convert::record_refusal(&e))?;
    let dimensions_mm = dimensions.to_mm();
    Ok(convert::record_reading(
        &reading,
        &dimensions,
        &dimensions_mm,
    ))
}

/// The kernel's thread a designation names, read as [`find`] reads it: as its standard writes it.
///
/// # Errors
///
/// As [`find`].
fn as_written(designation: &str) -> Result<catalogue::Thread, ThreadRefusal> {
    catalogue::read_as_written(designation)
        .map(|r| r.thread)
        .map_err(|m| convert::record_misread(&m))
}

/// The full designation of the thread a designation names: its size as [`find`] spells it, then a
/// hyphen and `class` where one is given, then `-LH` for a left hand (`M8x1-6g-LH`,
/// `1/4-20 UNC-2A-LH`).
///
/// # Errors
///
/// As [`find`]; [`ThreadRefusal::NotFound`] for a class longer than a designation the kernel
/// reads.
pub fn spell(
    designation: &str,
    class: Option<&str>,
    left_hand: bool,
) -> Result<String, ThreadRefusal> {
    as_written(designation)?
        .spelled(class, left_hand)
        .map_err(|e| convert::record_refusal(&e))
}

/// The limits of size of the thread a designation names, in one of its classes
/// ([`CatalogueThread::classes`]): in the unit of its standard and in millimetres as the limits
/// files write them, with where they come from.
///
/// # Errors
///
/// [`ThreadRefusal::NotFound`] where the kernel reads the designation as no thread;
/// [`ThreadRefusal::ClassNotOffered`] where the thread has no class of that name and side; the
/// kernel's [`ThreadRefusal::Invalid`] for a taper pipe thread (R, NPT, NPTF), which is toleranced
/// by gauging and has no limits of size.
pub fn limits(designation: &str, class: &ThreadClass) -> Result<ClassLimits, ThreadRefusal> {
    let thread = as_written(designation)?;
    let Some(offered) = convert::class(thread, class) else {
        return Err(ThreadRefusal::ClassNotOffered {
            class: class.clone(),
        });
    };
    thread
        .limits(offered)
        .map(|made| convert::record_class_limits(&made))
        .map_err(|e| convert::record_refusal(&e))
}

/// The tap drills of the thread a designation names: every drill of every table that has the
/// thread (ISO 2306 for the ISO metric, UNC, UNF and G threads and, for an R thread, the drill of
/// the Rp thread of its size; the federal handbook's tables for the unified threads), and for a Pg
/// thread the Pg rule's drill. Empty for a thread the kernel holds no drill for.
///
/// # Errors
///
/// [`ThreadRefusal::NotFound`] where the kernel reads the designation as no thread; any other
/// refusal is the kernel's, working out the drills.
pub fn tap_drills(designation: &str) -> Result<Vec<TapDrill>, ThreadRefusal> {
    as_written(designation)?
        .tap_drill()
        .map(|drills| drills.iter().map(convert::record_tap_drill).collect())
        .map_err(|e| convert::record_refusal(&e))
}

/// The basic groove of one side of the thread a designation names, millimetres and radians: the
/// standard's basic profile of that side's member between its crest and its root, with straight
/// flanks and flat crests and roots, the polygon a screw sweep cuts. A taper thread's radii are
/// those at its gauge plane, with its taper, gauge length and thread length.
///
/// # Errors
///
/// [`ThreadRefusal::NotFound`] where the kernel reads the text as no thread; the kernel's
/// [`ThreadRefusal::Invalid`] for the knuckle thread, whose round form is no polygon, and for a
/// size whose groove would have no root.
pub fn groove(designation: &str, side: ThreadSide) -> Result<ThreadGroove, ThreadRefusal> {
    as_written(designation)?
        .groove(convert::side(side))
        .map(|made| convert::record_groove(&made))
        .map_err(|e| convert::record_refusal(&e))
}

/// The groove a modelled thread of one side of the thread a designation names is cut with,
/// millimetres and radians, its face first set to [`modelled_crest_diameter`]. With no class, the
/// basic groove ([`groove`]); with a class of the side ([`CatalogueThread::classes`]), the thread
/// at the middle of the class's limits of size with the basic groove's flanks: its pitch diameter,
/// crest and root each at the middle of the class's limits of it, and a crest or root the class
/// leaves open on one side or both moved with the flanks, but not past the limit given. The class
/// is `class`, by its name and side; a class the designation writes is not read.
///
/// # Errors
///
/// [`ThreadRefusal::NotFound`] where the kernel reads the designation as no thread;
/// [`ThreadRefusal::ClassNotOffered`] where the thread has no class of that name and side; the
/// kernel's [`ThreadRefusal::Invalid`] for a class of the other side, for any class of a taper
/// thread (R, Rc, NPT, NPTF: toleranced by gauging, it has no limits of size) and for the knuckle
/// thread, whose round form is no polygon.
pub fn modelled_groove(
    designation: &str,
    side: ThreadSide,
    class: Option<&ThreadClass>,
) -> Result<ThreadGroove, ThreadRefusal> {
    let (thread, class) = thread_and_class(designation, class)?;
    thread
        .modelled_groove(convert::side(side), class.as_ref())
        .map(|made| convert::record_groove(&made))
        .map_err(|e| convert::record_refusal(&e))
}

/// The diameter the face of a modelled thread of one side of the thread a designation names is
/// set to before its groove is cut, millimetres: the crest of [`modelled_groove`]. With no class,
/// a shaft's basic major diameter or a hole's basic minor diameter as the basic groove takes them
/// (a taper thread's at its gauge plane, where its face is a cone); with a class of the side, the
/// middle of the class's limits of that diameter.
///
/// # Errors
///
/// As [`modelled_groove`].
pub fn modelled_crest_diameter(
    designation: &str,
    side: ThreadSide,
    class: Option<&ThreadClass>,
) -> Result<f64, ThreadRefusal> {
    let (thread, class) = thread_and_class(designation, class)?;
    thread
        .modelled_crest_diameter(convert::side(side), class.as_ref())
        .map_err(|e| convert::record_refusal(&e))
}

/// The thread a designation names and, for a class by its name and side, the kernel's class of
/// the thread that it names.
///
/// # Errors
///
/// The kernel's refusal of the designation; [`ThreadRefusal::ClassNotOffered`] where the thread
/// has no class of that name and side.
fn thread_and_class(
    designation: &str,
    class: Option<&ThreadClass>,
) -> Result<(catalogue::Thread, Option<catalogue::Class>), ThreadRefusal> {
    let thread = as_written(designation)?;
    let Some(asked) = class else {
        return Ok((thread, None));
    };
    match convert::class(thread, asked) {
        Some(offered) => Ok((thread, Some(offered))),
        None => Err(ThreadRefusal::ClassNotOffered {
            class: asked.clone(),
        }),
    }
}

/// The one drill to make a tapped hole of the thread a designation names with, millimetres: the
/// federal handbook's drill for classes 1B and 2B that leaves nearest 75 per cent of thread, else
/// ISO 2306's drill (from its tables, or by its rule for any other ISO metric size) or the Pg
/// rule's, else the internal thread's minor diameter to 0.001 mm (a taper thread's at its small
/// end, its thread length in from the gauge plane).
///
/// # Errors
///
/// [`ThreadRefusal::NotFound`] where the kernel reads the text as no thread; any other refusal is
/// the kernel's, working out the drill.
pub fn default_tap_drill(designation: &str) -> Result<f64, ThreadRefusal> {
    as_written(designation)?
        .default_tap_drill()
        .map_err(|e| convert::record_refusal(&e))
}

/// The one drill to make a tapped hole of the thread a designation names with
/// ([`default_tap_drill`]), with the unit of the table it comes from and that table: the federal
/// handbook's in inches, ISO 2306's in millimetres; millimetres and no table for the Pg rule, ISO
/// 2306's rule for a size its tables do not list and an internal minor diameter.
///
/// # Errors
///
/// As [`default_tap_drill`].
pub fn default_drill(designation: &str) -> Result<DefaultDrill, ThreadRefusal> {
    as_written(designation)?
        .default_drill()
        .map(|d| convert::record_default_drill(&d))
        .map_err(|e| convert::record_refusal(&e))
}

/// The drills a tapped hole of the thread a designation names accepts, (smallest, largest),
/// millimetres, by its standard: the drilled hole is the internal thread's minor diameter. In a
/// class whose limits give it, the class's internal minor diameter limits (1/4-20 UNC 2B: 4.9784
/// to 5.2578; M8 6H: 6.647 to 6.912, ISO 965-1); with no class, from the basic minor diameter to
/// the standard's tap drill (M8: 6.646835 to 6.8, ISO 724 and ISO 2306); a taper thread, from its
/// drill (its minor diameter at the small end) to its internal minor diameter at the gauge plane.
///
/// # Errors
///
/// As [`find`]; [`ThreadRefusal::ClassNotOffered`] where the thread has no class of that name and
/// side; the kernel's [`ThreadRefusal::Invalid`] for a class of the external thread; and the
/// refusals of [`default_tap_drill`].
pub fn tap_drill_range(
    designation: &str,
    class: Option<&ThreadClass>,
) -> Result<(f64, f64), ThreadRefusal> {
    let (thread, class) = thread_and_class(designation, class)?;
    thread
        .tap_drill_range(class.as_ref())
        .map_err(|e| convert::record_refusal(&e))
}

/// The radii the thread a designation names spans on a side, (inner, outer), millimetres, from its
/// basic dimensions: an external thread from its root radius to its major radius, an internal
/// thread from its minor radius to its root (the knuckle thread's DIN 405's: the external root
/// d - P, the internal minor d - 0.9 P and major d + 0.1 P).
///
/// # Errors
///
/// As [`find`]; the kernel's refusal working out the thread's dimensions.
pub fn span(designation: &str, side: ThreadSide) -> Result<(f64, f64), ThreadRefusal> {
    as_written(designation)?
        .span(convert::side(side))
        .map_err(|e| convert::record_refusal(&e))
}

/// The size of `item` a cylinder of `diameter_mm` takes on a side, by its designation: by the
/// standards' sizes, their basic diameters and tap drills, among the item's sizes as the side takes
/// them ([`designations_on`]) and, for a face past the item's largest size, its family's sizes
/// beyond it at their coarsest pitch (a 100 mm shaft of the ISO metric coarse series takes
/// `M100x6`). A shaft takes the size whose basic major diameter is nearest; a hole, by the
/// [`FitRule::Nominal`] rule, the size whose basic major diameter it is drawn at (to 1e-6 mm),
/// else the one whose tap drill is nearest, by the [`FitRule::DrillOnly`] rule by the drill alone.
/// `None` for a diameter that is no length above zero or lies outside every size's basic span, and
/// for `Custom`.
#[must_use]
pub fn fit(item: ThreadItem, diameter_mm: f64, side: ThreadSide, rule: FitRule) -> Option<String> {
    convert::item(item)
        .fit(diameter_mm, convert::side(side), convert::fit_rule(rule))
        .map(catalogue::Thread::designation)
}

/// Whether a face of `diameter_mm` takes the thread a designation names on a side: within one
/// pitch of the thread's diameters (a shaft of its major, a hole of its internal minor to major),
/// or [`fit`] on the thread's series, with the thread itself among its sizes, picks a size of the
/// thread's basic major diameter for it by the [`FitRule::Nominal`] rule.
///
/// # Errors
///
/// As [`find`].
pub fn fits(designation: &str, side: ThreadSide, diameter_mm: f64) -> Result<bool, ThreadRefusal> {
    as_written(designation)?
        .fits(convert::side(side), diameter_mm)
        .map_err(|e| convert::record_refusal(&e))
}

/// A groove's axial width at radius `r`, millimetres: its pitch less the tooth's width there.
#[must_use]
pub fn groove_width(g: &ThreadGroove, r: f64) -> f64 {
    convert::groove(g).width(r)
}

/// A groove's (-z, +z) extents at radius `r`, millimetres, its root flat centred on z = 0.
#[must_use]
pub fn groove_extents(g: &ThreadGroove, r: f64) -> (f64, f64) {
    convert::groove(g).extents(r)
}

/// A groove's major radius, millimetres: an external groove's crest, an internal one's root.
#[must_use]
pub fn groove_major_r(g: &ThreadGroove) -> f64 {
    convert::groove(g).major_r()
}

/// The same groove where the thread's major diameter is `major_diameter`, millimetres: every radius
/// moved by as much as the major radius moves (a taper thread's groove along its cone).
#[must_use]
pub fn groove_at_major(g: &ThreadGroove, major_diameter: f64) -> ThreadGroove {
    convert::record_groove(&convert::groove(g).at_major(major_diameter))
}

/// The major diameter where a thread of a groove starts at its free end, millimetres: a taper
/// external thread's at its small end, its gauge length before the gauge plane; an internal one's
/// and a parallel thread's, the groove's own.
#[must_use]
pub fn groove_start_major(g: &ThreadGroove) -> f64 {
    convert::groove(g).start_major()
}

/// How far a groove's cutting section reaches past the face or the crest into air, millimetres:
/// 0.05 P out from an external thread and 0.1 P in from an internal one, never more than half the
/// distance past the crest at which the groove would meet its neighbouring turn (an ISO thread
/// takes the whole 0.05 P or 0.1 P, a 90 degree V's narrower crest P/32).
#[must_use]
pub fn groove_reach(g: &ThreadGroove) -> f64 {
    convert::groove(g).reach()
}

/// The section a screw sweep carries to cut a groove from a face of radius `face_r`, millimetres:
/// its (radius, axial) points, the root flat centred on z = 0, and its axial width at its
/// outermost radius into the air (`solidcore::threads::catalogue::Groove::section`).
#[must_use]
pub fn groove_section(g: &ThreadGroove, face_r: f64) -> (Vec<[f64; 2]>, f64) {
    convert::groove(g).section(face_r)
}

/// The designation of a custom thread (the item `Custom`) of a profile at a major diameter and a
/// pitch in millimetres, each to six decimals: a V's `Custom <d>x<P>x<angle>`, another profile's
/// `Custom <symbol><d>x<P>`, as the kernel writes it
/// (`Custom 10x1.5x60`, `Custom Tr20x2.5`).
///
/// # Errors
///
/// The kernel's refusal of the numbers: a V's angle outside 20 to 90 degrees, a diameter or a pitch
/// not above zero, a pitch above the diameter or too coarse for it.
pub fn custom_designation(
    profile: CustomProfile,
    major_mm: f64,
    pitch_mm: f64,
) -> Result<String, ThreadRefusal> {
    convert::custom_profile(profile)
        .and_then(|p| custom::Thread::of_mm(p, major_mm, pitch_mm))
        .map(custom::Thread::designation)
        .map_err(|e| convert::record_refusal(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::threads::types;
    use solidcore::threads::ThreadFailure;
    use solidcore::SolidError;
    use solidcore_record::threads::{
        DrillTable, SizeLimits, TapDrillFrom, ThreadDimensions, ThreadFamily, ThreadForm,
        ThreadGroup, ThreadProfile, ThreadStanding, ThreadUnit, TipStandard,
    };

    /// The record's dimensions for the kernel's `k`, number for number, in `unit`.
    fn dimensions(k: &catalogue::Dimensions, unit: ThreadUnit) -> ThreadDimensions {
        ThreadDimensions {
            unit,
            major: k.major,
            pitch: k.pitch,
            tpi: k.tpi,
            pitch_diameter: k.pitch_diameter,
            minor_internal: k.minor_internal,
            root_external: k.root_external,
            major_internal: k.major_internal,
            thread_height: k.thread_height,
            crest_clearance: k.crest_clearance,
            root_radius: k.root_radius.map(|(least, most)| [least, most]),
            crest_root_radius: k.crest_root_radius,
            pitch_diameter_at_small_end: k.pitch_diameter_at_small_end,
            effective_thread_length: k.effective_thread_length,
        }
    }

    /// The record's form for the kernel's `k`, whose kind of profile is `profile`.
    fn form(k: &catalogue::Form, profile: ThreadProfile) -> ThreadForm {
        ThreadForm {
            profile,
            flanks: k.flanks.map(|(first, second)| [first, second]),
            included_angle: k.included_angle(),
            taper: k.taper,
        }
    }

    /// The record's limits for the kernel's `k`, limit for limit.
    fn size_limits(k: &types::Limits) -> SizeLimits {
        SizeLimits {
            major_max: k.major_max,
            major_min: k.major_min,
            pitch_max: k.pitch_max,
            pitch_min: k.pitch_min,
            minor_max: k.minor_max,
            minor_min: k.minor_min,
        }
    }

    /// The kernel's classes of `t` by name and side, in its order.
    fn classes(t: catalogue::Thread) -> Vec<ThreadClass> {
        let side = |s: types::Side| match s {
            types::Side::External => ThreadSide::External,
            types::Side::Internal => ThreadSide::Internal,
        };
        t.classes()
            .into_iter()
            .map(|c| ThreadClass {
                name: c.name(),
                side: side(c.side()),
            })
            .collect()
    }

    /// The kernel's class of `t` named `name`.
    fn kernel_class(t: catalogue::Thread, name: &str) -> catalogue::Class {
        t.classes().into_iter().find(|c| c.name() == name).unwrap()
    }

    /// The quarter-inch unified coarse thread and its class 2B: the view and the limits are the
    /// kernel's own answers, number for number.
    #[test]
    fn a_unified_thread_and_its_2b_limits_are_the_kernels() {
        let kernel = catalogue::find("1/4-20 UNC").unwrap();
        let thread = find("1/4-20 UNC").unwrap();
        assert_eq!(thread.designation, kernel.designation());
        assert_eq!(thread.item, ThreadItem::Unc);
        assert_eq!(thread.group, ThreadGroup::Fastener);
        assert_eq!(thread.unit, ThreadUnit::Inch);
        assert_eq!(thread.standing, ThreadStanding::Standard);
        let inches = dimensions(&kernel.dimensions().unwrap(), ThreadUnit::Inch);
        assert_eq!(thread.dimensions, inches);
        let mm = dimensions(&kernel.dimensions_mm().unwrap(), ThreadUnit::Millimetre);
        assert_eq!(thread.dimensions_mm, mm);
        assert_eq!(thread.form, form(&kernel.form(), ThreadProfile::V));
        assert_eq!(thread.classes, classes(kernel));
        // 2B is class 2 of the internal thread.
        let two_b = thread.classes.iter().find(|c| c.name == "2B").unwrap();
        assert_eq!(two_b.side, ThreadSide::Internal);
        let made = limits(&thread.designation, two_b).unwrap();
        let expected = kernel.limits(kernel_class(kernel, "2B")).unwrap();
        assert_eq!(made.class, *two_b);
        assert_eq!(made.side, ThreadSide::Internal);
        assert_eq!(made.unit, ThreadUnit::Inch);
        assert_eq!(made.limits, size_limits(&expected.limits));
        assert_eq!(made.limits_mm, size_limits(&expected.limits_mm));
        assert!(made.provenance.is_some());
        assert_eq!(
            made.provenance,
            expected.provenance.map(convert::record_provenance)
        );
    }

    /// The thread's tap drills are the kernel's, drill for drill: ISO 2306's and the handbook's
    /// inch drills, 13/64 among them.
    #[test]
    fn a_unified_thread_has_the_kernels_tap_drills() {
        let kernel = catalogue::find("1/4-20 UNC").unwrap().tap_drill().unwrap();
        let drills = tap_drills("1/4-20 UNC").unwrap();
        assert_eq!(drills.len(), kernel.len());
        for (made, expected) in drills.iter().zip(&kernel) {
            assert_eq!(made.diameter_mm, expected.diameter_mm);
            let drill = made.drill.as_ref().unwrap();
            let k = expected.drill.as_ref().unwrap();
            assert_eq!(drill.diameter, k.diameter);
            assert_eq!(drill.diameter_mm, k.diameter_mm);
            assert_eq!(drill.fraction, k.fraction);
            assert_eq!(drill.percent_of_thread, k.percent_of_thread);
            assert_eq!(drill.probable_oversize, k.probable_oversize);
            assert_eq!(drill.probable_hole, k.probable_hole);
            assert_eq!(drill.probable_hole_mm, k.probable_hole_mm);
            assert_eq!(drill.percent_at_probable_hole, k.percent_at_probable_hole);
            assert_eq!(drill.not_in_iso_r_235, k.not_in_iso_r_235);
            assert_eq!(drill.kept_as_printed.len(), k.kept_as_printed.len());
        }
        let iso = TapDrillFrom::Table {
            table: DrillTable::Unc,
        };
        assert!(drills.iter().any(|d| d.from == iso));
        let handbook = TapDrillFrom::Table {
            table: DrillTable::Handbook,
        };
        assert!(drills.iter().any(|d| d.from == handbook));
        let fractions: Vec<&str> = drills
            .iter()
            .filter_map(|d| d.drill.as_ref()?.fraction.as_deref())
            .collect();
        assert!(fractions.contains(&"13/64"));
    }

    /// M8 and its class 6g, found by another spelling: the view, the limits and the tap drill are
    /// the kernel's own answers, and a metric thread's millimetres are its own numbers.
    #[test]
    fn a_metric_thread_and_its_6g_limits_are_the_kernels() {
        let kernel = catalogue::find("M8").unwrap();
        let thread = find("M8x1.25").unwrap();
        assert_eq!(thread, find("M8").unwrap());
        assert_eq!(thread.designation, kernel.designation());
        assert_eq!(thread.item, ThreadItem::IsoMetricCoarse);
        assert_eq!(thread.group, ThreadGroup::Fastener);
        assert_eq!(thread.unit, ThreadUnit::Millimetre);
        let mm = dimensions(&kernel.dimensions().unwrap(), ThreadUnit::Millimetre);
        assert_eq!(thread.dimensions, mm);
        assert_eq!(thread.dimensions_mm, mm);
        assert_eq!(thread.form, form(&kernel.form(), ThreadProfile::V));
        assert_eq!(thread.classes, classes(kernel));
        // 6g is a class of the external thread.
        let six_g = thread.classes.iter().find(|c| c.name == "6g").unwrap();
        assert_eq!(six_g.side, ThreadSide::External);
        let made = limits("M8", six_g).unwrap();
        let expected = kernel.limits(kernel_class(kernel, "6g")).unwrap();
        assert_eq!(made.class, *six_g);
        assert_eq!(made.unit, ThreadUnit::Millimetre);
        assert_eq!(made.limits, size_limits(&expected.limits));
        assert_eq!(made.limits_mm, made.limits);
        assert_eq!(
            made.provenance,
            expected.provenance.map(convert::record_provenance)
        );
        // ISO 2306's drill, from its table of the coarse threads.
        let drills = tap_drills("M8").unwrap();
        let kernel_drills = kernel.tap_drill().unwrap();
        assert_eq!(drills.len(), kernel_drills.len());
        let first = drills.first().unwrap();
        assert_eq!(first.diameter_mm, kernel_drills[0].diameter_mm);
        let coarse = TapDrillFrom::Table {
            table: DrillTable::MetricCoarse,
        };
        assert_eq!(first.from, coarse);
    }

    /// The items are the kernel's, in its order, with its names; the threads of an item are the
    /// kernel's by designation, and each designation finds a thread of that item.
    #[test]
    fn the_items_and_their_threads_are_the_kernels() {
        let listed = items();
        assert_eq!(listed.len(), catalogue::Item::ALL.len());
        for (entry, item) in listed.iter().zip(catalogue::Item::ALL) {
            assert_eq!(convert::item(entry.item), item);
            assert_eq!(entry.name, item.name());
            assert_eq!(entry.group_name, item.group().name());
        }
        let unc = listed.iter().find(|e| e.item == ThreadItem::Unc).unwrap();
        assert_eq!(unc.group, ThreadGroup::Fastener);
        let kernel: Vec<String> = catalogue::Item::Unc
            .threads()
            .into_iter()
            .map(catalogue::Thread::designation)
            .collect();
        let named = designations(ThreadItem::Unc);
        assert_eq!(named, kernel);
        assert!(named.iter().any(|d| d == "1/4-20 UNC"));
        for designation in &named {
            let thread = find(designation).unwrap();
            assert_eq!(thread.item, ThreadItem::Unc, "{designation}");
            assert_eq!(&thread.designation, designation);
        }
    }

    /// A designation the kernel reads as no thread is refused as the kernel refuses it, by every
    /// function that takes one.
    #[test]
    fn an_unknown_designation_is_refused_as_the_kernel_refuses_it() {
        let long = "M8".repeat(40);
        let class = ThreadClass {
            name: "6g".to_string(),
            side: ThreadSide::External,
        };
        for text in ["M8x", "1/4-20 UNX", "", "a screw", long.as_str()] {
            let kernel = catalogue::find(text).unwrap_err();
            let Some(&ThreadFailure::NotFound { what }) = kernel.thread_failure() else {
                panic!("{text}: {kernel:?}");
            };
            let refused = ThreadRefusal::NotFound {
                what: what.to_string(),
            };
            assert_eq!(find(text), Err(refused.clone()), "{text}");
            assert_eq!(limits(text, &class), Err(refused.clone()), "{text}");
            assert_eq!(tap_drills(text), Err(refused.clone()), "{text}");
            assert_eq!(
                groove(text, ThreadSide::External),
                Err(refused.clone()),
                "{text}"
            );
            assert_eq!(default_tap_drill(text), Err(refused), "{text}");
        }
    }

    /// A size off the catalogue's lists is the kernel's thread by its family's rule, not listed,
    /// with the classes the rule gives; a designation's lead, hand and class come with the
    /// thread, which its own designation names alone.
    #[test]
    fn a_size_off_the_lists_comes_with_its_starts_hand_and_class() {
        let custom = find("M7x0.9").unwrap();
        let kernel = catalogue::find("M7x0.9").unwrap();
        assert!(!custom.listed && !kernel.is_listed());
        assert_eq!(custom.designation, "M7x0.9");
        assert_eq!(custom.item, ThreadItem::IsoMetricFine);
        assert_eq!(
            (custom.dimensions_mm.major, custom.dimensions_mm.pitch),
            (7.0, 0.9)
        );
        assert_eq!(custom.classes, classes(kernel));
        assert!(custom.classes.iter().any(|c| c.name == "6g"));
        assert_eq!(
            (custom.starts, custom.left_hand, custom.class.clone()),
            (1, false, None)
        );
        let lead = find("M16xPh3P1.5-LH").unwrap();
        assert_eq!(lead.designation, "M16x1.5");
        assert!(lead.listed);
        assert_eq!((lead.starts, lead.left_hand), (2, true));
        let classed = find("1/4-20 unc-2a").unwrap();
        assert_eq!(classed.designation, "1/4-20 UNC");
        assert_eq!(classed.class.as_deref(), Some("2A"));
        let rc = find("Rc 1/2").unwrap();
        assert_eq!((rc.item, rc.listed), (ThreadItem::BsptR, false));
        assert!(rc.form.taper.is_some());
        let rp = find("RP1/2").unwrap();
        assert_eq!((rp.designation.as_str(), rp.form.taper), ("Rp 1/2", None));
    }

    /// The basic groove of a side and the one drill a tapped hole takes are the kernel's, number
    /// for number; the knuckle thread's groove is refused as the kernel refuses it.
    #[test]
    fn a_groove_and_a_default_drill_are_the_kernels() {
        for (designation, side) in [
            ("M8", ThreadSide::External),
            ("M8", ThreadSide::Internal),
            ("1/4-20 UNC", ThreadSide::Internal),
            ("Tr 40x7", ThreadSide::External),
            ("1/2 NPT", ThreadSide::External),
        ] {
            let thread = catalogue::find(designation).unwrap();
            let made = thread.groove(convert::side(side)).unwrap();
            let expected = convert::record_groove(&made);
            assert_eq!(groove(designation, side), Ok(expected), "{designation}");
            assert_eq!(expected.internal, side == ThreadSide::Internal);
            assert_eq!(
                default_tap_drill(designation),
                Ok(thread.default_tap_drill().unwrap()),
                "{designation}"
            );
        }
        assert_eq!(default_tap_drill("1/4-20 UNC"), Ok(5.1054));
        assert_eq!(default_tap_drill("M8"), Ok(6.8));
        let npt = groove("1/2 NPT", ThreadSide::External).unwrap();
        assert_eq!(npt.taper, Some(0.0625));
        assert!(npt.gauge_length.is_some() && npt.thread_length.is_some());
        let knuckle = catalogue::find("Rd 40 x 1/6").unwrap();
        let why = knuckle.groove(types::Side::External).unwrap_err();
        let Some(&ThreadFailure::Invalid { why }) = why.thread_failure() else {
            panic!("{why:?}");
        };
        let refused = ThreadRefusal::Invalid {
            why: why.to_string(),
        };
        assert_eq!(groove("Rd 40 x 1/6", ThreadSide::External), Err(refused));
    }

    /// A class the thread does not have, by its name or by its side, is refused before the kernel
    /// is asked for limits.
    #[test]
    fn a_class_the_thread_does_not_offer_is_refused() {
        for (name, side) in [
            ("2B", ThreadSide::Internal),
            ("6g", ThreadSide::Internal),
            ("6H", ThreadSide::External),
        ] {
            let class = ThreadClass {
                name: name.to_string(),
                side,
            };
            let refused = ThreadRefusal::ClassNotOffered {
                class: class.clone(),
            };
            assert_eq!(limits("M8", &class), Err(refused), "{name}");
        }
    }

    /// A taper pipe thread lists its classes, and its limits are refused as the kernel refuses
    /// them: it is toleranced by gauging.
    #[test]
    fn a_taper_pipe_thread_has_classes_but_no_limits() {
        let kernel = catalogue::find("1/2 NPT").unwrap();
        let thread = find("1/2 NPT").unwrap();
        assert_eq!(thread.item, ThreadItem::Npt);
        assert_eq!(thread.form.taper, kernel.form().taper);
        assert!(thread.form.taper.is_some());
        assert_eq!(thread.classes, classes(kernel));
        let first = thread.classes.first().unwrap();
        let refused = limits(&thread.designation, first).unwrap_err();
        let expected = kernel.limits(kernel.classes()[0]).unwrap_err();
        let Some(&ThreadFailure::Invalid { why }) = expected.thread_failure() else {
            panic!("{expected:?}");
        };
        let invalid = ThreadRefusal::Invalid {
            why: why.to_string(),
        };
        assert_eq!(refused, invalid);
    }

    /// A kernel error that carries no thread failure comes as the routine that refused.
    #[test]
    fn another_kernel_error_names_its_routine() {
        let refused = convert::record_refusal(&SolidError::sm_err("threads::elsewhere"));
        let kernel = ThreadRefusal::Kernel {
            operation: "threads::elsewhere".to_string(),
        };
        assert_eq!(refused, kernel);
    }

    /// A modelled thread's groove and the diameter its face is set to are the kernel's, number for
    /// number: in a class (6g and 6H of M6, 2A and 2B of 1/4-20 UNC) the kernel's groove at the
    /// middle of the class, which is not the basic groove; with no class the basic groove and its
    /// crest.
    #[test]
    fn a_modelled_groove_and_its_face_are_the_kernels() {
        for (designation, name, side) in [
            ("M6", "6g", ThreadSide::External),
            ("M6", "6H", ThreadSide::Internal),
            ("1/4-20 UNC", "2A", ThreadSide::External),
            ("1/4-20 UNC", "2B", ThreadSide::Internal),
        ] {
            let kernel = catalogue::find(designation).unwrap();
            let class = ThreadClass {
                name: name.to_string(),
                side,
            };
            let offered = convert::class(kernel, &class).unwrap();
            let on = convert::side(side);
            let made = kernel.modelled_groove(on, Some(&offered)).unwrap();
            let basic = kernel.groove(on).unwrap();
            assert_ne!(made, basic, "{designation} {name}");
            let expected = convert::record_groove(&made);
            let record = modelled_groove(designation, side, Some(&class));
            assert_eq!(record, Ok(expected), "{designation} {name}");
            let face = modelled_crest_diameter(designation, side, Some(&class));
            assert_eq!(face, Ok(2.0 * made.crest_r), "{designation} {name}");
        }
        for (designation, side) in [
            ("M8", ThreadSide::External),
            ("1/2 NPT", ThreadSide::Internal),
        ] {
            let basic = groove(designation, side);
            assert_eq!(modelled_groove(designation, side, None), basic);
            let crest = basic.map(|g| 2.0 * g.crest_r);
            assert_eq!(modelled_crest_diameter(designation, side, None), crest);
        }
    }

    /// A modelled thread's class is refused as `limits` refuses it where the thread has no class of
    /// that name and side, and as the kernel refuses it where the class is of the other side or
    /// of a taper thread; a designation the kernel reads as no thread is refused as it refuses it.
    #[test]
    fn a_modelled_groove_refuses_a_class_as_the_kernel_does() {
        let side = ThreadSide::External;
        let shaft = ThreadClass {
            name: "6H".to_string(),
            side,
        };
        let not_offered = ThreadRefusal::ClassNotOffered {
            class: shaft.clone(),
        };
        let cut = modelled_groove("M6", side, Some(&shaft));
        assert_eq!(cut, Err(not_offered.clone()));
        let face = modelled_crest_diameter("M6", side, Some(&shaft));
        assert_eq!(face, Err(not_offered));
        // 6H is a class of the hole, which the kernel refuses on a shaft.
        let hole = ThreadClass {
            name: "6H".to_string(),
            side: ThreadSide::Internal,
        };
        let kernel = catalogue::find("M6").unwrap();
        let six_h = convert::class(kernel, &hole).unwrap();
        let why = kernel.modelled_groove(types::Side::External, Some(&six_h));
        let refused = convert::record_refusal(&why.unwrap_err());
        assert!(
            matches!(refused, ThreadRefusal::Invalid { .. }),
            "{refused:?}"
        );
        let cut = modelled_groove("M6", side, Some(&hole));
        assert_eq!(cut, Err(refused.clone()));
        let face = modelled_crest_diameter("M6", side, Some(&hole));
        assert_eq!(face, Err(refused));
        // Every class of a taper pipe thread, on its own side.
        let npt = find("1/2 NPT").unwrap();
        for class in &npt.classes {
            let refused = modelled_groove("1/2 NPT", class.side, Some(class));
            assert!(
                matches!(refused, Err(ThreadRefusal::Invalid { .. })),
                "{refused:?}"
            );
        }
        for text in ["M8x", "a screw"] {
            let refused = find(text).unwrap_err();
            let cut = modelled_groove(text, side, None);
            assert_eq!(cut, Err(refused.clone()), "{text}");
            let face = modelled_crest_diameter(text, side, Some(&hole));
            assert_eq!(face, Err(refused), "{text}");
        }
    }

    /// A custom thread is the kernel's, number for number: the last item, `Custom`, alone in the
    /// last group, lists no sizes; `Custom 10x1.5x60`, in any spelling, is unlisted and
    /// user-defined, with no classes, the V form and one tap drill, the internal basic minor
    /// diameter (10 - 5/4 x 1.5 x sqrt(3)/2 = 8.37620 mm, to 0.001 mm 8.376), and the kernel's
    /// grooves. A class is refused before the kernel is asked, and a V outside 20 to 90 degrees as
    /// the kernel refuses it.
    #[test]
    fn a_custom_thread_is_the_kernels() {
        let listed = items();
        let last = listed.last().unwrap();
        assert_eq!(
            (last.item, last.name.as_str(), last.group),
            (ThreadItem::Custom, "Custom", ThreadGroup::Custom)
        );
        assert_eq!(last.group_name, catalogue::Group::Custom.name());
        assert!(designations(ThreadItem::Custom).is_empty());
        let designation = "Custom 10x1.5x60";
        let kernel = catalogue::find(designation).unwrap();
        let thread = find("custom 10 x 1.5 x 60").unwrap();
        assert_eq!(thread.designation, designation);
        assert_eq!(thread.designation, kernel.designation());
        assert_eq!(thread.item, ThreadItem::Custom);
        assert_eq!(thread.group, ThreadGroup::Custom);
        assert_eq!(
            (thread.listed, thread.unit),
            (false, ThreadUnit::Millimetre)
        );
        assert_eq!(thread.standing, ThreadStanding::UserDefined);
        assert!(thread.classes.is_empty());
        let mm = dimensions(&kernel.dimensions().unwrap(), ThreadUnit::Millimetre);
        assert_eq!((thread.dimensions, thread.dimensions_mm), (mm, mm));
        assert_eq!(thread.form, form(&kernel.form(), ThreadProfile::V));
        assert_eq!(thread.form.flanks, Some([30.0, 30.0]));
        let drills = tap_drills(designation).unwrap();
        assert_eq!(drills.len(), 1);
        assert_eq!(drills[0].from, TapDrillFrom::BasicMinor);
        assert_eq!((drills[0].diameter_mm, &drills[0].drill), (8.376, &None));
        assert_eq!(default_tap_drill(designation), Ok(8.376));
        for side in [ThreadSide::External, ThreadSide::Internal] {
            let made = kernel.groove(convert::side(side)).unwrap();
            let expected = Ok(convert::record_groove(&made));
            assert_eq!(groove(designation, side), expected);
            assert_eq!(modelled_groove(designation, side, None), expected);
        }
        let class = ThreadClass {
            name: "6g".to_string(),
            side: ThreadSide::External,
        };
        let not_offered = ThreadRefusal::ClassNotOffered {
            class: class.clone(),
        };
        assert_eq!(limits(designation, &class), Err(not_offered.clone()));
        let cut = modelled_groove(designation, ThreadSide::External, Some(&class));
        assert_eq!(cut, Err(not_offered));
        for text in ["Custom 10x1.5x19", "Custom 10x1.5x91"] {
            let kernel = catalogue::find(text).unwrap_err();
            let Some(&ThreadFailure::Invalid { why }) = kernel.thread_failure() else {
                panic!("{text}: {kernel:?}");
            };
            let refused = ThreadRefusal::Invalid {
                why: why.to_string(),
            };
            assert_eq!(find(text), Err(refused), "{text}");
        }
    }

    /// The facts of each series are the kernel's, item for item: ISO metric coarse in the ISO
    /// metric family, in millimetres, of the V profile, with sizes off its lists and ISO 4753's
    /// chamfered tip; UNC unified, in inches; ISO 7-1's series on both sides; the STI inch threads
    /// inside alone.
    #[test]
    fn a_series_facts_are_the_kernels() {
        for (entry, k) in items().iter().zip(catalogue::Item::ALL) {
            assert_eq!(item(entry.item), *entry);
            let sides = k.sides();
            assert_eq!(
                (entry.sides.external, entry.sides.internal),
                (sides.external, sides.internal),
                "{k}"
            );
            assert_eq!(entry.family.is_some(), k.series_family().is_some(), "{k}");
            assert_eq!(entry.unit, convert::record_unit(k.unit()), "{k}");
            let profile = convert::record_profile(k.form().profile);
            assert_eq!(entry.profile, profile, "{k}");
            assert_eq!(entry.off_list_sizes, k.off_list_sizes(), "{k}");
            assert_eq!(entry.tip.is_some(), k.tip().is_some(), "{k}");
        }
        let coarse = item(ThreadItem::IsoMetricCoarse);
        assert_eq!(coarse.family, Some(ThreadFamily::IsoMetric));
        assert_eq!(
            (
                coarse.unit,
                coarse.profile,
                coarse.off_list_sizes,
                coarse.tip
            ),
            (
                ThreadUnit::Millimetre,
                ThreadProfile::V,
                true,
                Some(TipStandard::Iso4753)
            )
        );
        let unc = item(ThreadItem::Unc);
        assert_eq!(
            (unc.family, unc.unit),
            (Some(ThreadFamily::Unified), ThreadUnit::Inch)
        );
        assert_eq!((unc.off_list_sizes, unc.tip), (false, None));
        let bspt = item(ThreadItem::BsptR).sides;
        assert!(bspt.external && bspt.internal);
        let sti = item(ThreadItem::StiInch).sides;
        assert!(!sti.external && sti.internal);
    }

    /// The sizes of a series on a side, by their numbers and the size a face takes are the
    /// kernel's: ISO 7-1's Rc and Rp in a hole; ISO 261's M8 for 8 x 1.25 and the fine sizes at 8
    /// mm, M8x1 and M8x0.75; M68 the largest coarse size; `M8.5x1` written by its numbers; M12 for a
    /// 12 mm hole drawn at its nominal, M14 by the drill alone (ISO 2306 drills it at 12 mm); past
    /// M68, M100x6 for a 100 mm shaft. A 6.3 mm hole takes M7 (ISO 2306's 6.0 mm drill), not M8; a
    /// 14.6 mm shaft takes M14.
    #[test]
    fn sizes_and_fits_are_the_kernels() {
        let hole = designations_on(ThreadItem::BsptR, ThreadSide::Internal);
        assert_eq!(
            hole.get(..2),
            Some(&["Rc 1/16".to_string(), "Rp 1/16".to_string()][..])
        );
        let coarse = ThreadItem::IsoMetricCoarse;
        assert_eq!(size_of(coarse, 8.0, 1.25).as_deref(), Some("M8"));
        assert_eq!(
            sizes_at(ThreadItem::IsoMetricFine, 8.0),
            ["M8x1", "M8x0.75"]
        );
        assert_eq!(largest_major(coarse), Some(68.0));
        assert_eq!(write_size(coarse, 8.5, 1.0).as_deref(), Ok("M8.5x1"));
        let refused = write_size(ThreadItem::Unc, 6.35, 25.4 / 21.0);
        assert!(
            matches!(refused, Err(ThreadRefusal::NotFound { .. })),
            "{refused:?}"
        );
        let internal = ThreadSide::Internal;
        let m12 = fit(coarse, 12.0, internal, FitRule::Nominal);
        assert_eq!(m12.as_deref(), Some("M12"));
        let m14 = fit(coarse, 12.0, internal, FitRule::DrillOnly);
        assert_eq!(m14.as_deref(), Some("M14"));
        let big = fit(coarse, 100.0, ThreadSide::External, FitRule::Nominal);
        assert_eq!(big.as_deref(), Some("M100x6"));
        assert_eq!(fits("M8", internal, 6.3), Ok(true));
        assert_eq!(fits("M8", internal, 5.3), Ok(false));
        assert_eq!(fits("M14", ThreadSide::External, 14.6), Ok(true));
        let g = groove("M8", internal).unwrap();
        assert_eq!(fits("M8", internal, 2.0 * g.crest_r), Ok(true));
        let kernel = catalogue::find("M8").unwrap();
        assert_eq!(
            span("M8", ThreadSide::External).ok(),
            kernel.span(types::Side::External).ok()
        );
        assert!(matches!(
            span("M8x", internal),
            Err(ThreadRefusal::NotFound { .. })
        ));
    }

    /// A tapped hole's drill with its table, the drills it accepts, a thread's full spelling and a
    /// custom thread's designation are the kernel's: 1/4-20 UNC the handbook's No. 7 drill in
    /// inches, M8 ISO 2306's 6.8 mm, `Custom 10x1.5x60` its basic minor diameter from no table;
    /// M8 in 6H from 6.647 to 6.912 mm (ISO 965-1), a class of the shaft refused and a class the
    /// thread lacks as not offered.
    #[test]
    fn drills_spellings_and_custom_designations_are_the_kernels() {
        let unc = default_drill("1/4-20 UNC").unwrap();
        assert_eq!(
            (unc.diameter_mm, unc.unit, unc.from_table),
            (5.1054, ThreadUnit::Inch, Some(DrillTable::Handbook))
        );
        let m8 = default_drill("M8").unwrap();
        assert_eq!(
            (m8.diameter_mm, m8.unit, m8.from_table),
            (6.8, ThreadUnit::Millimetre, Some(DrillTable::MetricCoarse))
        );
        let custom = default_drill("Custom 10x1.5x60").unwrap();
        assert_eq!(
            (custom.diameter_mm, custom.unit, custom.from_table),
            (8.376, ThreadUnit::Millimetre, None)
        );
        let class = |name: &str, side| ThreadClass {
            name: name.to_string(),
            side,
        };
        let six_h = class("6H", ThreadSide::Internal);
        assert_eq!(tap_drill_range("M8", Some(&six_h)), Ok((6.647, 6.912)));
        let six_g = class("6g", ThreadSide::External);
        let refused = tap_drill_range("M8", Some(&six_g));
        assert!(
            matches!(refused, Err(ThreadRefusal::Invalid { .. })),
            "{refused:?}"
        );
        let lacks = class("6H", ThreadSide::External);
        let not_offered = ThreadRefusal::ClassNotOffered {
            class: lacks.clone(),
        };
        assert_eq!(tap_drill_range("M8", Some(&lacks)), Err(not_offered));
        assert_eq!(spell("M8x1", Some("6g"), true).as_deref(), Ok("M8x1-6g-LH"));
        assert_eq!(
            spell("1/4-20 unc-2a", None, false).as_deref(),
            Ok("1/4-20 UNC")
        );
        let refused = spell("1/4-20 UNF", None, false);
        assert!(
            matches!(refused, Err(ThreadRefusal::SymbolMismatch { .. })),
            "{refused:?}"
        );
        for (profile, d, p, written) in [
            (CustomProfile::V(60.0), 10.0, 1.5, "Custom 10x1.5x60"),
            (CustomProfile::Trapezoidal, 20.0, 2.5, "Custom Tr20x2.5"),
            (
                CustomProfile::InchButtress,
                50.8,
                6.35,
                "Custom Butt50.8x6.35",
            ),
        ] {
            let made = custom_designation(profile, d, p);
            assert_eq!(made.as_deref(), Ok(written), "{written}");
        }
        let refused = custom_designation(CustomProfile::V(19.0), 10.0, 1.5);
        assert!(
            matches!(refused, Err(ThreadRefusal::Invalid { .. })),
            "{refused:?}"
        );
    }

    /// `find` reads a designation as its standard writes it: an en dash before a class is the
    /// hyphen; a class that is no ISO 965-1 class, one written twice and a unified symbol of another
    /// series are refused as data, the class or the series and size named; the other functions read
    /// a designation as `find` does. A thread's view carries its nominal and a custom thread's
    /// profile, the V's angle as read.
    #[test]
    fn a_designation_is_read_as_written() {
        let not_a_class = ThreadRefusal::NotAClass {
            class: "5g".to_string(),
        };
        assert_eq!(find("M8-5g"), Err(not_a_class));
        let twice = ThreadRefusal::RepeatedClass {
            class: "6g6g".to_string(),
        };
        assert_eq!(find("M8-6g6g"), Err(twice));
        let symbol = ThreadRefusal::SymbolMismatch {
            named: ThreadItem::Unf,
            found: "1/4-20 UNC".to_string(),
        };
        assert_eq!(find("1/4-20 UNF"), Err(symbol.clone()));
        assert_eq!(groove("1/4-20 UNF", ThreadSide::External), Err(symbol));
        let typeset = find("M20 × 2 – 5H").unwrap();
        assert_eq!(
            (typeset.designation.as_str(), typeset.class.as_deref()),
            ("M20x2", Some("5H"))
        );
        for (text, nominal) in [
            ("M6x0.75", "M6"),
            ("1/4-20 UNC", "1/4"),
            ("#10-24 UNC", "#10"),
        ] {
            assert_eq!(find(text).unwrap().nominal, nominal, "{text}");
        }
        let custom = find("custom 10 x 1.5 x 60").unwrap();
        assert_eq!(custom.custom, Some(CustomProfile::V(60.0)));
        let buttress = find("Custom S20x4").unwrap();
        assert_eq!(buttress.custom, Some(CustomProfile::MetricButtress));
        assert_eq!(find("M8").unwrap().custom, None);
    }

    /// A groove's geometry through the record is the kernel's, number for number; its pitch comes
    /// with it, and an external thread's groove reaches 0.05 P past its crest, which ISO 68-1's
    /// crest flat allows ((P/8) / (4 tan 30 degrees) is 0.054 P).
    #[test]
    fn a_grooves_geometry_is_the_kernels() {
        let kernel = catalogue::find("M10")
            .unwrap()
            .groove(types::Side::External)
            .unwrap();
        let g = groove("M10", ThreadSide::External).unwrap();
        assert_eq!(g.pitch, 1.5);
        assert_eq!(convert::groove(&g), kernel);
        for r in [4.0, 4.5, 5.0, 5.5] {
            assert_eq!(groove_width(&g, r), kernel.width(r));
            assert_eq!(groove_extents(&g, r), kernel.extents(r));
            assert_eq!(groove_section(&g, r), kernel.section(r));
        }
        assert_eq!(groove_major_r(&g), kernel.major_r());
        assert_eq!(groove_start_major(&g), kernel.start_major());
        assert_eq!(groove_reach(&g), kernel.reach());
        let moved = convert::record_groove(&kernel.at_major(11.0));
        assert_eq!(groove_at_major(&g, 11.0), moved);
        assert!(
            (groove_reach(&g) - 0.05 * 1.5).abs() < 1e-12,
            "{}",
            groove_reach(&g)
        );
    }
}
