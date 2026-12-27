//! The catalogue: one door to every thread of the thread module, without knowing which family module it lives in.
//!
//! The database's `catalogue/threads.csv` lists 2,176 threads in 4 [`Group`]s and 29 [`Item`]s (`build_all.CHECKLIST`
//! names them, `build_catalogue.py` writes the file). Together with [`Item::CameraFilter`] (28 ISO 1948 / JIS B 7111
//! screw-in filter threads in [`Group::Speciality`]), the catalogue lists 2,204 threads in 4 groups and 30 standard
//! [`Item`]s. This module gives the same view through the families' public
//! APIs: list the items, list the threads of one ([`Item::threads`]), find a thread by its designation ([`find`]) or
//! by its numbers ([`Item::find`]), and for a [`Thread`] get its dimensions, its form, its tolerance classes with
//! their limits, its tap drills and how well founded it is, the same way for every family.
//!
//! After the database's items comes one of the library's own, [`Item::Custom`], alone in the last group
//! [`Group::Custom`]: a thread off the standards' lists, a standard's profile at the diameter and pitch its
//! designation gives (`Custom 10x1.5x60`, `Custom Tr20x2.5`; [`custom`]). It lists no threads; [`read`] reads
//! them, and they have the same view as any other thread (no classes, one tap drill: [`Standing::UserDefined`]).
//!
//! ```
//! # mod solidcore { pub use solidcore_kernel::SolidError; pub use solidcore_threads::threads; } // the facade's paths
//! use solidcore::threads::catalogue::{self, Item, Unit};
//! use solidcore::threads::ThreadFailure;
//! use solidcore::SolidError;
//!
//! let t = catalogue::find("M8x1.25")?; // any spelling the family accepts; the catalogue writes M8
//! assert_eq!(t.item(), Item::IsoMetricCoarse);
//! assert_eq!(t.dimensions()?.pitch, 1.25);
//! let class = t.classes().into_iter().find(|c| c.name() == "6g");
//! let class = class.ok_or_else(|| SolidError::new("example", ThreadFailure::NotFound { what: "class" }))?;
//! assert_eq!(t.limits(class)?.limits.major_max, Some(7.972));
//! assert_eq!(t.tap_drill()?.first().map(|d| d.diameter_mm), Some(6.8));
//!
//! let u = catalogue::find("1/4-20 UNC")?;
//! assert_eq!(u.unit(), Unit::Inch);
//! assert_eq!(u.dimensions()?.tpi, Some(20.0));
//! # Ok::<(), solidcore::SolidError>(())
//! ```
//!
//! # What the catalogue holds
//!
//! Exactly the threads of `catalogue/threads.csv`, in its order: item by item in the order of [`Item::ALL`], each
//! item's threads by major diameter and then from the coarsest pitch (`build_catalogue.py`: `sorted(..., key=lambda
//! x: (float(x["major_diameter_mm"]), -float(x["pitch_mm"])))`). A family may know more threads than the catalogue
//! lists: the dairy sanitary Acme threads, the NH hose threads, the pipe threads Rc, Rp, NPSC, NPSF and NPSI, the
//! buttress threads off the preferred series, and two knuckle sizes the database rejected for a misprinted chart
//! (the knuckle family's `HELD_OUT_OF_THE_CATALOGUE`). [`all`] and [`Item::threads`] do not list them and
//! `Thread::try_from` refuses them; [`read`] reads those that stand in a catalogue item (Rc and Rp, in
//! `BSPT (R, Rp, Rc)`; an inch buttress size off the preferred series), and the family's own API has the others.
//!
//! # Reading a designation
//!
//! [`read`] (and [`find`], which gives its thread alone) reads a designation in three steps; the first that gives a
//! thread is the answer:
//!
//! 1. the catalogue's own spelling, or any spelling a family's reader takes, of a thread the catalogue lists;
//! 2. the pipe threads in any case and spacing (`RP3/4`, `G1/2A` with its class `A`, `BSPP 1/4`, `1/2-14npt`),
//!    the internal pipe threads Rc and Rp among them, and an inch buttress size the handbook's rules give off its
//!    preferred series (`3/4-20 BUTT`);
//! 3. the spellings CAD programs' thread and hole tools write, of a catalogue thread or of a size off the
//!    catalogue's lists that its family's rule works out ([`Special`]): ISO metric `M<d>x<p>` with any diameter and
//!    pitch (`M7x0.9`) and the multi-start `M<d>xPh<lead>P<p>` of ISO 965-1, MJ alike, with a class after a hyphen
//!    (`M8x1-6g`); unified `<size>-<tpi> UNC`, `UNF`, `UNEF`, `UN` or `UNS` with any threads per inch and a class
//!    `-1A` to `-3B` (a size and pitch of a series is that series' thread, `0.25-32 UNEF-3B` is `1/4-32 UNEF`, and
//!    one no series has is a special thread: `1/4-21 UNC` reads as `1/4-21 UNS`); trapezoidal `Tr<d>x<p>`, the
//!    multi-start `Tr<d>x<lead>(P<p>)` of ISO 2903 and `Tr<d>` with the preferred pitch of ISO 2902's plan, the
//!    metric buttress thread `S<d>x<p>` alike; Acme and Stub Acme `<size>-<tpi> ACME` with a class (`-2G`); the
//!    inch buttress thread `<size>-<tpi> BUTT` with any threads per inch; and a custom thread in millimetres,
//!    `Custom <d>x<P>x<angle>` for a V and `Custom <symbol><d>x<P>` for another profile
//!    ([`custom::Thread::from_designation`]: `Custom 10x1.5x60`, `custom tr 20 x 2.5`), a text that starts with the
//!    word `Custom` being read as one or refused with the reason.
//!
//! Any designation may end in `LH`, a left-hand thread (`M8x1-LH`, `Tr 40x7LH`, `1/4-20 UNC-2A-LH`). What a
//! designation says besides its size is in the [`Reading`]: its starts, its hand and its class. ISO 965-1 writes a
//! class after a dash, which typeset text gives as an en dash (`M20 × 2 – 5H`): [`read`] reads it as the hyphen.
//!
//! [`read_as_written`] reads a designation as its standard writes it: [`read`]'s reading, refused ([`Misread`])
//! where the text writes what the standards do not: an ISO metric size followed by an end shaped as a class that
//! is no class of ISO 965-1 (`M8-5g`), a class written the same for both diameters (`M8-6g6g`), and a unified
//! callout whose symbol names another series than its size and pitch stand in (`1/4-20 UNF`).
//!
//! # Grooves and drills
//!
//! [`Thread::groove`] gives the basic groove of a side, the polygon a screw sweep cuts (the knuckle thread's round
//! form is refused: it is no polygon); [`Thread::default_tap_drill`] the one drill to make a tapped hole with (a
//! custom thread's is its internal thread's basic minor diameter), [`Thread::default_drill`] the same with the table
//! it comes from, and [`Thread::tap_drill_range`] the drills a tapped hole accepts by the standards' minor
//! diameters. [`Thread::span`] gives the radii a thread spans on a side from its basic dimensions.
//!
//! A modelled thread is cut with [`Thread::modelled_groove`] after its face is set to its crest diameter,
//! [`Thread::modelled_crest_diameter`]: with no class the basic groove and its crest, in a tolerance class the
//! thread at the middle of the class's limits of size, with the same flanks. A [`Groove`] gives its own width and
//! extents at a radius, the same groove at another major diameter along its taper, the major diameter a taper
//! thread starts at, how far a cutting section reaches past the face into air ([`Groove::reach`]) and the section a
//! screw sweep carries to cut it ([`Groove::section`]).
//!
//! # A series' facts, its sizes and the size a face takes
//!
//! An [`Item`] says which family of series it stands in ([`Item::series_family`]: a thread of one series of a
//! family takes a size of another), on which sides it makes threads ([`Item::sides`]), the unit of its standard
//! ([`Item::unit`]), whether [`read`] reads sizes of it off its lists ([`Item::off_list_sizes`]) and which standard
//! gives its chamfered tip ([`Item::tip`]). It gives its sizes as a side takes them ([`Item::threads_on`]: ISO
//! 7-1's R on a shaft, Rc and Rp in a hole), its sizes by their numbers ([`Item::size_of`], [`Item::sizes_at`],
//! [`Item::largest_major`], [`Item::write_size`]) and the size a cylinder takes ([`Item::fit`]); [`Thread::fits`]
//! says whether a face takes a thread.
//!
//! # Dimensions and the catalogue's numbers
//!
//! [`Thread::dimensions`] gives the standard's basic dimensions, from the family's public `basic()`, in the unit of
//! the standard; [`Thread::dimensions_mm`] gives the same numbers times 25.4 for an inch standard, unrounded. The
//! catalogue's columns are the database's own arithmetic: each diameter rounded to four places and, for many rows,
//! computed from a pitch the collection stored to four, five or six places (`build_all.py` reads `pitch_mm` of
//! `threads-master.json`). So the two agree to the rounding, not to the last bit; the catalogue test
//! (`threads/tests/catalogue.rs`) pins the largest difference of every column and says where it comes from. The
//! test-only module `oracle` reproduces the catalogue's cells exactly, with the stored pitches.
//!
//! # Limits
//!
//! [`Thread::classes`] gives the classes the library has limits for, each with its side; [`Thread::limits`] gives
//! them as the shared [`Limits`], in the unit of the standard and in millimetres as the limits files write them, with
//! the [`Provenance`] where the family gives one. A family's limits carry more (allowances, tolerances, the cells
//! kept as printed): [`Thread::family_thread`] gives the family's own thread for those. A custom thread has no
//! class: no standard gives one at a size no standard lists.
//!
//! The taper pipe threads R, NPT and NPTF have no limits of size: a taper thread is toleranced by where its gauge
//! comes to rest. Their classes are listed, [`Thread::limits`] refuses them, and [`Thread::taper`] gives the
//! family's [`pipe::Taper`] instead.

use core::fmt;
use solidcore_kernel::sort::SliceSort as _;

use crate::error::threads::ThreadFailure;
use crate::math::det;
use crate::threads::num::{inch_decimal_label, inch_fraction_label, parse_fraction};
use crate::threads::types::{checked_in_range, Limits, Provenance, Side};
use crate::threads::{
    acme, buttress, camera_filter, custom, hose, knuckle, metric, pg, pipe, square, sti,
    tap_drills, trapezoidal, unified, unj, whitworth,
};
use crate::SolidError;

#[cfg(test)]
pub(crate) mod oracle;

/// The operation a failure of this module names.
const OP: &str = "threads::catalogue";

// ---------------------------------------------------------------------------------------------------------------
// The forms: flank angles and tapers
// ---------------------------------------------------------------------------------------------------------------

/// The included angle of the 60 degree threads, degrees: ISO metric, MJ, unified, UNJ, STI, the American pipe
/// threads and the hose coupling threads. Stated by `build_core.py` (its docstring: "ISO metric M (ISO 68-1, ISO 724)
/// and Unified UN (ASME B1.1), 60 degrees" and "NPT (ASME B1.20.1), 60 degrees"), `build_all.py` (`controlled_root`:
/// "UNJ and MJ: the 60 degree thread with a controlled root radius"; `thread_inserts`: "an ordinary 60 degree
/// thread"), `h28_pipe.py` (the hose coupling threads: "60 degree thread, basic height h = 0.649519 p") and the
/// handbook H28 (1957) part II, section VII par. 1 (text line 790: "The angle between the sides of the thread is 60
/// degrees when measured in an axial plane", for the American pipe threads of section VII) and section VIII par. 2
/// (text line 1861, the dryseal threads).
pub const SIXTY_DEGREE_INCLUDED_ANGLE: f64 = 60.0;

/// The included angle of the Whitworth form, degrees: BSW, BSF and the pipe threads G and R (`build_core.py`, its
/// docstring: "Whitworth BSW, BSF (BS 84) and pipe G, R (ISO 228-1, ISO 7-1), 55 degrees").
pub const WHITWORTH_INCLUDED_ANGLE: f64 = 55.0;

/// The included angle of the British Association thread BA, degrees (`build_core.py`, its docstring: "British
/// Association BA (BS 93), 47.5 degrees"; `h28_whitworth.py`, its docstring: "a 47 1/2 degree form of height 0.6 p
/// rounded by 2/11 p at crest and root").
pub const BA_INCLUDED_ANGLE: f64 = 47.5;

/// The radius at crest and root of the BA thread, as a fraction of the pitch: 2/11 (`h28_whitworth.py`, its
/// docstring: "rounded by 2/11 p at crest and root"). (numerator, denominator)
pub const BA_RADIUS: (u8, u8) = (2, 11);

/// The included angle of the Acme and Stub Acme threads, degrees (`build_core.py`, its docstring: "ACME general
/// purpose (ASME B1.5), 29 degrees"; `h28_power.py`: "29 degree included angle; height 0.5 p (Stub Acme 0.3 p)").
pub const ACME_INCLUDED_ANGLE: f64 = 29.0;

/// The taper of the taper pipe threads on the diameter: 1 in 16. ISO 7-1 (R): `pipe::iso::TAPER_DENOMINATOR`;
/// NPT and NPTF: 3/4 in per foot (`pipe::american::TAPER_BASIC_IN_PER_FT`), which is 1/16 on the diameter.
pub fn pipe_taper() -> f64 {
    1.0 / (pipe::iso::TAPER_DENOMINATOR as f64)
}

/// The kind of profile a thread has, for drawing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Profile {
    /// A symmetric V with flat (truncated) crests and roots: ISO metric, unified, STI, the American pipe and hose
    /// threads; MJ and UNJ with the rounded root [`Dimensions::root_radius`] gives.
    V,
    /// A symmetric V rounded at crest and root: Whitworth BSW and BSF, the pipe threads G and R, BA and Pg.
    RoundedV,
    /// A trapezoid, flat at crest and root: Acme, Stub Acme and the metric trapezoidal thread Tr.
    Trapezoidal,
    /// Two unequal flanks: the inch and the metric buttress threads.
    Buttress,
    /// Arcs at crest and root joined by short flanks: the knuckle thread Rd.
    Round,
    /// The square thread.
    Square,
}

impl Profile {
    /// `V`, `rounded V`, `trapezoidal`, `buttress`, `round`, `square`.
    pub const fn name(self) -> &'static str {
        match self {
            Profile::V => "V",
            Profile::RoundedV => "rounded V",
            Profile::Trapezoidal => "trapezoidal",
            Profile::Buttress => "buttress",
            Profile::Round => "round",
            Profile::Square => "square",
        }
    }
}

impl fmt::Display for Profile {
    /// The name ([`Profile::name`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a CAD program needs to draw a thread's profile: its kind, its flank angles and, for a taper thread, its
/// taper. The dimensions are in [`Thread::dimensions`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    /// The kind of profile.
    pub profile: Profile,
    /// The angles of the two flanks, degrees, each from the normal to the axis: for a buttress thread the pressure
    /// flank first, for a symmetric thread half the included angle each. `None` where neither the thread module nor
    /// the database states an angle (the square thread: `raw/power_other.json` gives `included_angle_deg` null).
    pub flanks: Option<(f64, f64)>,
    /// The taper on the diameter (1/16 for R, NPT and NPTF), `None` for a parallel thread.
    pub taper: Option<f64>,
}

impl Form {
    /// The included angle between the flanks, degrees: the sum of the two flank angles.
    pub fn included_angle(&self) -> Option<f64> {
        self.flanks.map(|(a, b)| a + b)
    }

    const fn symmetric(profile: Profile, included: f64) -> Form {
        Form {
            profile,
            flanks: Some((included / 2.0, included / 2.0)),
            taper: None,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Groups, items and families
// ---------------------------------------------------------------------------------------------------------------

/// The catalogue's four groups (`build_all.CHECKLIST`), and the library's own fifth, of the custom threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// `1. Metric and unified fastener threads`.
    Fastener,
    /// `2. Pipe and sealing threads`.
    Pipe,
    /// `3. Power transmission and motion threads`.
    Power,
    /// `4. Speciality and legacy threads`.
    Speciality,
    /// `5. Custom threads`: the library's own group, of [`Item::Custom`] alone (the database has none).
    Custom,
}

impl Group {
    /// Every group, in the catalogue's order, [`Group::Custom`] last.
    pub const ALL: [Group; 5] = [
        Group::Fastener,
        Group::Pipe,
        Group::Power,
        Group::Speciality,
        Group::Custom,
    ];

    /// The catalogue's text for the group (`build_all.CHECKLIST`; the custom threads' group the library's own,
    /// numbered after the database's).
    pub const fn name(self) -> &'static str {
        match self {
            Group::Fastener => "1. Metric and unified fastener threads",
            Group::Pipe => "2. Pipe and sealing threads",
            Group::Power => "3. Power transmission and motion threads",
            Group::Speciality => "4. Speciality and legacy threads",
            Group::Custom => "5. Custom threads",
        }
    }

    /// The group of a name, as [`Group::name`] writes it (case and surrounding spaces are ignored).
    pub fn from_name(name: &str) -> Option<Group> {
        Group::ALL
            .into_iter()
            .find(|g| g.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The group's items, in the catalogue's order.
    pub fn items(self) -> Vec<Item> {
        Item::ALL
            .into_iter()
            .filter(|i| i.group() == self)
            .collect()
    }
}

impl fmt::Display for Group {
    /// The name ([`Group::name`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The catalogue's 29 items (`build_all.CHECKLIST`), in its order, and the library's own last, [`Item::Custom`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item {
    /// `ISO metric coarse (M)`.
    IsoMetricCoarse,
    /// `ISO metric fine (M)`.
    IsoMetricFine,
    /// `MJ`.
    Mj,
    /// `UNC`.
    Unc,
    /// `UNF`.
    Unf,
    /// `UNEF`.
    Unef,
    /// `UN constant pitch`.
    UnConstantPitch,
    /// `UNS special sizes`.
    Uns,
    /// `UNJ`.
    Unj,
    /// `NPT`.
    Npt,
    /// `NPTF`.
    Nptf,
    /// `NPSM`.
    Npsm,
    /// `NPSL`.
    Npsl,
    /// `NPSH`.
    Npsh,
    /// `BSPP (G)`.
    BsppG,
    /// `BSPT (R, Rp, Rc)`: the catalogue lists the R thread of each size.
    BsptR,
    /// `Pg`.
    Pg,
    /// `Acme`.
    Acme,
    /// `Stub Acme`.
    StubAcme,
    /// `Trapezoidal (Tr)`.
    Trapezoidal,
    /// `Square`.
    Square,
    /// `Buttress, metric (DIN 513)`.
    ButtressMetric,
    /// `Buttress, inch (ANSI B1.9)`.
    ButtressInch,
    /// `Whitworth BSW`.
    WhitworthBsw,
    /// `Whitworth BSF`.
    WhitworthBsf,
    /// `BA`.
    Ba,
    /// `Knuckle (Rd, DIN 405)`.
    Knuckle,
    /// `STI, inch`.
    StiInch,
    /// `STI, metric`.
    StiMetric,
    /// `Camera filter (ISO 1948)`: screw-in photographic lens filter threads (ISO 1948 / JIS B 7111).
    CameraFilter,
    /// `Custom`: the library's own item, in its own group [`Group::Custom`]: a thread off the standards' lists,
    /// `Custom <d>x<P>x<angle>` for a V and `Custom <symbol><d>x<P>` for another profile ([`custom`]). It lists no
    /// threads ([`Item::threads`] is empty); [`read`] gives them.
    Custom,
}

impl Item {
    /// Every item, in the catalogue's order, [`Item::Custom`] last.
    pub const ALL: [Item; 31] = [
        Item::IsoMetricCoarse,
        Item::IsoMetricFine,
        Item::Mj,
        Item::Unc,
        Item::Unf,
        Item::Unef,
        Item::UnConstantPitch,
        Item::Uns,
        Item::Unj,
        Item::Npt,
        Item::Nptf,
        Item::Npsm,
        Item::Npsl,
        Item::Npsh,
        Item::BsppG,
        Item::BsptR,
        Item::Pg,
        Item::Acme,
        Item::StubAcme,
        Item::Trapezoidal,
        Item::Square,
        Item::ButtressMetric,
        Item::ButtressInch,
        Item::WhitworthBsw,
        Item::WhitworthBsf,
        Item::Ba,
        Item::Knuckle,
        Item::StiInch,
        Item::StiMetric,
        Item::CameraFilter,
        Item::Custom,
    ];

    /// The catalogue's text for the item (`build_all.CHECKLIST`; the column `item`), and `Custom` for the custom
    /// threads.
    pub const fn name(self) -> &'static str {
        match self {
            Item::IsoMetricCoarse => "ISO metric coarse (M)",
            Item::IsoMetricFine => "ISO metric fine (M)",
            Item::Mj => "MJ",
            Item::Unc => "UNC",
            Item::Unf => "UNF",
            Item::Unef => "UNEF",
            Item::UnConstantPitch => "UN constant pitch",
            Item::Uns => "UNS special sizes",
            Item::Unj => "UNJ",
            Item::Npt => "NPT",
            Item::Nptf => "NPTF",
            Item::Npsm => "NPSM",
            Item::Npsl => "NPSL",
            Item::Npsh => "NPSH",
            Item::BsppG => "BSPP (G)",
            Item::BsptR => "BSPT (R, Rp, Rc)",
            Item::Pg => "Pg",
            Item::Acme => "Acme",
            Item::StubAcme => "Stub Acme",
            Item::Trapezoidal => "Trapezoidal (Tr)",
            Item::Square => "Square",
            Item::ButtressMetric => "Buttress, metric (DIN 513)",
            Item::ButtressInch => "Buttress, inch (ANSI B1.9)",
            Item::WhitworthBsw => "Whitworth BSW",
            Item::WhitworthBsf => "Whitworth BSF",
            Item::Ba => "BA",
            Item::Knuckle => "Knuckle (Rd, DIN 405)",
            Item::StiInch => "STI, inch",
            Item::StiMetric => "STI, metric",
            Item::CameraFilter => "Camera filter (ISO 1948)",
            Item::Custom => "Custom",
        }
    }

    /// The item of a name, as [`Item::name`] writes it (case and surrounding spaces are ignored).
    pub fn from_name(name: &str) -> Option<Item> {
        Item::ALL
            .into_iter()
            .find(|i| i.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The group the item stands in.
    pub const fn group(self) -> Group {
        match self {
            Item::IsoMetricCoarse
            | Item::IsoMetricFine
            | Item::Mj
            | Item::Unc
            | Item::Unf
            | Item::Unef
            | Item::UnConstantPitch
            | Item::Uns
            | Item::Unj => Group::Fastener,
            Item::Npt
            | Item::Nptf
            | Item::Npsm
            | Item::Npsl
            | Item::Npsh
            | Item::BsppG
            | Item::BsptR
            | Item::Pg => Group::Pipe,
            Item::Acme
            | Item::StubAcme
            | Item::Trapezoidal
            | Item::Square
            | Item::ButtressMetric
            | Item::ButtressInch => Group::Power,
            Item::WhitworthBsw
            | Item::WhitworthBsf
            | Item::Ba
            | Item::Knuckle
            | Item::StiInch
            | Item::StiMetric
            | Item::CameraFilter => Group::Speciality,
            Item::Custom => Group::Custom,
        }
    }

    /// The family module whose threads the item holds.
    pub const fn family(self) -> Family {
        match self {
            Item::IsoMetricCoarse | Item::IsoMetricFine | Item::Mj => Family::Metric,
            Item::Unc | Item::Unf | Item::Unef | Item::UnConstantPitch | Item::Uns => {
                Family::Unified
            }
            Item::Unj => Family::Unj,
            Item::Npt | Item::Nptf | Item::Npsm | Item::Npsl | Item::BsppG | Item::BsptR => {
                Family::Pipe
            }
            Item::Npsh => Family::Hose,
            Item::Pg => Family::Pg,
            Item::Acme | Item::StubAcme => Family::Acme,
            Item::Trapezoidal => Family::Trapezoidal,
            Item::Square => Family::Square,
            Item::ButtressMetric | Item::ButtressInch => Family::Buttress,
            Item::WhitworthBsw | Item::WhitworthBsf | Item::Ba => Family::Whitworth,
            Item::Knuckle => Family::Knuckle,
            Item::StiInch | Item::StiMetric => Family::Sti,
            Item::CameraFilter => Family::CameraFilter,
            Item::Custom => Family::Custom,
        }
    }

    /// The form of the item's threads (see [`Form`] and the constants of this module for the source of each
    /// angle). A custom thread's form is its profile's ([`Thread::form`]); [`Item::Custom`]'s is a symmetric V of
    /// 60 degrees, that of a custom V written with the angle 60 (`Custom 10x1.5x60`).
    pub fn form(self) -> Form {
        match self {
            Item::IsoMetricCoarse
            | Item::IsoMetricFine
            | Item::Mj
            | Item::Unc
            | Item::Unf
            | Item::Unef
            | Item::UnConstantPitch
            | Item::Uns
            | Item::Unj
            | Item::Npsm
            | Item::Npsl
            | Item::Npsh
            | Item::StiInch
            | Item::StiMetric
            | Item::CameraFilter
            | Item::Custom => Form::symmetric(Profile::V, SIXTY_DEGREE_INCLUDED_ANGLE),
            Item::Npt | Item::Nptf => Form {
                taper: Some(pipe_taper()),
                ..Form::symmetric(Profile::V, SIXTY_DEGREE_INCLUDED_ANGLE)
            },
            Item::BsppG | Item::WhitworthBsw | Item::WhitworthBsf => {
                Form::symmetric(Profile::RoundedV, WHITWORTH_INCLUDED_ANGLE)
            }
            Item::BsptR => Form {
                taper: Some(pipe_taper()),
                ..Form::symmetric(Profile::RoundedV, WHITWORTH_INCLUDED_ANGLE)
            },
            Item::Ba => Form::symmetric(Profile::RoundedV, BA_INCLUDED_ANGLE),
            Item::Pg => Form::symmetric(Profile::RoundedV, pg::INCLUDED_ANGLE_DEGREES),
            Item::Acme | Item::StubAcme => {
                Form::symmetric(Profile::Trapezoidal, ACME_INCLUDED_ANGLE)
            }
            Item::Trapezoidal => {
                Form::symmetric(Profile::Trapezoidal, trapezoidal::FLANK_ANGLE_DEGREES)
            }
            Item::Square => Form {
                profile: Profile::Square,
                flanks: None,
                taper: None,
            },
            Item::ButtressInch => Form {
                profile: Profile::Buttress,
                flanks: Some((
                    buttress::PRESSURE_FLANK_DEGREES,
                    buttress::CLEARANCE_FLANK_DEGREES,
                )),
                taper: None,
            },
            Item::ButtressMetric => Form {
                profile: Profile::Buttress,
                flanks: Some(buttress::METRIC_FLANK_DEGREES),
                taper: None,
            },
            Item::Knuckle => Form::symmetric(Profile::Round, knuckle::INCLUDED_ANGLE_DEGREES),
        }
    }

    /// The item's threads as their families hold them, in the families' order (not yet the catalogue's).
    fn family_threads(self) -> Vec<FamilyThread> {
        fn of<T: Copy>(threads: Vec<T>, f: fn(T) -> FamilyThread) -> Vec<FamilyThread> {
            threads.into_iter().map(f).collect()
        }
        let unified = |series: &[unified::Series]| -> Vec<FamilyThread> {
            series
                .iter()
                .flat_map(|s| s.threads())
                .map(FamilyThread::Unified)
                .collect()
        };
        match self {
            Item::IsoMetricCoarse => of(metric::Series::Coarse.threads(), FamilyThread::Metric),
            Item::IsoMetricFine => of(metric::Series::Fine.threads(), FamilyThread::Metric),
            Item::Mj => [metric::Series::MjFastener, metric::Series::MjScrew]
                .into_iter()
                .flat_map(metric::Series::threads)
                .map(FamilyThread::Metric)
                .collect(),
            Item::Unc => unified(&[unified::Series::Unc]),
            Item::Unf => unified(&[unified::Series::Unf]),
            Item::Unef => unified(&[unified::Series::Unef]),
            Item::UnConstantPitch => unified(&[
                unified::Series::Un4,
                unified::Series::Un6,
                unified::Series::Un8,
                unified::Series::Un12,
                unified::Series::Un16,
                unified::Series::Un20,
                unified::Series::Un28,
                unified::Series::Un32,
            ]),
            Item::Uns => unified(&[unified::Series::Uns]),
            Item::Unj => unj::all_threads()
                .into_iter()
                .map(FamilyThread::Unj)
                .collect(),
            Item::Npt => of(pipe::Series::Npt.threads(), FamilyThread::Pipe),
            Item::Nptf => of(pipe::Series::Nptf.threads(), FamilyThread::Pipe),
            Item::Npsm => of(pipe::Series::Npsm.threads(), FamilyThread::Pipe),
            Item::Npsl => of(pipe::Series::Npsl.threads(), FamilyThread::Pipe),
            Item::Npsh => of(hose::Series::Npsh.threads(), FamilyThread::Hose),
            Item::BsppG => of(pipe::Series::G.threads(), FamilyThread::Pipe),
            Item::BsptR => of(pipe::Series::R.threads(), FamilyThread::Pipe),
            Item::Pg => of(pg::Series::Pg.threads(), FamilyThread::Pg),
            Item::Acme => of(acme::Series::GeneralPurpose.threads(), FamilyThread::Acme),
            Item::StubAcme => of(acme::Series::Stub.threads(), FamilyThread::Acme),
            Item::Trapezoidal => of(trapezoidal::Series::Tr.threads(), FamilyThread::Trapezoidal),
            Item::Square => of(square::Series::Square.threads(), FamilyThread::Square),
            Item::ButtressMetric => of(buttress::Series::Metric.threads(), FamilyThread::Buttress),
            Item::ButtressInch => of(buttress::Series::Inch.threads(), FamilyThread::Buttress),
            Item::WhitworthBsw => of(whitworth::Series::Bsw.threads(), FamilyThread::Whitworth),
            Item::WhitworthBsf => of(whitworth::Series::Bsf.threads(), FamilyThread::Whitworth),
            Item::Ba => of(whitworth::Series::Ba.threads(), FamilyThread::Whitworth),
            // The two sizes the database rejected (grade X, `catalogue/rejected.csv`) are not in its catalogue.
            Item::Knuckle => knuckle::all_threads()
                .into_iter()
                .filter(|&t| knuckle::in_catalogue(t))
                .map(FamilyThread::Knuckle)
                .collect(),
            Item::StiInch => [
                sti::Series::InchCoarse,
                sti::Series::InchFine,
                sti::Series::InchOther,
            ]
            .into_iter()
            .flat_map(sti::Series::threads)
            .map(FamilyThread::Sti)
            .collect(),
            Item::StiMetric => [sti::Series::MetricCoarse, sti::Series::MetricFine]
                .into_iter()
                .flat_map(sti::Series::threads)
                .map(FamilyThread::Sti)
                .collect(),
            Item::CameraFilter => of(camera_filter::all_threads(), FamilyThread::CameraFilter),
            // A custom thread is any size its designation gives: the item lists none.
            Item::Custom => Vec::new(),
        }
    }

    /// The item's threads in the catalogue's order: by major diameter and then from the coarsest pitch, both in
    /// millimetres ([`Thread::dimensions_mm`]), as `build_catalogue.py` sorts each item.
    pub fn threads(self) -> Vec<Thread> {
        let mut out: Vec<(Thread, (f64, f64))> = self
            .family_threads()
            .into_iter()
            .map(|family| {
                let t = Thread { family, item: self };
                let key = t
                    .dimensions_mm()
                    .map_or((f64::INFINITY, 0.0), |d| (d.major, d.pitch));
                (t, key)
            })
            .collect();
        out.sort_by_erased(|a, b| a.1 .0.total_cmp(&b.1 .0).then(b.1 .1.total_cmp(&a.1 .1)));
        out.into_iter().map(|(t, _)| t).collect()
    }

    /// Whether the item's standard counts threads per inch (then [`Item::find`] takes [`Pitch::Tpi`]).
    pub fn counts_tpi(self) -> bool {
        self.family_threads()
            .first()
            .is_some_and(|&family| Thread { family, item: self }.tpi().is_some())
    }

    /// The thread of the item with this basic major diameter and pitch, both in the unit of the item's standard
    /// ([`Thread::unit`]), as [`Thread::dimensions`] gives them: the major diameter and the pitch (or the threads
    /// per inch) must each agree within [`FIND_TOLERANCE`] of that unit. For a pipe thread the major diameter is
    /// the pipe's (NPT, NPTF) or the thread's (G, R) as [`Dimensions::major`] says; [`find`] by designation takes
    /// the nominal size. `NotFinite`, `OutOfRange` (beyond 0 to 100 000 for either number) or `NotFound`
    /// otherwise.
    pub fn find(self, major: f64, pitch: Pitch) -> crate::Result<Thread> {
        let d = checked_in_range("major diameter", major, 0.0, 100_000.0)?;
        let (value, by_tpi) = match pitch {
            Pitch::Length(p) => (checked_in_range("pitch", p, 0.0, 100_000.0)?, false),
            Pitch::Tpi(n) => (
                checked_in_range("threads per inch", n, 0.0, 100_000.0)?,
                true,
            ),
        };
        let near = |a: f64, b: f64| (a - b).abs() <= FIND_TOLERANCE;
        for t in self.threads() {
            let Ok(dims) = t.dimensions() else { continue };
            let step = if by_tpi { dims.tpi } else { Some(dims.pitch) };
            if near(dims.major, d) && step.is_some_and(|s| near(s, value)) {
                return Ok(t);
            }
        }
        Err(SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "catalogue thread of that item, major diameter and pitch",
            },
        ))
    }
}

impl fmt::Display for Item {
    /// The name ([`Item::name`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// How near [`Item::find`]'s numbers must be to a thread's, in the unit of the standard: a millionth (an inch
/// standard's sizes are whole ten-thousandths, a metric one's whole hundredths or thousandths of a millimetre).
pub const FIND_TOLERANCE: f64 = 1e-6;

/// The pitch [`Item::find`] looks for: a length in the unit of the standard, or threads per inch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pitch {
    /// The pitch, in the unit of the standard (inches for an inch standard).
    Length(f64),
    /// Threads per inch.
    Tpi(f64),
}

// ---------------------------------------------------------------------------------------------------------------
// A series' facts, its sizes and the size a face takes
// ---------------------------------------------------------------------------------------------------------------

/// How near two sizes' numbers must be to be the same, millimetres: a nanometre, far below the smallest step of any
/// standard's sizes (a ten-thousandth of an inch is 2540 nanometres) and far above the rounding of their numbers in
/// millimetres ([`Item::size_of`], [`Item::sizes_at`], [`Item::fit`]).
pub const SAME_SIZE_MM: f64 = 1e-9;

/// How near a hole's diameter must be to a size's basic major diameter for the hole to be drawn at the size's
/// nominal, millimetres: a micrometre ([`FitRule::Nominal`]).
pub const DRAWN_AT_MM: f64 = 1e-6;

/// A family of series whose threads take each other's sizes ([`Item::series_family`]): one standard's sizes of one
/// profile, sorted into series by their pitches. A thread of one series of the family takes a size of another (a
/// thread of the series UNC takes `1/4-28 UNF`), and of no other series.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeriesFamily {
    /// The ISO metric screw threads of ISO 261: the coarse and the fine series ([`Item::IsoMetricCoarse`],
    /// [`Item::IsoMetricFine`]).
    IsoMetric,
    /// The unified inch screw threads of ASME B1.1 and handbook H28 part I: UNC, UNF, UNEF, the constant pitch
    /// series UN and the special series UNS.
    Unified,
}

impl SeriesFamily {
    /// The family's items, in the catalogue's order.
    pub fn items(self) -> Vec<Item> {
        Item::ALL
            .into_iter()
            .filter(|i| i.series_family() == Some(self))
            .collect()
    }

    /// The sizes the family's items list on a side whose basic major diameter lies beyond `largest_mm`, by major
    /// diameter: one at each diameter, of the coarsest pitch any item lists there that the side takes (on a tie the
    /// first of the catalogue's order).
    fn coarsest_beyond(self, largest_mm: f64, side: Side) -> Vec<Thread> {
        let mut found: Vec<(f64, f64, Thread)> = self
            .items()
            .into_iter()
            .filter(|&item| item != Item::CameraFilter)
            .flat_map(Item::threads)
            .filter_map(|t| {
                let d = t.dimensions_mm().ok()?;
                (d.major > largest_mm).then_some((d.major, d.pitch, t))
            })
            .collect();
        // By major diameter and then from the coarsest pitch; the sort keeps the catalogue's order on a tie.
        found.sort_by_erased(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)));
        let mut out: Vec<Thread> = Vec::new();
        let mut last: Option<f64> = None;
        for (major, _, t) in found {
            if last.is_some_and(|m| (major - m).abs() < SAME_SIZE_MM) {
                continue;
            }
            if let Some(made) = t.mates(side).into_iter().find(|m| m.takes_side(side)) {
                out.push(made);
                last = Some(major);
            }
        }
        out
    }
}

/// On which sides a series makes threads ([`Item::sides`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sides {
    /// Whether the series makes external threads (screws).
    pub external: bool,
    /// Whether the series makes internal threads (nuts, tapped holes).
    pub internal: bool,
}

/// The standard that gives a series' chamfered tip its depth ([`Item::tip`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tip {
    /// ISO 4753's chamfered end of a part with an external ISO metric thread, chamfered down to the thread's minor
    /// diameter: the root diameter d3 of ISO 724 that its basic dimensions give ([`Dimensions::root_external`]).
    Iso4753,
}

/// How [`Item::fit`] picks the size a hole takes. A shaft takes the size whose basic major diameter is nearest its
/// diameter, whatever the rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FitRule {
    /// The size whose basic major diameter the hole is drawn at (within [`DRAWN_AT_MM`]: a 12 mm hole is M12's),
    /// else the size whose tap drill is nearest the hole's diameter.
    Nominal,
    /// The size whose tap drill is nearest the hole's diameter alone (a 12 mm hole is M14's, which ISO 2306 drills
    /// at 12 mm), as designs saved before the nominal rule pick it.
    DrillOnly,
}

impl Item {
    /// The family of series the item stands in ([`SeriesFamily`]): ISO metric for the ISO metric coarse and fine
    /// series, Unified for UNC, UNF, UNEF, UN and UNS; `None` for every other item.
    pub const fn series_family(self) -> Option<SeriesFamily> {
        match self {
            Item::IsoMetricCoarse | Item::IsoMetricFine | Item::CameraFilter => {
                Some(SeriesFamily::IsoMetric)
            }
            Item::Unc | Item::Unf | Item::Unef | Item::UnConstantPitch | Item::Uns => {
                Some(SeriesFamily::Unified)
            }
            _ => None,
        }
    }

    /// The unit of the item's standard, that of each of its threads ([`Thread::unit`]): inches for the unified, UNJ,
    /// American pipe and hose, Acme, inch buttress, Whitworth BSW and BSF and STI inch threads, millimetres for the
    /// others; a custom thread's millimetres.
    pub const fn unit(self) -> Unit {
        match self {
            Item::Unc
            | Item::Unf
            | Item::Unef
            | Item::UnConstantPitch
            | Item::Uns
            | Item::Unj
            | Item::Npt
            | Item::Nptf
            | Item::Npsm
            | Item::Npsl
            | Item::Npsh
            | Item::Acme
            | Item::StubAcme
            | Item::ButtressInch
            | Item::WhitworthBsw
            | Item::WhitworthBsf
            | Item::StiInch => Unit::Inch,
            Item::IsoMetricCoarse
            | Item::IsoMetricFine
            | Item::Mj
            | Item::BsppG
            | Item::BsptR
            | Item::Pg
            | Item::Trapezoidal
            | Item::Square
            | Item::ButtressMetric
            | Item::Ba
            | Item::Knuckle
            | Item::StiMetric
            | Item::CameraFilter
            | Item::Custom => Unit::Millimetre,
        }
    }

    /// On which sides the item makes threads: each side some size of it is made on as that side takes it
    /// ([`Item::threads_on`], [`Thread::takes_side`]). ISO 7-1's `BSPT (R, Rp, Rc)` makes both, its R threads
    /// outside and the Rc and Rp threads of its sizes inside; the STI inch threads, tapped holes for helical coil
    /// inserts in classes 2B and 3B, only the inside. A custom thread has no class, so `Custom` makes both.
    pub fn sides(self) -> Sides {
        if self == Item::Custom {
            return Sides {
                external: true,
                internal: true,
            };
        }
        let mut sides = Sides {
            external: false,
            internal: false,
        };
        for family in self.family_threads() {
            let t = Thread { family, item: self };
            let made = |side: Side| t.mates(side).into_iter().any(|m| m.takes_side(side));
            sides.external = sides.external || made(Side::External);
            sides.internal = sides.internal || made(Side::Internal);
            if sides.external && sides.internal {
                break;
            }
        }
        sides
    }

    /// Whether [`read`] reads sizes of the item off its lists by its family's rule ([`Special`]): any ISO metric
    /// diameter and pitch (`M8.5x1`, which stands in the fine series: ISO 261's rule is one for both its series, so
    /// the coarse series has such sizes too), MJ, the special unified series UNS (`1/4-21 UNS`), trapezoidal
    /// (`Tr 25x5`), metric and inch buttress, Acme and Stub Acme sizes. [`Item::write_size`] spells them.
    pub const fn off_list_sizes(self) -> bool {
        matches!(
            self,
            Item::IsoMetricCoarse
                | Item::IsoMetricFine
                | Item::Mj
                | Item::Uns
                | Item::Trapezoidal
                | Item::ButtressMetric
                | Item::ButtressInch
                | Item::Acme
                | Item::StubAcme
        )
    }

    /// The standard that gives the item's chamfered tip its depth: ISO 4753 for the ISO metric coarse and fine
    /// series ([`Tip::Iso4753`]); `None` for every other item.
    pub const fn tip(self) -> Option<Tip> {
        match self {
            Item::IsoMetricCoarse | Item::IsoMetricFine | Item::CameraFilter => Some(Tip::Iso4753),
            _ => None,
        }
    }

    /// The item's threads as a side takes them, in the catalogue's order ([`Item::threads`]): each thread made on
    /// that side ([`Thread::takes_side`]), but for ISO 7-1's `BSPT (R, Rp, Rc)`, which lists the external R thread
    /// of each size: a hole takes the size's internal threads instead, the taper Rc and then the parallel Rp. Empty
    /// for `Custom`, which lists no sizes.
    pub fn threads_on(self, side: Side) -> Vec<Thread> {
        self.threads()
            .into_iter()
            .flat_map(|t| t.mates(side))
            .filter(|t| t.takes_side(side))
            .collect()
    }

    /// The designations of the item's threads as a side takes them ([`Item::threads_on`]): ISO 7-1's R threads on
    /// a shaft (`R 1/2`), the Rc and Rp threads of each size in a hole (`Rc 1/2`, `Rp 1/2`).
    pub fn designations_on(self, side: Side) -> Vec<String> {
        self.threads_on(side)
            .into_iter()
            .map(Thread::designation)
            .collect()
    }

    /// The thread the item lists with this basic major diameter and pitch, millimetres, each within
    /// [`SAME_SIZE_MM`] of the thread's ([`Thread::dimensions_mm`]), as the catalogue lists it: `M8` of the coarse
    /// series for 8 and 1.25. `None` where it lists none.
    pub fn size_of(self, major_mm: f64, pitch_mm: f64) -> Option<Thread> {
        let same = |a: f64, b: f64| (a - b).abs() < SAME_SIZE_MM;
        self.threads().into_iter().find(|t| {
            t.dimensions_mm()
                .is_ok_and(|d| same(d.major, major_mm) && same(d.pitch, pitch_mm))
        })
    }

    /// The threads the item lists at this basic major diameter, millimetres (within [`SAME_SIZE_MM`]), in the
    /// catalogue's order: from the coarsest pitch (`M8x1` and then `M8x0.75` of the fine series at 8).
    pub fn sizes_at(self, major_mm: f64) -> Vec<Thread> {
        self.threads()
            .into_iter()
            .filter(|t| {
                t.dimensions_mm()
                    .is_ok_and(|d| (d.major - major_mm).abs() < SAME_SIZE_MM)
            })
            .collect()
    }

    /// The largest basic major diameter of the threads the item lists, millimetres (68 for the ISO metric coarse
    /// series, ISO 261's largest coarse size); `None` for `Custom`, which lists none.
    pub fn largest_major(self) -> Option<f64> {
        self.threads()
            .into_iter()
            .filter_map(|t| t.dimensions_mm().ok())
            .map(|d| d.major)
            .reduce(f64::max)
    }

    /// A size of the item by its basic major diameter and pitch, millimetres: the designation of the thread the item
    /// lists with them ([`Item::size_of`]: `M8` of the coarse series for 8 and 1.25); else, for an item whose sizes
    /// [`read`] reads off its lists ([`Item::off_list_sizes`]), the spelling its family's rule reads, which [`read`]
    /// reads back as the same size: `M<d>x<P>` for ISO metric (`M8.5x1`, and `M8x1` of the coarse series for 8 and
    /// 1), `MJ<d>x<P>`, `Tr <d>x<P>` and `S<d>x<P>`, each number to six decimals without trailing zeros (`8.5`,
    /// `0.75`, `8.5001`: [`Special`] holds them in nanometres); an inch size and its threads per inch as its family
    /// writes them (`1/4-21 UNS`, `1 1/4-6 ACME`, `1-7 BUTT`).
    ///
    /// [`ThreadFailure::NotFound`] for an item whose sizes are its lists alone, for millimetre numbers that are no
    /// whole number of nanometres (within [`SAME_SIZE_MM`]: a seventh decimal, or a float such as 25.4 / 21, whose
    /// designation would not read back as written) and for inch numbers that are no whole number of ten-thousandths
    /// of an inch and hundredths of a thread per inch (within [`FIND_TOLERANCE`]); [`ThreadFailure::NotFinite`] or
    /// [`ThreadFailure::OutOfRange`] for a diameter not above zero or above the metric family's largest
    /// ([`metric::MAX_DIAMETER`]) and a pitch not above zero or above the diameter; and the family's rule's refusal
    /// of numbers that make no thread of the item (a pitch too coarse for the diameter, a trapezoidal pitch off ISO
    /// 2902's list), which [`read`] refuses alike.
    pub fn write_size(self, major_mm: f64, pitch_mm: f64) -> crate::Result<String> {
        if let Some(t) = self.size_of(major_mm, pitch_mm) {
            return Ok(t.designation());
        }
        if !self.off_list_sizes() {
            return Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "size of that item by those numbers (it has its listed sizes alone)",
                },
            ));
        }
        let d = checked_in_range("major diameter", major_mm, 0.0, metric::MAX_DIAMETER)?;
        let p = checked_in_range("pitch", pitch_mm, 0.0, d)?;
        let item = match self {
            // ISO 261's rule is one for both its series: `read` reads a size off them as the fine series' (`M8.5x1`).
            Item::IsoMetricCoarse | Item::IsoMetricFine => Item::IsoMetricFine,
            Item::Mj | Item::Trapezoidal | Item::ButtressMetric => self,
            // The inch items: UNS, Acme, Stub Acme and the inch buttress thread.
            _ => return self.inch_size(d, p),
        };
        let (Some(major), Some(pitch)) = (whole_nanometres(d), whole_nanometres(p)) else {
            return Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "millimetre size of those numbers to six decimals (whole nanometres)",
                },
            ));
        };
        // The thread `read` reads the designation as: the family's rule makes it, or refuses the numbers as it would.
        let thread = Special::thread(item, major, pitch)?;
        Ok(thread.designation())
    }

    /// A size off an inch item's lists by its numbers in millimetres, as the item's family writes it ([`Special`]):
    /// its major diameter a whole number of ten-thousandths of an inch and its threads per inch of hundredths, each
    /// within [`FIND_TOLERANCE`]; [`ThreadFailure::NotFound`] otherwise, and the family's rule's refusal of numbers
    /// that make no thread.
    fn inch_size(self, major_mm: f64, pitch_mm: f64) -> crate::Result<String> {
        let held = |x: f64, per: f64| {
            let n = (x * per).round();
            let whole =
                (x - n / per).abs() <= FIND_TOLERANCE && (1.0..=f64::from(u32::MAX)).contains(&n);
            whole.then_some(n as u32)
        };
        let major = held(major_mm / MM_PER_INCH, 10_000.0);
        let tpi = held(MM_PER_INCH / pitch_mm, 100.0);
        match (major, tpi) {
            (Some(major), Some(pitch)) => {
                let thread = Special::thread(self, u64::from(major), u64::from(pitch))?;
                Ok(thread.designation())
            }
            _ => Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "inch size and threads per inch of those numbers",
                },
            )),
        }
    }

    /// The size of the item a cylinder of `diameter_mm` takes on a side, by the standards' sizes, their basic
    /// diameters and their tap drills; `None` where it takes none.
    ///
    /// The candidates are the item's sizes as the side takes them, one thread of each: the first the side takes
    /// of the size's threads in [`Item::threads_on`], so a hole in ISO 7-1's `BSPT (R, Rp, Rc)` takes the taper
    /// Rc of the size, the taper series' own internal thread, and the parallel Rp only by its designation. A face
    /// past the item's largest size ([`Item::largest_major`]) also has the sizes its family of series lists beyond
    /// it, at each diameter the coarsest pitch the family lists there ([`SeriesFamily`]). ISO 261's coarse pitch is
    /// the coarsest it lists at every diameter up to 68 mm, so past M68 the coarse series goes on as ISO 261's
    /// sizes at their coarsest pitch, up to M300: a 100 mm shaft takes `M100x6`, a 150 mm one `M150x8` and a 75 mm
    /// one `M75x4` (ISO 261 lists no 75 x 6). The unified series go on past their largest sizes alike.
    ///
    /// A shaft takes the candidate whose basic major diameter is nearest its diameter. A hole takes, by the
    /// [`FitRule::Nominal`] rule, the candidate whose basic major diameter it is drawn at, else the one whose tap
    /// drill ([`Thread::default_tap_drill`]) is nearest its diameter; by the [`FitRule::DrillOnly`] rule the one
    /// whose tap drill is nearest. On a tie the first candidate is taken.
    ///
    /// `None` for a diameter that is no length above zero, and for one outside the candidates' basic spans
    /// ([`Thread::span`]): below the smallest size's minor diameter or above the largest size's major (an ISO metric
    /// face past M300); none for `Custom`, which lists no sizes.
    pub fn fit(self, diameter_mm: f64, side: Side, rule: FitRule) -> Option<Thread> {
        self.fit_among(diameter_mm, side, rule, None)
    }

    /// [`Item::fit`] with one more candidate, `also`, after the item's own (a thread a face is asked to take,
    /// which may be no size of the item's lists: [`Thread::fits`]).
    fn fit_among(
        self,
        diameter_mm: f64,
        side: Side,
        rule: FitRule,
        also: Option<Thread>,
    ) -> Option<Thread> {
        let d = diameter_mm;
        if !(d.is_finite() && d > 0.0) {
            return None;
        }
        let mut candidates: Vec<Thread> = self
            .threads()
            .into_iter()
            .filter_map(|t| t.mates(side).into_iter().find(|m| m.takes_side(side)))
            .collect();
        let beyond = self
            .series_family()
            .filter(|_| self != Item::CameraFilter)
            .zip(self.largest_major())
            .filter(|&(_, largest)| d > largest);
        if let Some((family, largest)) = beyond {
            candidates.extend(family.coarsest_beyond(largest, side));
        }
        if let Some(t) = also.filter(|t| !candidates.contains(t)) {
            candidates.push(t);
        }
        let (lowest, highest) = candidates.iter().filter_map(|t| t.span(side).ok()).fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(lo, hi), (inner, outer)| (lo.min(2.0 * inner), hi.max(2.0 * outer)),
        );
        if !(lowest..=highest).contains(&d) {
            return None;
        }
        let major = |t: Thread| t.dimensions_mm().ok().map(|x| x.major);
        let drill = |t: Thread| t.default_tap_drill().ok();
        match (side, rule) {
            (Side::External, _) => nearest(&candidates, d, &major),
            (Side::Internal, FitRule::Nominal) => candidates
                .iter()
                .copied()
                .find(|&t| major(t).is_some_and(|m| (m - d).abs() <= DRAWN_AT_MM))
                .or_else(|| nearest(&candidates, d, &drill)),
            (Side::Internal, FitRule::DrillOnly) => nearest(&candidates, d, &drill),
        }
    }
}

/// The thread of `candidates` whose number `of` gives is nearest `d`, the first on a tie; `None` where `of` gives
/// none.
fn nearest(candidates: &[Thread], d: f64, of: &dyn Fn(Thread) -> Option<f64>) -> Option<Thread> {
    candidates
        .iter()
        .filter_map(|&t| of(t).map(|x| (t, (x - d).abs())))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(t, _)| t)
}

/// The size a designation writes before the last `cut` (`M6` of `M6x0.75`, `1 1/4` of `1 1/4-6 ACME`), its spaces
/// trimmed; the whole designation where it has no `cut`.
fn size_before(designation: &str, cut: char) -> String {
    designation
        .rsplit_once(cut)
        .map_or(designation, |(size, _)| size)
        .trim_end()
        .to_string()
}

/// The family modules that have threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    /// [`crate::threads::acme`].
    Acme,
    /// [`crate::threads::buttress`].
    Buttress,
    /// [`crate::threads::camera_filter`].
    CameraFilter,
    /// [`crate::threads::custom`].
    Custom,
    /// [`crate::threads::hose`].
    Hose,
    /// [`crate::threads::knuckle`].
    Knuckle,
    /// [`crate::threads::metric`].
    Metric,
    /// [`crate::threads::pg`].
    Pg,
    /// [`crate::threads::pipe`].
    Pipe,
    /// [`crate::threads::square`].
    Square,
    /// [`crate::threads::sti`].
    Sti,
    /// [`crate::threads::trapezoidal`].
    Trapezoidal,
    /// [`crate::threads::unified`].
    Unified,
    /// [`crate::threads::unj`].
    Unj,
    /// [`crate::threads::whitworth`].
    Whitworth,
}

impl Family {
    /// Every family, sorted by module name.
    pub const ALL: [Family; 15] = [
        Family::Acme,
        Family::Buttress,
        Family::CameraFilter,
        Family::Custom,
        Family::Hose,
        Family::Knuckle,
        Family::Metric,
        Family::Pg,
        Family::Pipe,
        Family::Square,
        Family::Sti,
        Family::Trapezoidal,
        Family::Unified,
        Family::Unj,
        Family::Whitworth,
    ];

    /// The module's name: `acme`, `buttress`, ...
    pub const fn name(self) -> &'static str {
        match self {
            Family::Acme => "acme",
            Family::Buttress => "buttress",
            Family::CameraFilter => "camera_filter",
            Family::Custom => "custom",
            Family::Hose => "hose",
            Family::Knuckle => "knuckle",
            Family::Metric => "metric",
            Family::Pg => "pg",
            Family::Pipe => "pipe",
            Family::Square => "square",
            Family::Sti => "sti",
            Family::Trapezoidal => "trapezoidal",
            Family::Unified => "unified",
            Family::Unj => "unj",
            Family::Whitworth => "whitworth",
        }
    }

    /// The family's items, in the catalogue's order.
    pub fn items(self) -> Vec<Item> {
        Item::ALL
            .into_iter()
            .filter(|i| i.family() == self)
            .collect()
    }
}

impl fmt::Display for Family {
    /// The module's name ([`Family::name`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The unit of a standard's numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    /// Inches.
    Inch,
    /// Millimetres.
    Millimetre,
}

impl Unit {
    /// `in` or `mm`.
    pub const fn symbol(self) -> &'static str {
        match self {
            Unit::Inch => "in",
            Unit::Millimetre => "mm",
        }
    }
}

impl fmt::Display for Unit {
    /// The symbol ([`Unit::symbol`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.symbol())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Threads
// ---------------------------------------------------------------------------------------------------------------

/// A thread as its own family holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FamilyThread {
    /// An Acme or Stub Acme thread.
    Acme(acme::Thread),
    /// An inch or metric buttress thread.
    Buttress(buttress::Thread),
    /// A camera filter thread (ISO 1948 / JIS B 7111).
    CameraFilter(camera_filter::Thread),
    /// A custom thread, of [`Item::Custom`], which the catalogue never lists.
    Custom(custom::Thread),
    /// A hose coupling thread.
    Hose(hose::Thread),
    /// A knuckle thread.
    Knuckle(knuckle::Thread),
    /// An ISO metric or MJ thread.
    Metric(metric::Thread),
    /// A Pg thread.
    Pg(pg::Thread),
    /// A pipe thread.
    Pipe(pipe::Thread),
    /// A square thread.
    Square(square::Thread),
    /// An STI thread.
    Sti(sti::Thread),
    /// A metric trapezoidal thread.
    Trapezoidal(trapezoidal::Thread),
    /// A unified thread.
    Unified(unified::Thread),
    /// A UNJ thread.
    Unj(unj::Thread),
    /// A Whitworth or BA thread.
    Whitworth(whitworth::Thread),
    /// A size off its item's series that its family's rule works out ([`Special`]).
    Special(Special),
}

impl FamilyThread {
    /// The family.
    pub const fn family(self) -> Family {
        match self {
            FamilyThread::Acme(_) => Family::Acme,
            FamilyThread::Buttress(_) => Family::Buttress,
            FamilyThread::CameraFilter(_) => Family::CameraFilter,
            FamilyThread::Custom(_) => Family::Custom,
            FamilyThread::Hose(_) => Family::Hose,
            FamilyThread::Knuckle(_) => Family::Knuckle,
            FamilyThread::Metric(_) => Family::Metric,
            FamilyThread::Pg(_) => Family::Pg,
            FamilyThread::Pipe(_) => Family::Pipe,
            FamilyThread::Square(_) => Family::Square,
            FamilyThread::Sti(_) => Family::Sti,
            FamilyThread::Trapezoidal(_) => Family::Trapezoidal,
            FamilyThread::Unified(_) => Family::Unified,
            FamilyThread::Unj(_) => Family::Unj,
            FamilyThread::Whitworth(_) => Family::Whitworth,
            FamilyThread::Special(s) => s.item.family(),
        }
    }

    /// The catalogue item a thread of this series would stand in, before checking that the catalogue lists it: Rc
    /// and Rp stand in `BSPT (R, Rp, Rc)`, which lists the R thread of each size only.
    fn candidate_item(self) -> Option<Item> {
        Some(match self {
            FamilyThread::Acme(t) => match t.series() {
                acme::Series::GeneralPurpose => Item::Acme,
                acme::Series::Stub => Item::StubAcme,
                acme::Series::SanitaryFitting => return None,
            },
            FamilyThread::Buttress(t) => match t.series() {
                buttress::Series::Inch => Item::ButtressInch,
                buttress::Series::Metric => Item::ButtressMetric,
            },
            FamilyThread::CameraFilter(_) => Item::CameraFilter,
            FamilyThread::Custom(_) => Item::Custom,
            FamilyThread::Hose(t) => match t.series() {
                hose::Series::Npsh => Item::Npsh,
                hose::Series::Nh | hose::Series::NhSpecial => return None,
            },
            FamilyThread::Knuckle(_) => Item::Knuckle,
            FamilyThread::Metric(t) => match t.series() {
                metric::Series::Coarse => Item::IsoMetricCoarse,
                metric::Series::Fine => Item::IsoMetricFine,
                metric::Series::MjFastener | metric::Series::MjScrew => Item::Mj,
            },
            FamilyThread::Pg(_) => Item::Pg,
            FamilyThread::Pipe(t) => match t.series() {
                pipe::Series::Npt => Item::Npt,
                pipe::Series::Nptf => Item::Nptf,
                pipe::Series::Npsm => Item::Npsm,
                pipe::Series::Npsl => Item::Npsl,
                pipe::Series::G => Item::BsppG,
                pipe::Series::R | pipe::Series::Rc | pipe::Series::Rp => Item::BsptR,
                pipe::Series::Npsc | pipe::Series::Npsf | pipe::Series::Npsi => {
                    return None;
                }
            },
            FamilyThread::Square(_) => Item::Square,
            FamilyThread::Sti(t) => {
                if t.series().is_inch() {
                    Item::StiInch
                } else {
                    Item::StiMetric
                }
            }
            FamilyThread::Trapezoidal(_) => Item::Trapezoidal,
            FamilyThread::Unified(t) => match t.series() {
                unified::Series::Unc => Item::Unc,
                unified::Series::Unf => Item::Unf,
                unified::Series::Unef => Item::Unef,
                unified::Series::Uns => Item::Uns,
                _ => Item::UnConstantPitch,
            },
            FamilyThread::Unj(_) => Item::Unj,
            FamilyThread::Whitworth(t) => match t.series() {
                whitworth::Series::Bsw => Item::WhitworthBsw,
                whitworth::Series::Bsf => Item::WhitworthBsf,
                whitworth::Series::Ba => Item::Ba,
            },
            FamilyThread::Special(s) => s.item,
        })
    }
}

/// A thread of a catalogue item that the catalogue does not list: a size off the item's series that the family's
/// rule works out for any diameter and pitch, as [`read`] reads it from a designation the families' own readers do
/// not take. The items and their rules:
///
/// - [`Item::IsoMetricFine`] and [`Item::Mj`]: an ISO metric or MJ size of any diameter and pitch (`M7x0.9`,
///   `M8.5x1`), with [`metric::basic`] and, in each class of ISO 965 its rule gives, [`metric::limits`];
/// - [`Item::Uns`]: a unified size and pitch no series has, the special thread UNS (`1/4-21 UNS`), with
///   [`unified::basic`] and [`unified::limits`] in classes 2A, 3A, 2B and 3B;
/// - [`Item::Trapezoidal`]: a diameter off ISO 2902's plan with a pitch of its list (`Tr 25x5`), with
///   [`trapezoidal::basic`] and [`trapezoidal::limits`];
/// - [`Item::ButtressMetric`] (`S25x5`, [`buttress::metric_basic`], no classes) and [`Item::ButtressInch`] (a
///   pitch off the preferred list, `1-7 BUTT`, [`buttress::inch_basic`]; the handbook's tolerances need a
///   preferred pitch);
/// - [`Item::Acme`] and [`Item::StubAcme`]: a size and pitch off the series (`1 1/4-6 ACME`), with
///   [`acme::basic`] and [`acme::limits`].
///
/// The numbers are held exactly: the diameter in nanometres (a millimetre item: six decimals, as a custom thread's
/// numbers are, [`custom`]) or ten-thousandths of an inch (an inch item), the pitch in nanometres or the threads per
/// inch in hundredths. A designation gives a millimetre item's numbers to six decimals at most ([`read`]), and
/// [`Item::write_size`] writes them so.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Special {
    item: Item,
    /// The major diameter: nanometres for a millimetre item, ten-thousandths of an inch for an inch item.
    major: u64,
    /// The pitch in nanometres for a millimetre item; the threads per inch in hundredths for an inch item.
    pitch: u64,
}

/// The decimals of a millimetre a millimetre item's size off its lists is read and written to ([`Special`]): six,
/// whole nanometres.
const MM_PLACES: usize = 6;

/// Nanometres in a millimetre.
const NM_PER_MM: u64 = 1_000_000;

/// Nanometres in a micrometre, the unit of ISO 2902's pitches ([`trapezoidal::Pitch::from_um`]).
const NM_PER_UM: u64 = 1000;

/// A length held in nanometres, in millimetres: the float nearest its six-place decimal. A size's numbers are below
/// 10^15 nm (nine whole digits of a millimetre at most, [`fixed`]), below 2^53, so they convert exactly before the
/// division.
fn nm_to_mm(nm: u64) -> f64 {
    nm as f64 / 1e6
}

/// A length in millimetres as whole nanometres, as a size off the lists holds it ([`Special`]): `None` where it lies
/// further than [`SAME_SIZE_MM`] from a whole nanometre (a seventh decimal, or a float of many digits such as 25.4 /
/// 21) or rounds to none.
fn whole_nanometres(mm: f64) -> Option<u64> {
    let nm = (mm * 1e6).round();
    let whole = (mm - nm / 1e6).abs() <= SAME_SIZE_MM && nm >= 1.0;
    whole.then_some(nm as u64)
}

impl Special {
    /// Whether the item's standard is an inch one.
    const fn is_inch(self) -> bool {
        matches!(
            self.item,
            Item::Uns | Item::Acme | Item::StubAcme | Item::ButtressInch
        )
    }

    /// The major diameter in the unit of the standard.
    fn major_value(self) -> f64 {
        if self.is_inch() {
            self.major as f64 / 10_000.0
        } else {
            nm_to_mm(self.major)
        }
    }

    /// The threads per inch of an inch item.
    fn tpi_value(self) -> Option<f64> {
        self.is_inch().then_some(self.pitch as f64 / 100.0)
    }

    /// The pitch in the unit of the standard.
    fn pitch_value(self) -> f64 {
        if self.is_inch() {
            100.0 / self.pitch as f64
        } else {
            nm_to_mm(self.pitch)
        }
    }

    /// The metric profile of a metric item.
    fn metric_profile(self) -> metric::Profile {
        if self.item == Item::Mj {
            metric::Profile::Mj
        } else {
            metric::Profile::M
        }
    }

    /// The Acme series of an Acme item.
    fn acme_series(self) -> acme::Series {
        if self.item == Item::StubAcme {
            acme::Series::Stub
        } else {
            acme::Series::GeneralPurpose
        }
    }

    /// The threads per inch of an inch item; [`ThreadFailure::NotFound`] for a millimetre item.
    fn tpi(self) -> crate::Result<f64> {
        self.tpi_value().ok_or_else(|| {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "threads per inch of a millimetre thread",
                },
            )
        })
    }

    /// The designation, as the item's family writes its own: `M7x0.9`, `MJ7x0.9`, `1/4-21 UNS`, `Tr 25x5`,
    /// `S25x5`, `1-7 BUTT`, `1 1/4-6 ACME`, `1 1/4-6 Stub ACME`.
    fn designation(self) -> String {
        let (d, p) = (mm_label(self.major), mm_label(self.pitch));
        let major = inch_number(self.major);
        let tpi = tpi_label(inch_number(self.pitch));
        let fraction = |separator: &str, places: u32| {
            inch_fraction_label(major, separator)
                .unwrap_or_else(|| inch_decimal_label(major, places))
        };
        match self.item {
            Item::Mj => format!("MJ{d}x{p}"),
            Item::Trapezoidal => format!("Tr {d}x{p}"),
            Item::ButtressMetric => format!("S{d}x{p}"),
            Item::Uns => format!(
                "{}-{tpi} UNS",
                unified::Size::from_ten_thousandths(major).label(unified::Spelling::Spaced)
            ),
            Item::Acme => format!("{}-{tpi} ACME", fraction(" ", 4)),
            Item::StubAcme => format!("{}-{tpi} Stub ACME", fraction(" ", 4)),
            Item::ButtressInch => format!("{}-{tpi} BUTT", fraction("-", 3)),
            _ => format!("M{d}x{p}"),
        }
    }

    /// The basic dimensions in the unit of the standard, by the family's rule.
    fn dimensions(self, unit: Unit) -> crate::Result<Dimensions> {
        let d = self.major_value();
        match self.item {
            Item::IsoMetricFine | Item::Mj => Ok(metric_dimensions(
                metric::basic(self.metric_profile(), d, self.pitch_value())?,
                unit,
            )),
            Item::Uns => Ok(unified_dimensions(unified::basic(d, self.tpi()?)?, unit)),
            Item::Trapezoidal => {
                // ISO 2902's pitches are whole micrometres.
                let pitch = u32::try_from(self.pitch / NM_PER_UM)
                    .ok()
                    .filter(|_| self.pitch % NM_PER_UM == 0)
                    .and_then(trapezoidal::Pitch::from_um)
                    .ok_or_else(|| {
                        SolidError::new(
                            OP,
                            ThreadFailure::NotFound {
                                what: "pitch of ISO 2902's list for a trapezoidal size",
                            },
                        )
                    })?;
                Ok(trapezoidal_dimensions(trapezoidal::basic(d, pitch)?, unit))
            }
            Item::ButtressMetric => Ok(buttress_dimensions(
                buttress::metric_basic(d, self.pitch_value())?,
                unit,
            )),
            Item::ButtressInch => Ok(buttress_dimensions(
                buttress::inch_basic(d, self.tpi()?)?,
                unit,
            )),
            Item::Acme | Item::StubAcme => Ok(acme_dimensions(
                acme::basic(self.acme_series(), d, self.tpi()?)?,
                unit,
            )),
            _ => Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "rule for a size off this item's series",
                },
            )),
        }
    }

    /// The classes the family's rule gives limits for, each with its side, in the family's order: the ISO 965
    /// classes of [`metric::Class::RECOMMENDED`] (MJ: 4h6h, and 4H6H up to 5 mm or 4H5H above), the unified
    /// classes 2A, 2B, 3A and 3B, the trapezoidal classes, the Acme classes (2G for Stub Acme) and the inch
    /// buttress classes, each on both sides, whose limits the rule gives for the size; none for the metric
    /// buttress thread.
    fn classes(self) -> Vec<Class> {
        let both = [Side::External, Side::Internal];
        let candidates: Vec<Class> = match self.item {
            Item::IsoMetricFine => metric::Class::RECOMMENDED
                .into_iter()
                .map(Class::Metric)
                .collect(),
            Item::Mj => {
                // FED-STD-H28/21B 5.2.1: 4H6H up to and including 5 mm (`metric::MJ_4H6H_UP_TO`, hundredths of a
                // millimetre, 10 000 nm each).
                let internal = if self.major <= u64::from(metric::MJ_4H6H_UP_TO) * 10_000 {
                    "4H6H"
                } else {
                    "4H5H"
                };
                ["4h6h", internal]
                    .into_iter()
                    .filter_map(metric::Class::from_name)
                    .map(Class::Metric)
                    .collect()
            }
            Item::Uns => unified::Class::ALL
                .into_iter()
                .filter(|c| !matches!(c, unified::Class::A1 | unified::Class::B1))
                .map(Class::Unified)
                .collect(),
            Item::Trapezoidal => trapezoidal::Class::ALL
                .into_iter()
                .map(Class::Trapezoidal)
                .collect(),
            Item::Acme | Item::StubAcme => {
                let mut c = vec![acme::Class::G2];
                if self.item == Item::Acme {
                    c.extend([acme::Class::G3, acme::Class::G4]);
                    if self.major >= u64::from(acme::CENTRALIZING_FROM) {
                        c.extend([
                            acme::Class::C2,
                            acme::Class::C3,
                            acme::Class::C4,
                            acme::Class::C5,
                            acme::Class::C6,
                        ]);
                    }
                }
                c.into_iter()
                    .flat_map(|k| both.into_iter().map(move |s| Class::Acme(k, s)))
                    .collect()
            }
            Item::ButtressInch => buttress::Class::ALL
                .into_iter()
                .flat_map(|k| both.into_iter().map(move |s| Class::Buttress(k, s)))
                .collect(),
            _ => Vec::new(),
        };
        candidates
            .into_iter()
            .filter(|&c| self.limits(c).is_ok())
            .collect()
    }

    /// The limits of size in a class, by the family's rule, with where they come from where the family says.
    fn limits(self, class: Class) -> crate::Result<(Limits, Option<Provenance>)> {
        let d = self.major_value();
        match (self.item, class) {
            (Item::IsoMetricFine | Item::Mj, Class::Metric(c)) => {
                let l = metric::limits(self.metric_profile(), d, self.pitch_value(), c)?;
                Ok((l.limits, l.provenance))
            }
            (Item::Uns, Class::Unified(c)) => {
                let l = unified::limits(
                    d,
                    self.tpi()?,
                    unified::Series::Uns,
                    c,
                    unified::Options::default(),
                )?;
                Ok((l.limits, Some(l.provenance)))
            }
            (Item::Trapezoidal, Class::Trapezoidal(c)) => {
                let l = trapezoidal::limits(d, self.pitch_value(), c)?;
                Ok((l.limits, Some(l.provenance)))
            }
            (Item::Acme | Item::StubAcme, Class::Acme(c, s)) => {
                let l = acme::limits(self.acme_series(), d, self.tpi()?, c, s)?;
                Ok((l.limits, None))
            }
            (Item::ButtressInch, Class::Buttress(c, s)) => {
                let l = buttress::limits(d, self.tpi()?, c, s)?;
                Ok((l.limits, Some(l.provenance)))
            }
            _ => Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "class of this catalogue thread",
                },
            )),
        }
    }

    /// The thread of `item` with these numbers (see [`Special`] for their units), when the family's rule makes a
    /// thread of them; the rule's refusal otherwise.
    fn thread(item: Item, major: u64, pitch: u64) -> crate::Result<Thread> {
        let thread = Thread {
            family: FamilyThread::Special(Special { item, major, pitch }),
            item,
        };
        thread.dimensions()?;
        Ok(thread)
    }
}

/// A number of nanometres as a designation writes it in millimetres, to six decimals without trailing zeros: `7`,
/// `0.9`, `8.5`, `0.125`, `8.5001`, `1.250001`.
fn mm_label(nm: u64) -> String {
    let (whole, rest) = (nm / NM_PER_MM, nm % NM_PER_MM);
    if rest == 0 {
        return whole.to_string();
    }
    let digits = format!("{rest:06}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// An inch item's number as its family's labels take it, ten-thousandths of an inch or hundredths of a thread per
/// inch: the readers and [`Item::write_size`] give it as a `u32` ([`Special`]), so it narrows back whole.
fn inch_number(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Threads per inch held in hundredths as a designation writes them: `20`, `4 1/2`, `11.75`.
fn tpi_label(hundredths: u32) -> String {
    let (whole, rest) = (hundredths / 100, hundredths % 100);
    match rest {
        0 => whole.to_string(),
        50 => format!("{whole} 1/2"),
        _ => {
            let digits = format!("{rest:02}");
            format!("{whole}.{}", digits.trim_end_matches('0'))
        }
    }
}

/// A thread of the catalogue: a family's thread that the catalogue lists, with its item; or, from [`read`], a
/// thread of a catalogue item that the catalogue does not list ([`Thread::is_listed`]): an internal pipe thread Rc
/// or Rp, an inch buttress size off the preferred series, a size its family's rule works out ([`Special`]), or a
/// custom thread of [`Item::Custom`].
///
/// Make one with [`find`], [`read`], [`Item::find`], [`all`], [`Item::threads`] or `Thread::try_from` a family's
/// thread (a custom thread: `Thread::from`); [`Thread::family_thread`] (or `unified::Thread::try_from(t)` and so
/// on) gives the family's thread back, for everything the uniform view does not carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Thread {
    family: FamilyThread,
    item: Item,
}

/// The basic dimensions of a thread, from its family's public `basic()`, in one unit. A dimension the family does
/// not give is `None`. Which numbers each family gives, and what they are where the standard has no basic size:
///
/// - the 60 degree fastener threads (metric, MJ, unified, UNJ): the major, pitch and minor diameters of both sides;
///   MJ and UNJ also the limits of the external root radius;
/// - STI: the basic diameters of the tapped hole (major, pitch, minor), no external root;
/// - Whitworth, BA, G, R, Acme and Pg: one minor diameter for both sides, given as both, and the thread height;
///   Pg also the radius at crest and root; G and R at the gauge plane of ISO 7-1 (R), with the pitch 25.4/n;
/// - NPT and NPTF: the pipe's outside diameter as the major diameter, E0 and L2, the thread height 0.8 p;
/// - NPSM and NPSL, which the handbook builds on limits and gives no basic size: the external thread's largest
///   major and pitch diameters (class 2A for NPSM), as the catalogue lists them;
/// - NPSH: the nipple's largest diameters (the external thread at its largest, handbook table X.1 columns 8 to 10,
///   as the catalogue lists them) and the basic height; the coupling's basic size is in `hose::Basic`;
/// - trapezoidal, buttress and knuckle: both minor and the internal major diameters, the trapezoidal crest
///   clearance, the buttress thread height;
/// - square: the major diameter and the pitch only;
/// - a custom thread: its profile's basic diameters ([`custom::Basic`]): the pitch diameter, both minor diameters,
///   the internal major diameter where the profile puts it above the major (`Tr`, `Acme`, `Butt`), the height of
///   the external thread and, for `Tr`, the crest clearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dimensions {
    /// The unit of every length here.
    pub unit: Unit,
    /// The major diameter (see above for the pipe threads).
    pub major: f64,
    /// The pitch.
    pub pitch: f64,
    /// Threads per inch, where the standard counts them.
    pub tpi: Option<f64>,
    /// The pitch diameter.
    pub pitch_diameter: Option<f64>,
    /// The minor diameter of the internal thread.
    pub minor_internal: Option<f64>,
    /// The root (minor) diameter of the external thread.
    pub root_external: Option<f64>,
    /// The major diameter of the internal thread, where it differs from the external one.
    pub major_internal: Option<f64>,
    /// The height (depth) of the thread.
    pub thread_height: Option<f64>,
    /// The crest clearance (trapezoidal).
    pub crest_clearance: Option<f64>,
    /// The smallest and the largest radius of the external thread's root (MJ, UNJ).
    pub root_radius: Option<(f64, f64)>,
    /// The radius at crest and root of a rounded profile (Pg).
    pub crest_root_radius: Option<f64>,
    /// E0, the pitch diameter at the small end of the external taper thread (NPT, NPTF).
    pub pitch_diameter_at_small_end: Option<f64>,
    /// L2, the length of effective thread (NPT, NPTF).
    pub effective_thread_length: Option<f64>,
}

impl Dimensions {
    fn new(unit: Unit, major: f64, pitch: f64) -> Dimensions {
        Dimensions {
            unit,
            major,
            pitch,
            tpi: None,
            pitch_diameter: None,
            minor_internal: None,
            root_external: None,
            major_internal: None,
            thread_height: None,
            crest_clearance: None,
            root_radius: None,
            crest_root_radius: None,
            pitch_diameter_at_small_end: None,
            effective_thread_length: None,
        }
    }

    /// The same dimensions in millimetres: an inch length times 25.4, unrounded; millimetres as they are.
    #[must_use]
    pub fn to_mm(&self) -> Dimensions {
        if self.unit == Unit::Millimetre {
            return *self;
        }
        let mm = |v: f64| v * 25.4;
        let opt = |v: Option<f64>| v.map(mm);
        Dimensions {
            unit: Unit::Millimetre,
            major: mm(self.major),
            pitch: mm(self.pitch),
            tpi: self.tpi,
            pitch_diameter: opt(self.pitch_diameter),
            minor_internal: opt(self.minor_internal),
            root_external: opt(self.root_external),
            major_internal: opt(self.major_internal),
            thread_height: opt(self.thread_height),
            crest_clearance: opt(self.crest_clearance),
            root_radius: self.root_radius.map(|(a, b)| (mm(a), mm(b))),
            crest_root_radius: opt(self.crest_root_radius),
            pitch_diameter_at_small_end: opt(self.pitch_diameter_at_small_end),
            effective_thread_length: opt(self.effective_thread_length),
        }
    }
}

/// A tolerance class of a catalogue thread, with its side: the family's own class (and, for the Acme and buttress
/// families, whose classes hold both sides, the side).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// An Acme class and side.
    Acme(acme::Class, Side),
    /// An inch buttress class and side.
    Buttress(buttress::Class, Side),
    /// A hose coupling thread's nipple or coupling.
    Hose(hose::Class),
    /// An ISO 965 or MJ class.
    Metric(metric::Class),
    /// A pipe thread class.
    Pipe(pipe::Class),
    /// An STI class.
    Sti(sti::Class),
    /// A trapezoidal class.
    Trapezoidal(trapezoidal::Class),
    /// A unified class.
    Unified(unified::Class),
    /// A UNJ class.
    Unj(unj::Class),
    /// A Whitworth class.
    Whitworth(whitworth::Class),
}

impl Class {
    /// The class's name as the limits files write it in their column `class` (`2A`, `6g`, `2G`, `1`,
    /// `close (class 3)`), without the side, which [`Class::side`] gives; for a pipe thread with one tolerance a
    /// side `external` or `internal`, for a hose thread `nipple` or `coupling` (the files leave those empty).
    pub fn name(self) -> String {
        match self {
            Class::Acme(c, _) => c.name().to_string(),
            Class::Buttress(c, _) => c.name().to_string(),
            Class::Hose(c) => c.name().to_string(),
            Class::Metric(c) => c.name(),
            Class::Pipe(c) => c.name().to_string(),
            Class::Sti(c) => c.name().to_string(),
            Class::Trapezoidal(c) => c.name().to_string(),
            Class::Unified(c) => c.name().to_string(),
            Class::Unj(c) => c.name().to_string(),
            Class::Whitworth(c) => c.name().to_string(),
        }
    }

    /// The side the class is for.
    pub const fn side(self) -> Side {
        match self {
            Class::Acme(_, s) | Class::Buttress(_, s) => s,
            Class::Hose(c) => c.side(),
            Class::Metric(c) => c.side(),
            Class::Pipe(c) => c.side(),
            Class::Sti(c) => c.side(),
            Class::Trapezoidal(c) => c.side(),
            Class::Unified(c) => c.side(),
            Class::Unj(c) => c.side(),
            Class::Whitworth(c) => c.side(),
        }
    }
}

impl fmt::Display for Class {
    /// The name and the side: `2A external`, `6H internal`; a class named by its side alone (the pipe threads'
    /// `external` and `internal`) once.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.name();
        if name == self.side().as_csv() {
            f.write_str(&name)
        } else {
            write!(f, "{name} {}", self.side())
        }
    }
}

/// The limits of size of a catalogue thread in one class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassLimits {
    /// The class.
    pub class: Class,
    /// The side.
    pub side: Side,
    /// The unit of [`ClassLimits::limits`], the standard's.
    pub unit: Unit,
    /// The limits, as the family gives them; which are `None` for each side the family's docs say.
    pub limits: Limits,
    /// The limits in millimetres, as the limits files write them: an inch limit `round(v * 25.4, 4)`
    /// ([`Limits::to_mm_as_written`]), a millimetre limit as it is.
    pub limits_mm: Limits,
    /// Where the limits come from, for the families that say (unified, UNJ, metric, inch buttress, Whitworth, hose,
    /// STI, trapezoidal); `None` for the others.
    pub provenance: Option<Provenance>,
}

/// Where a tap drill comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TapDrillFrom {
    /// A table of [`tap_drills`]: one of ISO 2306's or the federal handbook's.
    Table(tap_drills::Series),
    /// The Pg family's rule: d1 rounded half up to 0.1 mm ([`pg::Basic::tap_drill`]).
    PgRule,
    /// The internal thread's basic minor diameter, to 0.001 mm: the one drill of a custom thread
    /// ([`Item::Custom`]), which no standard gives a drill.
    BasicMinor,
}

/// A tap drill of a catalogue thread.
#[derive(Clone, Debug, PartialEq)]
pub struct TapDrill {
    /// Where it comes from.
    pub from: TapDrillFrom,
    /// The drill's diameter in millimetres (a handbook drill `round(d * 25.4, 4)`).
    pub diameter_mm: f64,
    /// The drill as [`tap_drills`] gives it (class, inch size, percentage of thread, ...); `None` for the Pg rule
    /// and a custom thread's basic minor diameter.
    pub drill: Option<tap_drills::Drill>,
}

/// The one drill a tapped hole of a thread takes ([`Thread::default_drill`]): its diameter and, where it is one of
/// the thread's tap drills ([`Thread::tap_drill`]), that drill, with the table it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct DefaultDrill {
    /// The drill's diameter, millimetres.
    pub diameter_mm: f64,
    /// The tap drill it is: a table's (the handbook's or ISO 2306's), the Pg rule's or a custom thread's basic minor
    /// diameter; `None` for ISO 2306's rule for an ISO metric size its tables do not list, and for the internal
    /// thread's minor diameter.
    pub drill: Option<TapDrill>,
}

/// How well founded a catalogue thread is: the catalogue's grade (`build_catalogue.grade`), or for a custom thread
/// that it is the user's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Standing {
    /// Confirmed by the standard, handbook or specification that defines it (grade A). These are exactly the
    /// threads the library gives class limits for.
    Standard,
    /// Resting on publishers' tables (grades B and C: two or more publishers, a printed table that agrees with the
    /// formula, or one publisher), with the family's own account where it gives one (knuckle, Pg, square).
    Publishers(Option<crate::threads::types::Standing>),
    /// A custom thread ([`Item::Custom`]): the user's diameter and pitch on a standard's construction of its
    /// profile ([`custom`]). No standard lists it, and it has no classes.
    UserDefined,
}

const ARITH: ThreadFailure = ThreadFailure::Arithmetic {
    what: "a catalogue dimension",
};

impl Thread {
    /// The family's thread.
    pub const fn family_thread(self) -> FamilyThread {
        self.family
    }

    /// The family.
    pub const fn family(self) -> Family {
        self.family.family()
    }

    /// The catalogue item.
    pub const fn item(self) -> Item {
        self.item
    }

    /// The catalogue group.
    pub const fn group(self) -> Group {
        self.item.group()
    }

    /// The family's designation, one spelling for every thread of the family (the catalogue writes some
    /// differently, `MJ1,6 x 0,35` for `MJ1.6x0.35`; [`find`] accepts both).
    pub fn designation(self) -> String {
        match self.family {
            FamilyThread::Acme(t) => t.designation(),
            FamilyThread::Buttress(t) => t.designation(),
            FamilyThread::CameraFilter(t) => t.designation(),
            FamilyThread::Custom(t) => t.designation(),
            FamilyThread::Hose(t) => t.designation(),
            FamilyThread::Knuckle(t) => t.designation(),
            FamilyThread::Metric(t) => t.designation(),
            FamilyThread::Pg(t) => t.designation(),
            FamilyThread::Pipe(t) => t.designation(),
            FamilyThread::Square(t) => t.designation(),
            FamilyThread::Sti(t) => t.designation(),
            FamilyThread::Trapezoidal(t) => t.designation(),
            FamilyThread::Unified(t) => t.designation(),
            FamilyThread::Unj(t) => t.designation(),
            FamilyThread::Whitworth(t) => t.designation(),
            FamilyThread::Special(s) => s.designation(),
        }
    }

    /// The unit of the standard: inches or millimetres.
    pub fn unit(self) -> Unit {
        let inch = match self.family {
            FamilyThread::Acme(_)
            | FamilyThread::Hose(_)
            | FamilyThread::Unified(_)
            | FamilyThread::Unj(_) => true,
            FamilyThread::Buttress(t) => t.series() == buttress::Series::Inch,
            FamilyThread::Pipe(t) => t.series().unit() == pipe::Unit::Inch,
            FamilyThread::Sti(t) => t.unit() == sti::Unit::Inch,
            FamilyThread::Whitworth(t) => t.unit() == whitworth::Unit::Inch,
            FamilyThread::Special(s) => s.is_inch(),
            FamilyThread::CameraFilter(_)
            | FamilyThread::Custom(_)
            | FamilyThread::Knuckle(_)
            | FamilyThread::Metric(_)
            | FamilyThread::Pg(_)
            | FamilyThread::Square(_)
            | FamilyThread::Trapezoidal(_) => false,
        };
        if inch {
            Unit::Inch
        } else {
            Unit::Millimetre
        }
    }

    /// Threads per inch, where the standard counts them.
    fn tpi(self) -> Option<f64> {
        match self.family {
            FamilyThread::Acme(t) => Some(t.tpi()),
            FamilyThread::Buttress(t) => t.tpi().map(buttress::Tpi::value),
            FamilyThread::Hose(t) => Some(t.tpi()),
            FamilyThread::Knuckle(t) => Some(f64::from(t.tpi())),
            FamilyThread::Pg(t) => Some(f64::from(t.tpi())),
            FamilyThread::Pipe(t) => Some(t.tpi()),
            FamilyThread::Sti(t) => t.tpi(),
            FamilyThread::Unified(t) => Some(t.tpi()),
            FamilyThread::Unj(t) => Some(t.tpi()),
            FamilyThread::Whitworth(t) => t.tpi(),
            FamilyThread::Special(s) => s.tpi_value(),
            FamilyThread::CameraFilter(_)
            | FamilyThread::Custom(_)
            | FamilyThread::Metric(_)
            | FamilyThread::Square(_)
            | FamilyThread::Trapezoidal(_) => None,
        }
    }

    /// The basic dimensions in the unit of the standard (see [`Dimensions`] for what each family gives).
    pub fn dimensions(self) -> crate::Result<Dimensions> {
        let unit = self.unit();
        let mut d = match self.family {
            FamilyThread::Unified(t) => unified_dimensions(t.basic()?, unit),
            FamilyThread::Unj(t) => {
                let b = t.basic()?;
                Dimensions {
                    tpi: Some(b.tpi),
                    pitch_diameter: Some(b.pitch_diameter),
                    minor_internal: Some(b.minor_internal),
                    root_external: Some(b.minor_external),
                    root_radius: Some((b.root_radius_min, b.root_radius_max)),
                    ..Dimensions::new(unit, b.major, b.pitch)
                }
            }
            FamilyThread::Metric(t) => metric_dimensions(t.basic()?, unit),
            FamilyThread::CameraFilter(t) => metric_dimensions(t.basic()?, unit),
            FamilyThread::Acme(t) => acme_dimensions(t.basic()?, unit),
            FamilyThread::Buttress(t) => buttress_dimensions(t.basic()?, unit),
            FamilyThread::Whitworth(t) => {
                let b = t.basic()?;
                Dimensions {
                    pitch_diameter: Some(b.pitch_diameter),
                    minor_internal: Some(b.minor),
                    root_external: Some(b.minor),
                    thread_height: Some(b.depth),
                    ..Dimensions::new(unit, b.major, b.pitch)
                }
            }
            FamilyThread::Pipe(t) => pipe_dimensions(t, unit)?,
            FamilyThread::Hose(t) => {
                let b = t.basic()?;
                Dimensions {
                    pitch_diameter: Some(b.pitch_diameter),
                    root_external: Some(b.minor),
                    thread_height: Some(b.height),
                    ..Dimensions::new(unit, b.major, b.pitch)
                }
            }
            FamilyThread::Sti(t) => {
                let b = t.basic()?;
                Dimensions {
                    pitch_diameter: Some(b.pitch_diameter),
                    minor_internal: Some(b.minor),
                    ..Dimensions::new(unit, b.major, b.pitch)
                }
            }
            FamilyThread::Trapezoidal(t) => trapezoidal_dimensions(t.basic()?, unit),
            FamilyThread::Knuckle(t) => {
                let b = t.basic()?;
                Dimensions {
                    pitch_diameter: Some(b.pitch_diameter),
                    minor_internal: Some(b.minor_diameter_internal),
                    root_external: Some(b.root_diameter_external),
                    major_internal: Some(b.major_diameter_internal),
                    ..Dimensions::new(unit, b.major, b.pitch)
                }
            }
            FamilyThread::Pg(t) => {
                let b = t.basic()?;
                Dimensions {
                    pitch_diameter: Some(b.pitch_diameter),
                    minor_internal: Some(b.minor_diameter),
                    root_external: Some(b.minor_diameter),
                    thread_height: Some(b.thread_depth),
                    crest_root_radius: Some(b.radius),
                    ..Dimensions::new(unit, b.major, b.pitch)
                }
            }
            FamilyThread::Square(t) => {
                let b = t.basic()?;
                Dimensions::new(unit, b.major, b.pitch)
            }
            FamilyThread::Special(s) => s.dimensions(unit)?,
            FamilyThread::Custom(t) => custom_dimensions(t.basic()?, unit),
        };
        d.tpi = self.tpi();
        Ok(d)
    }

    /// The basic dimensions in millimetres ([`Dimensions::to_mm`] of [`Thread::dimensions`]).
    pub fn dimensions_mm(self) -> crate::Result<Dimensions> {
        self.dimensions().map(|d| d.to_mm())
    }

    /// The form: the kind of profile, the flank angles and the taper ([`Item::form`]; the parallel internal pipe
    /// thread Rp of `BSPT (R, Rp, Rc)`, whose R and Rc are tapered, has no taper; a custom thread its profile's,
    /// [`custom::Profile::flanks`], with no taper).
    pub fn form(self) -> Form {
        let form = self.item.form();
        match self.family {
            FamilyThread::Pipe(t) if !t.series().is_taper() => Form {
                taper: None,
                ..form
            },
            FamilyThread::Custom(t) => custom_form(t.profile()),
            _ => form,
        }
    }

    /// The tolerance classes the library gives limits for, each with its side, in the family's order (for the
    /// Acme and buttress families each class on the external side and then on the internal). Empty where the
    /// family has none (the knuckle, Pg, square, metric buttress, STI metric and BA threads, the BSW and BSF sizes
    /// outside the handbook's tables, the NPSH sizes over 2 in, every custom thread). The classes of the taper pipe
    /// threads are given by [`Thread::taper`], not by [`Thread::limits`].
    pub fn classes(self) -> Vec<Class> {
        let both = [Side::External, Side::Internal];
        match self.family {
            FamilyThread::Acme(t) => t
                .classes()
                .into_iter()
                .flat_map(|c| both.into_iter().map(move |s| Class::Acme(c, s)))
                .collect(),
            FamilyThread::Buttress(t) => t
                .classes()
                .into_iter()
                .flat_map(|c| both.into_iter().map(move |s| Class::Buttress(c, s)))
                .collect(),
            FamilyThread::Hose(t) => t.classes().into_iter().map(Class::Hose).collect(),
            FamilyThread::Metric(t) => t.classes().into_iter().map(Class::Metric).collect(),
            FamilyThread::CameraFilter(t) => t.classes().into_iter().map(Class::Metric).collect(),
            FamilyThread::Pipe(t) => t.classes().into_iter().map(Class::Pipe).collect(),
            FamilyThread::Sti(t) => t.classes().into_iter().map(Class::Sti).collect(),
            FamilyThread::Trapezoidal(t) => {
                t.classes().into_iter().map(Class::Trapezoidal).collect()
            }
            FamilyThread::Unified(t) => t.classes().into_iter().map(Class::Unified).collect(),
            FamilyThread::Unj(t) => t.classes().into_iter().map(Class::Unj).collect(),
            FamilyThread::Whitworth(t) => t.classes().into_iter().map(Class::Whitworth).collect(),
            FamilyThread::Special(s) => s.classes(),
            FamilyThread::Custom(_)
            | FamilyThread::Knuckle(_)
            | FamilyThread::Pg(_)
            | FamilyThread::Square(_) => Vec::new(),
        }
    }

    /// Whether [`Thread::classes`] has the class, without working out every class's limits: an ISO metric thread
    /// offers a class of [`metric::Class::RECOMMENDED`] whose limits the tables give, and its `limits` says so.
    fn offers(self, class: Class) -> bool {
        match (self.family, class) {
            (FamilyThread::Metric(t), Class::Metric(c)) if t.profile() == metric::Profile::M => {
                metric::Class::RECOMMENDED.contains(&c)
            }
            _ => self.classes().contains(&class),
        }
    }

    /// Whether the thread takes a class it does not list: an ISO metric thread takes any ISO 965-1 class of its
    /// grades and positions, written as a pitch diameter class followed by a crest diameter class (`5H6H`; ISO
    /// 965-1:1998 5.2), whose limits [`metric::limits`] works out by the same rules as the listed ones'. ISO
    /// 965-3:2021 table 1 lists the recommended classes, [`Thread::classes`]; ISO 965-1:1998 4 c) leaves the
    /// others to special cases.
    fn takes(self, class: Class) -> bool {
        matches!((self.family, class), (FamilyThread::Metric(t), Class::Metric(_)) if t.profile() == metric::Profile::M)
            || matches!(
                (self.family, class),
                (FamilyThread::CameraFilter(_), Class::Metric(_))
            )
    }

    /// The limits of size in a class of [`Thread::classes`], or of another class the thread takes (an ISO metric
    /// thread's `5H6H`), from the family's own `limits`. `NotFound` for a class the thread neither offers nor
    /// takes; `Invalid` for a taper pipe thread (R, NPT, NPTF), which has no limits of size
    /// ([`Thread::taper`]), and for limits that would not make a thread, in the unit of the standard or in
    /// millimetres ([`Limits::checked_as_thread`]; every class of every catalogue thread makes one, so this only
    /// guards the result).
    pub fn limits(self, class: Class) -> crate::Result<ClassLimits> {
        let not_offered = || {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "class of this catalogue thread",
                },
            )
        };
        if !self.offers(class) && !self.takes(class) {
            return Err(not_offered());
        }
        let (limits, provenance) = match (self.family, class) {
            (FamilyThread::Acme(t), Class::Acme(c, s)) => (t.limits(c, s)?.limits, None),
            (FamilyThread::Buttress(t), Class::Buttress(c, s)) => {
                let l = t.limits(c, s)?;
                (l.limits, Some(l.provenance))
            }
            (FamilyThread::Hose(t), Class::Hose(c)) => {
                let l = t.limits(c)?;
                (l.limits, Some(l.provenance))
            }
            (FamilyThread::Metric(t), Class::Metric(c)) => {
                let l = t.limits(c)?;
                (l.limits, l.provenance)
            }
            (FamilyThread::CameraFilter(t), Class::Metric(c)) => {
                let l = t.limits(c)?;
                (l.limits, l.provenance)
            }
            (FamilyThread::Pipe(t), Class::Pipe(c)) => (t.limits(c)?.limits, None),
            (FamilyThread::Sti(t), Class::Sti(c)) => {
                let l = t.limits(c)?;
                (l.limits, Some(l.provenance))
            }
            (FamilyThread::Trapezoidal(t), Class::Trapezoidal(c)) => {
                let l = t.limits(c)?;
                (l.limits, Some(l.provenance))
            }
            (FamilyThread::Unified(t), Class::Unified(c)) => {
                let l = t.limits(c)?;
                (l.limits, Some(l.provenance))
            }
            (FamilyThread::Unj(t), Class::Unj(c)) => {
                let l = t.limits(c)?;
                (l.limits, Some(l.provenance))
            }
            (FamilyThread::Whitworth(t), Class::Whitworth(c)) => {
                let l = t.limits(c)?;
                (l.limits, Some(l.provenance))
            }
            (FamilyThread::Special(s), c) => s.limits(c)?,
            _ => return Err(not_offered()),
        };
        let unit = self.unit();
        let limits = limits.checked_as_thread()?;
        let limits_mm = if unit == Unit::Inch {
            limits.to_mm_as_written()?.checked_as_thread()?
        } else {
            limits
        };
        Ok(ClassLimits {
            class,
            side: class.side(),
            unit,
            limits,
            limits_mm,
            provenance,
        })
    }

    /// The tolerances of a taper pipe thread (R, NPT, NPTF) in a class of [`Thread::classes`], as the pipe family
    /// gives them ([`pipe::Thread::taper`]). `NotFound` for a class the thread does not offer, `Invalid` for a
    /// thread that is not a taper pipe thread.
    pub fn taper(self, class: Class) -> crate::Result<pipe::Taper> {
        if !self.offers(class) {
            return Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "class of this catalogue thread",
                },
            ));
        }
        match (self.family, class) {
            (FamilyThread::Pipe(t), Class::Pipe(c)) if t.series().is_taper() => t.taper(c),
            _ => Err(SolidError::new(
                OP,
                ThreadFailure::Invalid {
                    why: "only a taper pipe thread is toleranced by gauging",
                },
            )),
        }
    }

    /// The tap drills the library gives for the thread: every drill of every table of [`tap_drills`] that has the
    /// thread (ISO 2306 for the ISO metric, UNC, UNF and G threads; the federal handbook's tables for the unified
    /// threads; for an R thread the drill of the parallel internal thread Rp of its size, which ISO 2306 gives and
    /// the catalogue names, `build_catalogue.drills_in`), for a Pg thread the Pg rule's drill, and for a custom
    /// thread one drill, its internal thread's basic minor diameter to 0.001 mm ([`TapDrillFrom::BasicMinor`]).
    /// Empty for every other thread: the library holds no drill for it (the catalogue's other drills are
    /// publishers' figures).
    pub fn tap_drill(self) -> crate::Result<Vec<TapDrill>> {
        let of = match self.family {
            FamilyThread::Metric(t) => tap_drills::Of::Metric(t),
            FamilyThread::Unified(t) => tap_drills::Of::Unified(t),
            FamilyThread::Pipe(t) => match t.series() {
                pipe::Series::R => match pipe::Thread::new(pipe::Series::Rp, t.size()) {
                    Some(rp) => tap_drills::Of::Pipe(rp),
                    None => return Ok(Vec::new()),
                },
                _ => tap_drills::Of::Pipe(t),
            },
            FamilyThread::Pg(t) => {
                let drill = t.basic()?.tap_drill;
                return Ok(vec![TapDrill {
                    from: TapDrillFrom::PgRule,
                    diameter_mm: drill,
                    drill: None,
                }]);
            }
            FamilyThread::Custom(_) => {
                return Ok(vec![TapDrill {
                    from: TapDrillFrom::BasicMinor,
                    diameter_mm: self.minor_drill()?,
                    drill: None,
                }]);
            }
            _ => return Ok(Vec::new()),
        };
        let mut out = Vec::new();
        for series in tap_drills::Series::ALL {
            let Some(table) = tap_drills::Thread::new(series, of) else {
                continue;
            };
            for class in table.classes() {
                for d in table.drills(class)? {
                    out.push(TapDrill {
                        from: TapDrillFrom::Table(series),
                        diameter_mm: d.diameter_mm,
                        drill: Some(d),
                    });
                }
            }
        }
        Ok(out)
    }

    /// How well founded the thread is: [`Standing::UserDefined`] for a custom thread; else [`Standing::Standard`]
    /// exactly when the library gives class limits for it (the catalogue's grade A), [`Standing::Publishers`]
    /// otherwise (grades B and C).
    pub fn standing(self) -> Standing {
        if matches!(self.family, FamilyThread::Custom(_)) {
            return Standing::UserDefined;
        }
        if !self.classes().is_empty() {
            return Standing::Standard;
        }
        Standing::Publishers(match self.family {
            FamilyThread::Knuckle(t) => Some(t.standing()),
            FamilyThread::Pg(t) => Some(t.standing()),
            FamilyThread::Square(t) => Some(t.standing()),
            _ => None,
        })
    }

    /// Whether the catalogue lists the thread ([`all`]): false for a thread [`read`] gives off the catalogue's
    /// lists (a size its family's rule works out, [`Special`]; an internal pipe thread Rc or Rp; an inch buttress
    /// size off the handbook's preferred series; a custom thread).
    pub fn is_listed(self) -> bool {
        Thread::try_from(self.family).is_ok_and(|t| t == self)
    }

    /// Whether the thread is made on a side: it has a class of that side, or no class at all (a standard that gives
    /// a thread no class makes it both ways). An R thread is a shaft's (ISO 7-1 makes its hole's thread Rc); the
    /// Rc, Rp and STI inch threads are a hole's.
    pub fn takes_side(self, side: Side) -> bool {
        let classes = self.classes();
        classes.is_empty() || classes.iter().any(|c| c.side() == side)
    }

    /// The thread as a side takes it: the thread itself, but for an ISO 7-1 thread of `BSPT (R, Rp, Rc)` on the
    /// side it is not made for: an R thread's hole is the taper Rc and then the parallel Rp of its size, an Rc or
    /// Rp thread's shaft the R of its size.
    fn mates(self, side: Side) -> Vec<Thread> {
        let FamilyThread::Pipe(p) = self.family else {
            return vec![self];
        };
        let series: &[pipe::Series] = match (p.series(), side) {
            (pipe::Series::R, Side::Internal) => &[pipe::Series::Rc, pipe::Series::Rp],
            (pipe::Series::Rc | pipe::Series::Rp, Side::External) => &[pipe::Series::R],
            _ => return vec![self],
        };
        series
            .iter()
            .filter_map(|&s| pipe::Thread::new(s, p.size()))
            .map(|m| Thread {
                family: FamilyThread::Pipe(m),
                item: self.item,
            })
            .collect()
    }

    /// The thread's nominal size as its standard writes it, without its pitch, its threads per inch or the symbol
    /// of its series after them: `M6` (of `M6` and `M6x0.75`), `MJ6`, `1/4` (of `1/4-20 UNC`), `#10` (of
    /// `#10-24 UNC`), `1 1/8` (of `1 1/8-7 UNC`), `0.2500` (of `0.2500-28 UNJF`), `G 1/2`, `Rc 1/2`, `1/2` (of
    /// `1/2-14 NPT` and `1/2-14NPSH`), `Pg 7`, `1 1/4` (of `1 1/4-5 ACME`), `Tr 40` (of `Tr 40x7`), `Sq 20` (of
    /// `Sq 20x4`), `S40` (of `S40x7`), `2.5` (of `2.5-8 BUTT`), `1/4` (of `1/4 BSW`), `0` (of `0BA`), `Rd 40` (of
    /// `Rd 40 x 1/6`), `1/4` (of `1/4-20 STI`), `M8` (of `M8x1.25 STI`), `Custom Tr20` (of
    /// `Custom Tr20x2.5`) and `Custom 10` (of `Custom 10x1.5x60`).
    pub fn nominal(self) -> String {
        match self.family {
            FamilyThread::Unified(t) => t.nominal(),
            FamilyThread::Unj(t) => t.nominal(),
            FamilyThread::Acme(t) => t.nominal(),
            FamilyThread::Buttress(t) if t.series() == buttress::Series::Inch => t.nominal(),
            FamilyThread::Whitworth(t) => match t.ba_number() {
                Some(n) => n.to_string(),
                None => size_before(&t.designation(), ' '),
            },
            FamilyThread::Pg(t) => t.designation(),
            FamilyThread::Pipe(t) if t.series().is_iso() => t.designation(),
            FamilyThread::Pipe(t) => size_before(&t.designation(), '-'),
            FamilyThread::Hose(t) => size_before(&t.designation(), '-'),
            FamilyThread::Sti(t) if t.unit() == sti::Unit::Inch => {
                size_before(&t.designation(), '-')
            }
            FamilyThread::Special(s) if s.is_inch() => size_before(&s.designation(), '-'),
            // A custom thread's size before its first `x`: a V's pitch and angle follow it (`Custom 10` of
            // `Custom 10x1.5x60`), another profile's pitch (`Custom Tr20` of `Custom Tr20x2.5`).
            FamilyThread::Custom(t) => {
                let designation = t.designation();
                designation
                    .split_once('x')
                    .map_or(designation.as_str(), |(size, _)| size)
                    .trim_end()
                    .to_string()
            }
            // A size and its pitch after an `x`: metric, MJ, trapezoidal, square, metric buttress, knuckle, STI
            // metric and custom threads.
            _ => size_before(&self.designation(), 'x'),
        }
    }

    /// The radii the thread spans on a side, (inner, outer), millimetres, from its basic dimensions
    /// ([`Thread::dimensions_mm`]): an external thread from its root radius (of the external thread's root
    /// diameter, else of the internal thread's minor) to its major radius; an internal thread from its minor radius
    /// (of the internal thread's minor diameter, else of the external root) to its root (of the internal thread's
    /// major diameter where the standard gives it apart, else the major radius). The knuckle thread's are DIN 405's
    /// (the external root d - P, the internal minor d - 0.9 P and major d + 0.1 P, [`knuckle::Basic`]). A thread
    /// whose basic dimensions give no minor diameter (the square, NPT, NPTF, NPSM and NPSL threads) spans its basic
    /// profile's diameters, those of its basic groove ([`Thread::groove`]).
    pub fn span(self, side: Side) -> crate::Result<(f64, f64)> {
        let d = self.dimensions_mm()?;
        let half = |x: f64| x / 2.0;
        let inner = match side {
            Side::External => d.root_external.or(d.minor_internal),
            Side::Internal => d.minor_internal.or(d.root_external),
        };
        if let Some(inner) = inner {
            let outer = match side {
                Side::External => d.major,
                Side::Internal => d.major_internal.unwrap_or(d.major),
            };
            return Ok((half(inner), half(outer)));
        }
        let s = self.section()?;
        Ok(match side {
            Side::External => (half(s.external.root), half(s.external.crest)),
            Side::Internal => (half(s.internal.crest), half(s.internal.root)),
        })
    }

    /// Whether a face of `diameter_mm` takes the thread on a side, by the thread's own diameters and pitch: a shaft
    /// within one pitch of the thread's basic major diameter, a hole from its internal minor diameter less one pitch
    /// to its internal major diameter plus one pitch ([`Thread::span`]), the face being set to the thread's size
    /// before it is cut; or a face the thread is the nearest size for: the size [`Item::fit`] picks by the
    /// [`FitRule::Nominal`] rule, from the thread's item's sizes with the thread itself among them, has the thread's
    /// basic major diameter. A diameter that is no length above zero takes none.
    pub fn fits(self, side: Side, diameter_mm: f64) -> crate::Result<bool> {
        let d = diameter_mm;
        if !(d.is_finite() && d > 0.0) {
            return Ok(false);
        }
        let dims = self.dimensions_mm()?;
        let (p, major) = (dims.pitch, dims.major);
        let within = match side {
            Side::External => (d - major).abs() <= p,
            Side::Internal => {
                let (inner, outer) = self.span(side)?;
                (2.0 * inner - p..=2.0 * outer + p).contains(&d)
            }
        };
        Ok(within
            || self
                .item
                .fit_among(d, side, FitRule::Nominal, Some(self))
                .and_then(|t| t.dimensions_mm().ok())
                .is_some_and(|x| (x.major - major).abs() <= SAME_SIZE_MM))
    }

    /// The thread's full designation: its own ([`Thread::designation`]), then a hyphen and `class` where one is
    /// given, then `-LH` for a left hand (`M8x1-6g-LH`, `1/4-20 UNC-2A-LH`), as a thread is kept with the class and
    /// hand it was given. [`ThreadFailure::NotFound`] for a class longer than [`MAX_DESIGNATION_BYTES`].
    pub fn spelled(self, class: Option<&str>, left_hand: bool) -> crate::Result<String> {
        if class.is_some_and(|c| c.len() > MAX_DESIGNATION_BYTES) {
            return Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "class of that name",
                },
            ));
        }
        let mut text = self.designation();
        if let Some(c) = class {
            text.push('-');
            text.push_str(c);
        }
        if left_hand {
            text.push_str("-LH");
        }
        Ok(text)
    }

    /// The basic groove of one side of the thread, the polygon a screw sweep cuts ([`Groove`]), in millimetres: the
    /// standard's basic profile of that side's member between its crest and its root, with straight flanks at the
    /// form's angles and flat crests and roots (rounds are not modelled), each tooth half a pitch wide at the pitch
    /// diameter. Its diameters are the family's basic dimensions ([`Thread::dimensions`]):
    ///
    /// - the 60 degree fastener threads (ISO metric, unified, STI) and the rounded V forms (Whitworth, BA, G, R, Rc,
    ///   Rp, Pg): the one basic profile both sides share (ISO 68-1, ASME B1.1, ISO 228-1, ISO 7-1), the external
    ///   root at the internal thread's minor diameter and the internal root at the major;
    /// - MJ, UNJ, trapezoidal and buttress threads: each side to its own root, the external thread's root diameter
    ///   and the internal thread's major diameter of the basic dimensions (ISO 2904's d3 and D4 with the crest
    ///   clearance; DIN 513's d3; the handbook's Ks and Dn for the inch buttress thread; the controlled root of MJ
    ///   and UNJ);
    /// - Acme and Stub Acme: the basic minor less, and the basic major plus, the handbook's clearance at those
    ///   diameters ([`acme::crest_clearance`]: 0.020 in for 10 threads per inch and coarser, 0.010 in finer);
    /// - NPT and NPTF: the basic form of height h = 0.8 p about the pitch diameter E1 at the hand-tight plane, the
    ///   taper's gauge plane, with the hand-tight engagement L1 as the gauge length and L2 as the thread length;
    ///   NPSM and NPSL the same form about the E1 of their size (they hang on the NPT basic dimensions), parallel;
    /// - R and Rc: ISO 7-1's diameters at the gauge plane, with its basic gauge length and its useful thread;
    /// - NPSH: the nipple's largest diameters outside and the coupling's basic ones inside;
    /// - the square thread: square flanks, half a pitch deep (its usual depth);
    /// - a custom thread: its profile's construction at its diameter and pitch, each side to its own root
    ///   ([`custom::basic`]): a V of ISO 68-1's construction at its angle (the external crest flat P/8 and root flat
    ///   P/4, 5H/8 deep), or the trapezoidal, Acme, buttress or square form as the families above build it.
    ///
    /// [`ThreadFailure::Invalid`] for the knuckle thread, whose round form is no polygon, and for a size so fine
    /// beside its clearances that the groove would have no root (an Acme size finer than about 140 threads per
    /// inch, where the 0.010 in clearance is deeper than the tooth leaves room for; a custom trapezoidal thread
    /// finer than about 0.22 mm, where the crest clearance of 0.15 mm is).
    pub fn groove(&self, side: Side) -> crate::Result<Groove> {
        let s = self.profile_section()?;
        let (flank_lo, flank_hi, p) = match side {
            Side::External => (s.flanks.0, s.flanks.1, s.external),
            Side::Internal => (s.flanks.1, s.flanks.0, s.internal),
        };
        let widen = det::tan(s.flanks.0.to_radians()) + det::tan(s.flanks.1.to_radians());
        // The tooth is half a pitch wide at the pitch diameter and narrows by `widen` per unit of radius towards
        // its crest.
        let crest_flat = s.pitch / 2.0 - (p.crest - p.pitch_diameter).abs() / 2.0 * widen;
        let root_flat = s.pitch - crest_flat - (p.crest - p.root).abs() / 2.0 * widen;
        let groove = Groove {
            flank_lo: flank_lo.to_radians(),
            flank_hi: flank_hi.to_radians(),
            crest_r: p.crest / 2.0,
            crest_flat,
            root_r: p.root / 2.0,
            basic_depth: (s.external.crest - s.internal.crest) / 2.0,
            internal: side == Side::Internal,
            taper: s.taper,
            gauge_length: s.gauge_length,
            thread_length: s.thread_length,
            pitch: s.pitch,
        };
        groove.checked(root_flat)
    }

    /// The groove a modelled thread of one side is cut with ([`Groove`], millimetres and radians), its face first
    /// set to the groove's crest diameter ([`Thread::modelled_crest_diameter`]).
    ///
    /// With no class, the basic groove ([`Thread::groove`]). With a class of the side ([`Thread::classes`]), the
    /// thread at the middle of the class's limits of size, with the basic groove's flanks:
    ///
    /// - its pitch diameter at the middle of the class's limits of it, the flanks moved so that the groove is as
    ///   wide there as the basic groove is at the basic pitch diameter (half a pitch: tooth and groove are equally
    ///   wide there);
    /// - its crest (a shaft's major diameter, a hole's minor) and its root (a shaft's minor diameter, a hole's
    ///   major) each at the middle of the class's limits of it;
    /// - a crest or root the class gives one limit of, or none, where the basic form puts it once moved with the
    ///   flanks (by as much as the pitch diameter moves from its basic size), but not past the one limit given. The
    ///   classes leave roots open on one side (6g gives a shaft only its largest minor diameter, D1 + es; 6H a hole
    ///   only its smallest major diameter, D), and the Whitworth classes leave a screw's major diameter open on
    ///   both. Left at its basic size, the root of a 6g shaft would lie past its limit, and the NPSL classes, whose
    ///   pitch diameters lie above the NPT pitch diameter E1 their basic form is drawn about, would make no groove.
    ///   A pitch diameter the class gives one limit of, or none, stays at its basic size, within the limit given.
    ///
    /// The flats of the crest and the root follow from those, and `basic_depth` is the depth of engagement with a
    /// basic mate: half the external crest diameter less the internal one, this side's at the middle of the class.
    /// An inch class's limits are taken times 25.4, unrounded, as [`Thread::dimensions_mm`] takes the basic
    /// dimensions. The class is the one given here, not one a designation writes ([`Reading::class`]).
    ///
    /// [`ThreadFailure::NotFound`] for a class the thread does not offer; [`ThreadFailure::Invalid`] for a class of
    /// the other side, for any class of a taper thread (R, Rc, NPT, NPTF: toleranced by gauging, it has no limits
    /// of size) and for a class whose middle would make no groove (no class of a catalogue thread does); and the
    /// refusals of [`Thread::groove`] (the knuckle thread).
    pub fn modelled_groove(&self, side: Side, class: Option<&Class>) -> crate::Result<Groove> {
        let Some(&class) = class else {
            return self.groove(side);
        };
        let invalid = |why: &'static str| SolidError::new(OP, ThreadFailure::Invalid { why });
        if !self.offers(class) {
            return Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "class of this catalogue thread",
                },
            ));
        }
        if class.side() != side {
            return Err(invalid("the class is for the other side of the thread"));
        }
        if self.form().taper.is_some() {
            return Err(invalid(
                "a taper thread is toleranced by gauging: a modelled one takes no class",
            ));
        }
        let made = self.limits(class)?;
        let basic = self.groove(side)?;
        let s = self.profile_section()?;
        let scale = match made.unit {
            Unit::Inch => MM_PER_INCH,
            Unit::Millimetre => 1.0,
        };
        let l = made.limits;
        let mm = |x: Option<f64>| x.map(|v| v * scale);
        // The side's basic diameters, and the class's limits of its crest and its root, (smallest, largest).
        let (p, crest_limits, root_limits) = match side {
            Side::External => (
                s.external,
                (mm(l.major_min), mm(l.major_max)),
                (mm(l.minor_min), mm(l.minor_max)),
            ),
            Side::Internal => (
                s.internal,
                (mm(l.minor_min), mm(l.minor_max)),
                (mm(l.major_min), mm(l.major_max)),
            ),
        };
        let pitch_diameter = placed((mm(l.pitch_min), mm(l.pitch_max)), p.pitch_diameter);
        // How far the flanks move: a crest or root the class leaves open moves with them.
        let moved = pitch_diameter - p.pitch_diameter;
        let crest = placed(crest_limits, p.crest + moved);
        let root = placed(root_limits, p.root + moved);
        // How far radius `r` lies from a crest at radius `crest_r` towards the root.
        let into = |crest_r: f64, r: f64| match side {
            Side::External => crest_r - r,
            Side::Internal => r - crest_r,
        };
        let widen = det::tan(basic.flank_lo) + det::tan(basic.flank_hi);
        // The basic tooth's width at the basic pitch diameter (half a pitch), which the modelled tooth has at the
        // class's: the groove is as wide there as the basic groove is at the basic one.
        let tooth = basic.crest_flat + into(basic.crest_r, p.pitch_diameter / 2.0) * widen;
        let crest_r = crest / 2.0;
        let crest_flat = tooth - into(crest_r, pitch_diameter / 2.0) * widen;
        let root_flat = s.pitch - crest_flat - into(crest_r, root / 2.0) * widen;
        let basic_depth = match side {
            Side::External => (crest - s.internal.crest) / 2.0,
            Side::Internal => (s.external.crest - crest) / 2.0,
        };
        let groove = Groove {
            crest_r,
            crest_flat,
            root_r: root / 2.0,
            basic_depth,
            ..basic
        };
        groove
            .checked(root_flat)
            .map_err(|_| invalid("the middle of the class would make no groove"))
    }

    /// The diameter the face of a modelled thread of one side is set to before its groove is cut, millimetres: the
    /// crest diameter of its groove ([`Thread::modelled_groove`]). With no class, the basic groove's: a shaft's
    /// basic major diameter, a hole's basic minor diameter, as [`Thread::groove`] takes them (a taper thread's at
    /// its gauge plane, where its face is a cone). With a class of the side, the middle of the class's limits of
    /// that diameter (where the class leaves it open, see [`Thread::modelled_groove`]). Refused as
    /// [`Thread::modelled_groove`] refuses.
    pub fn modelled_crest_diameter(&self, side: Side, class: Option<&Class>) -> crate::Result<f64> {
        self.modelled_groove(side, class).map(|g| 2.0 * g.crest_r)
    }

    /// The one drill to make a tapped hole of the thread with, millimetres. The first of:
    ///
    /// 1. the drill of the federal handbook H28's table A3.1 (classes 1B and 2B) that leaves nearest 75 per cent of
    ///    thread, the first the table lists on a tie (1/4-20 UNC: No. 7, 0.2010 in, 5.1054 mm);
    /// 2. ISO 2306's drill from its tables (M8: 6.8 mm; G 1/2: 19 mm; an R thread the drill of the Rp thread of its
    ///    size), the Pg rule's, or a custom thread's one drill, its internal thread's basic minor diameter to 0.001
    ///    mm ([`Thread::tap_drill`]);
    /// 3. for any other ISO metric size, ISO 2306's rule, the diameter less the pitch rounded to 0.1 mm from 0.5 mm
    ///    ([`tap_drills::iso_metric_drill`]: M60 54.5 mm, M7x0.9 6.1 mm);
    /// 4. else the internal thread's minor diameter, of its basic groove ([`Thread::groove`]), to 0.001 mm; a taper
    ///    thread's at its small end, where it is smallest: its thread length in from the gauge plane, as deep as the
    ///    external thread screws in (ISO 7-1's useful thread; NPT's L2: 1/2 NPT E1 - h - L2/16, 17.473 mm; Rc 1/2
    ///    18.631 - 13.2/16, 17.806 mm). The knuckle thread's, which has no groove, is its basic internal minor
    ///    diameter.
    pub fn default_tap_drill(&self) -> crate::Result<f64> {
        self.default_drill().map(|d| d.diameter_mm)
    }

    /// The one drill to make a tapped hole of the thread with ([`Thread::default_tap_drill`]), with the tap drill of
    /// [`Thread::tap_drill`] it is where it is one of them: a table's (the handbook's, ISO 2306's), the Pg rule's or
    /// a custom thread's basic minor diameter. None for ISO 2306's rule and for the internal thread's minor
    /// diameter, which no table gives.
    pub fn default_drill(&self) -> crate::Result<DefaultDrill> {
        let drills = self.tap_drill()?;
        let handbook = drills
            .iter()
            .filter(|d| d.from == TapDrillFrom::Table(tap_drills::Series::Handbook))
            .filter_map(|d| {
                let drill = d
                    .drill
                    .as_ref()
                    .filter(|x| x.class == tap_drills::Class::B1And2B)?;
                Some((drill.percent_of_thread?.abs_diff(75), d))
            })
            .min_by_key(|&(off, _)| off)
            .map(|(_, d)| d);
        let table = || {
            drills.iter().find(|d| match d.from {
                TapDrillFrom::Table(series) => series.iso_table().is_some(),
                TapDrillFrom::PgRule | TapDrillFrom::BasicMinor => true,
            })
        };
        if let Some(d) = handbook.or_else(table) {
            return Ok(DefaultDrill {
                diameter_mm: d.diameter_mm,
                drill: Some(d.clone()),
            });
        }
        let diameter_mm = self
            .iso_metric_rule()
            .map_or_else(|| self.minor_drill(), Ok)?;
        Ok(DefaultDrill {
            diameter_mm,
            drill: None,
        })
    }

    /// The drills a tapped hole of the thread accepts, (smallest, largest), millimetres, by its standard: the
    /// drilled hole is the internal thread's minor diameter. In an internal class whose limits give that diameter
    /// both ways, the class's limits of it (1/4-20 UNC in class 2B: 0.196 to 0.207 in, 4.9784 to 5.2578 mm, ASME
    /// B1.1; M8 in 6H: 6.647 to 6.912 mm, ISO 965-1); with no class, from the basic minor diameter to the tap drill
    /// ([`Thread::default_tap_drill`]), the two in order (M8: D1 = 8 - 1.082532 x 1.25 = 6.646835 mm, ISO 724, to
    /// ISO 2306's 6.8 mm; ISO 2306's Rp 1/2 drill, 18.5 mm, lies under its minor diameter, 18.631 mm); a taper
    /// thread, from its drill, its minor diameter at the small end, to its internal minor diameter at the gauge
    /// plane, the crest of its internal groove there ([`Thread::groove`]; Rc 1/2: 17.806 to 18.631 mm, ISO 7-1),
    /// the same in each internal class it has (it is toleranced by gauging and has no limits of size). The basic
    /// minor diameter is the basic dimensions' ([`Dimensions::minor_internal`]), else the crest of the internal
    /// groove, else the drill.
    ///
    /// [`ThreadFailure::Invalid`] for a class of the external thread; a class the thread does not take, a taper
    /// thread's as any other's, is refused as [`Thread::limits`] refuses it ([`ThreadFailure::NotFound`]); and the
    /// refusals of [`Thread::default_tap_drill`].
    pub fn tap_drill_range(&self, class: Option<&Class>) -> crate::Result<(f64, f64)> {
        if class.is_some_and(|c| c.side() != Side::Internal) {
            return Err(SolidError::new(
                OP,
                ThreadFailure::Invalid {
                    why: "a tapped hole's class is one of the internal thread",
                },
            ));
        }
        let drill = self.default_tap_drill()?;
        let ordered = |a: f64, b: f64| (a.min(b), a.max(b));
        if self.form().taper.is_some() {
            // Gauged, not toleranced by limits: a class it does not have is refused as `limits` refuses one, and
            // its own are not asked for the limits of size it has none of.
            if class.is_some_and(|&c| !self.offers(c)) {
                return Err(SolidError::new(
                    OP,
                    ThreadFailure::NotFound {
                        what: "class of this catalogue thread",
                    },
                ));
            }
            let minor = 2.0 * self.groove(Side::Internal)?.crest_r;
            return Ok(ordered(drill, minor));
        }
        if let Some(&class) = class {
            let l = self.limits(class)?.limits_mm;
            if let (Some(least), Some(most)) = (l.minor_min, l.minor_max) {
                return Ok((least, most));
            }
        }
        let minor = self
            .dimensions_mm()?
            .minor_internal
            .or_else(|| self.groove(Side::Internal).ok().map(|g| 2.0 * g.crest_r))
            .filter(|m| m.is_finite() && *m > 0.0)
            .unwrap_or(drill);
        Ok(ordered(minor, drill))
    }

    /// The internal thread's minor diameter a tapped hole is drilled to ([`Thread::drill_minor`]) to 0.001 mm: the
    /// last of [`Thread::default_tap_drill`]'s drills, and a custom thread's one drill ([`Thread::tap_drill`]).
    fn minor_drill(self) -> crate::Result<f64> {
        let minor = self.drill_minor()?;
        let drill = (minor * 1000.0).round() / 1000.0;
        if drill.is_finite() && drill > 0.0 {
            Ok(drill)
        } else {
            Err(SolidError::new(
                OP,
                ThreadFailure::Invalid {
                    why: "the tap drill would not be a diameter above zero",
                },
            ))
        }
    }

    /// ISO 2306's drill by its rule for an ISO metric thread (M, not MJ) of whole hundredths of a millimetre.
    fn iso_metric_rule(self) -> Option<f64> {
        match self.family {
            FamilyThread::Metric(m) if m.profile() == metric::Profile::M => {
                tap_drills::iso_metric_drill(m.diameter(), m.pitch()).ok()
            }
            FamilyThread::CameraFilter(t) => {
                tap_drills::iso_metric_drill(t.diameter(), t.pitch()).ok()
            }
            FamilyThread::Special(s) if s.item == Item::IsoMetricFine => {
                tap_drills::iso_metric_drill(s.major_value(), s.pitch_value()).ok()
            }
            _ => None,
        }
    }

    /// The internal minor diameter a tapped hole is drilled to when no table gives its drill, millimetres: the
    /// crest of the internal groove; for a taper thread at its small end, the thread length in from the gauge plane.
    fn drill_minor(self) -> crate::Result<f64> {
        if matches!(self.family, FamilyThread::Knuckle(_)) {
            return self
                .dimensions_mm()?
                .minor_internal
                .ok_or_else(|| SolidError::new(OP, ARITH));
        }
        let s = self.section()?;
        Ok(match (s.taper, s.thread_length) {
            (Some(taper), Some(length)) => s.internal.crest - length * taper,
            _ => s.internal.crest,
        })
    }

    /// Whether the standard's basic dimensions give each side its own root (MJ, UNJ, trapezoidal, buttress).
    fn own_roots(self) -> bool {
        match self.family {
            FamilyThread::Metric(t) => t.profile() == metric::Profile::Mj,
            FamilyThread::Unj(_) | FamilyThread::Trapezoidal(_) | FamilyThread::Buttress(_) => true,
            FamilyThread::Special(s) => matches!(
                s.item,
                Item::Mj | Item::Trapezoidal | Item::ButtressMetric | Item::ButtressInch
            ),
            _ => false,
        }
    }

    /// The Acme form's clearance at the external minor and the internal major diameter, inches; `None` for any
    /// other form.
    fn acme_clearance(self) -> Option<f64> {
        match self.family {
            FamilyThread::Acme(t) => Some(acme::crest_clearance(t.tpi())),
            FamilyThread::Special(s) if matches!(s.item, Item::Acme | Item::StubAcme) => {
                s.tpi_value().map(acme::crest_clearance)
            }
            _ => None,
        }
    }

    /// The diameters of the basic profile of each side, millimetres, with the pitch, the flanks and a taper's
    /// lengths ([`Thread::groove`] says which diameters each family gives).
    fn section(self) -> crate::Result<Section> {
        let form = self.form();
        let flanks = form.flanks.unwrap_or((0.0, 0.0));
        if matches!(self.family, FamilyThread::Knuckle(_)) {
            return Err(SolidError::new(
                OP,
                ThreadFailure::Invalid {
                    why: "a knuckle thread's round form is not a polygon",
                },
            ));
        }
        match self.family {
            FamilyThread::Pipe(t) if !t.series().is_iso() => {
                return american_section(t, flanks, form.taper);
            }
            FamilyThread::Hose(t) => return hose_section(t, flanks),
            FamilyThread::Square(t) => return Ok(square_section(t)),
            FamilyThread::Custom(t) => return custom_section(t, flanks),
            _ => {}
        }
        let d = self.dimensions_mm()?;
        let given = |v: Option<f64>| v.ok_or_else(|| SolidError::new(OP, ARITH));
        let (major, pitch_diameter, minor) =
            (d.major, given(d.pitch_diameter)?, given(d.minor_internal)?);
        let (root_external, major_internal) = if let Some(clear) = self.acme_clearance() {
            let clear = clear * MM_PER_INCH;
            (minor - clear, major + clear)
        } else if self.own_roots() {
            (given(d.root_external)?, d.major_internal.unwrap_or(major))
        } else {
            (minor, major)
        };
        let (gauge_length, thread_length) = match self.family {
            FamilyThread::Pipe(t) if t.series().is_taper() => {
                let tolerance = pipe::iso::taper(pipe::Series::R, t.size())?;
                (
                    tolerance.gauge_length.map(|g| g.nominal),
                    tolerance.useful_thread_min.map(|u| u.at_nominal),
                )
            }
            _ => (None, None),
        };
        Ok(Section {
            pitch: d.pitch,
            flanks,
            external: SideDiameters {
                crest: major,
                pitch_diameter,
                root: root_external,
            },
            internal: SideDiameters {
                crest: minor,
                pitch_diameter,
                root: major_internal,
            },
            taper: form.taper,
            gauge_length,
            thread_length,
        })
    }

    /// The section a model's groove is cut from ([`Thread::groove`], [`Thread::modelled_groove`]): the
    /// [`Thread::section`], but a thread of ISO 68-1's 60 degree basic profile (ISO metric and MJ, Unified and UNJ,
    /// STI) has its diameters hung from its standard's major diameter by the profile itself, H = √3/2 P exactly: the
    /// pitch diameter major - 3H/4 and the basic minor major - 5H/4, MJ's and UNJ's internal minor major - 9H/8 and
    /// external root major - 4H/3. The standards print these with six-place factors (0.649519 P, 1.082532 P,
    /// 0.974279 P, 1.154701 P), and every number the library gives keeps them as printed; the groove is the profile,
    /// within 5e-7 P of them. That rounding put a modelled fine thread on a large shaft (M44x1) on the edge of a
    /// boolean's check, which the exact profile clears, as the app's own grooves always did.
    fn profile_section(self) -> crate::Result<Section> {
        let s = self.section()?;
        let own_section = matches!(
            self.family,
            FamilyThread::Hose(_) | FamilyThread::Square(_) | FamilyThread::Custom(_)
        ) || matches!(self.family, FamilyThread::Pipe(t) if !t.series().is_iso());
        if own_section || self.form().profile != Profile::V || s.taper.is_some() {
            return Ok(s);
        }
        let h = s.pitch * 3f64.sqrt() / 2.0;
        let major = s.external.crest;
        let pitch_diameter = major - 3.0 * h / 4.0;
        let (minor, root) = if self.own_roots() {
            (major - 9.0 * h / 8.0, major - 4.0 * h / 3.0)
        } else {
            (major - 5.0 * h / 4.0, major - 5.0 * h / 4.0)
        };
        Ok(Section {
            external: SideDiameters {
                crest: major,
                pitch_diameter,
                root,
            },
            internal: SideDiameters {
                crest: minor,
                pitch_diameter,
                root: s.internal.root,
            },
            ..s
        })
    }
}

/// Millimetres in an inch.
const MM_PER_INCH: f64 = 25.4;

/// The diameters of one side's basic profile, millimetres: its crest, its pitch diameter (where tooth and groove
/// are each half a pitch wide) and its root.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SideDiameters {
    crest: f64,
    pitch_diameter: f64,
    root: f64,
}

/// A thread's basic profile on both sides, millimetres ([`Thread::groove`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Section {
    pitch: f64,
    /// The flank angles, degrees, the first towards the end the steep flank of the screw's teeth faces (a buttress
    /// thread's pressure flank).
    flanks: (f64, f64),
    external: SideDiameters,
    internal: SideDiameters,
    taper: Option<f64>,
    gauge_length: Option<f64>,
    thread_length: Option<f64>,
}

/// The basic profile of an American pipe thread: the form of height h = 0.8 p about the NPT pitch diameter E1 of
/// its size at the hand-tight plane (handbook H28 (1957) part II, table VII.2), with L1 and L2 for a taper thread.
fn american_section(
    t: pipe::Thread,
    flanks: (f64, f64),
    taper: Option<f64>,
) -> crate::Result<Section> {
    let pipe::Basic::American(b) = t.basic()? else {
        return Err(SolidError::new(OP, ARITH));
    };
    let mm = |x: f64| x * MM_PER_INCH;
    let (major, pitch_diameter, minor) = (mm(b.e1 + b.height), mm(b.e1), mm(b.e1 - b.height));
    let lengths = taper.map(|_| (mm(b.l1), mm(b.l2)));
    Ok(Section {
        pitch: mm(1.0 / b.tpi),
        flanks,
        external: SideDiameters {
            crest: major,
            pitch_diameter,
            root: minor,
        },
        internal: SideDiameters {
            crest: minor,
            pitch_diameter,
            root: major,
        },
        taper,
        gauge_length: lengths.map(|l| l.0),
        thread_length: lengths.map(|l| l.1),
    })
}

/// The basic profile of a hose coupling thread (NPSH): the nipple's largest diameters outside (handbook table X.1,
/// columns 8 to 10) and the coupling's basic ones inside (columns 11 to 13), the nipple's where the table has none.
fn hose_section(t: hose::Thread, flanks: (f64, f64)) -> crate::Result<Section> {
    let b = t.basic()?;
    let mm = |x: f64| x * MM_PER_INCH;
    let external = SideDiameters {
        crest: mm(b.major),
        pitch_diameter: mm(b.pitch_diameter),
        root: mm(b.minor),
    };
    let internal = match b.coupling_basic {
        Some((minor, pitch_diameter, major)) => SideDiameters {
            crest: mm(minor),
            pitch_diameter: mm(pitch_diameter),
            root: mm(major),
        },
        None => SideDiameters {
            crest: external.root,
            pitch_diameter: external.pitch_diameter,
            root: external.crest,
        },
    };
    Ok(Section {
        pitch: mm(b.pitch),
        flanks,
        external,
        internal,
        taper: None,
        gauge_length: None,
        thread_length: None,
    })
}

/// The basic profile of the square thread: square flanks, half a pitch deep ([`square::Thread::usual_depth_mm`]).
fn square_section(t: square::Thread) -> Section {
    let (d, depth) = (t.diameter_mm(), t.usual_depth_mm());
    Section {
        pitch: t.pitch_mm(),
        flanks: (0.0, 0.0),
        external: SideDiameters {
            crest: d,
            pitch_diameter: d - depth,
            root: d - 2.0 * depth,
        },
        internal: SideDiameters {
            crest: d - 2.0 * depth,
            pitch_diameter: d - depth,
            root: d,
        },
        taper: None,
        gauge_length: None,
        thread_length: None,
    }
}

/// The basic profile of a custom thread: its profile's construction at its diameter and pitch
/// ([`custom::basic`]), each side to its own root, the external thread's root diameter and the internal thread's
/// major diameter, with the profile's flanks.
fn custom_section(t: custom::Thread, flanks: (f64, f64)) -> crate::Result<Section> {
    let b = t.basic()?;
    Ok(Section {
        pitch: b.pitch,
        flanks,
        external: SideDiameters {
            crest: b.major,
            pitch_diameter: b.pitch_diameter,
            root: b.minor_external,
        },
        internal: SideDiameters {
            crest: b.minor_internal,
            pitch_diameter: b.pitch_diameter,
            root: b.major_internal,
        },
        taper: None,
        gauge_length: None,
        thread_length: None,
    })
}

/// The form of a custom thread of this profile: the kind of the family whose form it is (a V, the trapezoidal kind
/// for `Tr` and `Acme`, the buttress kind for `S` and `Butt`, square), the profile's flanks, no taper.
fn custom_form(profile: custom::Profile) -> Form {
    let kind = match profile {
        custom::Profile::V(_) => Profile::V,
        custom::Profile::Trapezoidal | custom::Profile::Acme => Profile::Trapezoidal,
        custom::Profile::MetricButtress | custom::Profile::InchButtress => Profile::Buttress,
        custom::Profile::Square => Profile::Square,
    };
    Form {
        profile: kind,
        flanks: profile.flanks(),
        taper: None,
    }
}

/// The basic groove of one side of a thread ([`Thread::groove`]), or a modelled thread's in a tolerance class
/// ([`Thread::modelled_groove`]): the space between its teeth in an axial half-plane, radii from the axis, in
/// millimetres and angles in radians. With the screw's steep flank towards +z (the end its axis points to), an
/// external groove's -z wall and an internal groove's +z wall are the steep flank (a buttress thread's pressure
/// flank); swap the two angles for the steep flank towards -z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Groove {
    /// The angle of the groove's wall towards -z from the radial direction, radians.
    pub flank_lo: f64,
    /// The angle of the groove's wall towards +z from the radial direction, radians.
    pub flank_hi: f64,
    /// The radius of the teeth's crest: the major radius (external), the minor radius (internal).
    pub crest_r: f64,
    /// The axial width of a tooth at its crest.
    pub crest_flat: f64,
    /// The radius of the groove's root: the external thread's minor radius, the internal thread's major.
    pub root_r: f64,
    /// The basic depth of engagement: half the external crest diameter less the internal one (of a modelled thread
    /// in a class, [`Thread::modelled_groove`], this side's crest at the middle of the class and its mate's basic).
    pub basic_depth: f64,
    /// An internal thread's groove (a nut's, a tapped hole's): its teeth's crests towards the axis.
    pub internal: bool,
    /// A taper thread's taper on the diameter (1/16 for R, Rc, NPT and NPTF), `None` for a parallel thread. A taper
    /// thread's radii are those at its gauge plane (ISO 7-1's gauge plane, the hand-tight plane of NPT and NPTF),
    /// the diameters growing towards the large end.
    pub taper: Option<f64>,
    /// A taper thread's gauge length: from the small end of the external thread to the gauge plane (ISO 7-1's basic
    /// gauge length, the hand-tight engagement L1 of NPT and NPTF). The internal thread has its gauge plane at its
    /// face.
    pub gauge_length: Option<f64>,
    /// A taper thread's external thread length from its small end: ISO 7-1's useful thread for the basic gauge
    /// length, the effective thread length L2 of NPT and NPTF.
    pub thread_length: Option<f64>,
    /// The thread's pitch: the axial length of one tooth and one groove, so that the groove is whole on its own.
    pub pitch: f64,
}

impl Groove {
    /// The groove's axial width at radius `r`: the pitch less the tooth's width there. A radius past the crest, in
    /// the air the groove reaches into, gives the width its flanks would have there.
    pub fn width(&self, r: f64) -> f64 {
        // How far `r` lies from the crest towards the root (negative past the crest).
        let into = if self.internal {
            r - self.crest_r
        } else {
            self.crest_r - r
        };
        self.pitch - self.crest_flat - into * (det::tan(self.flank_lo) + det::tan(self.flank_hi))
    }

    /// The groove's (-z, +z) extents at radius `r`, its root flat centred on z = 0.
    pub fn extents(&self, r: f64) -> (f64, f64) {
        let root = self.width(self.root_r) / 2.0;
        let d = (r - self.root_r).abs();
        (
            root + d * det::tan(self.flank_lo),
            root + d * det::tan(self.flank_hi),
        )
    }

    /// The major radius: an external groove's crest, an internal one's root.
    pub fn major_r(&self) -> f64 {
        if self.internal {
            self.root_r
        } else {
            self.crest_r
        }
    }

    /// The same groove where the thread's major diameter is `major_diameter`: every radius moved by as much as the
    /// major radius moves (a taper thread's groove along its cone).
    #[must_use]
    pub fn at_major(&self, major_diameter: f64) -> Groove {
        let by = major_diameter / 2.0 - self.major_r();
        Groove {
            crest_r: self.crest_r + by,
            root_r: self.root_r + by,
            ..*self
        }
    }

    /// The major diameter where a thread of this groove starts at its free end: a taper external thread's at its
    /// small end, its gauge length before the gauge plane (NPT: E0 + h, handbook H28 table VII.2); an internal
    /// one's, at its face, and a parallel thread's, the groove's own.
    pub fn start_major(&self) -> f64 {
        let shorter = if self.internal {
            0.0
        } else {
            self.taper.unwrap_or(0.0) * self.gauge_length.unwrap_or(0.0)
        };
        2.0 * self.major_r() - shorter
    }

    /// How far a cutting section reaches past the face or the crest into the air, millimetres: 0.05 P out from an
    /// external thread and 0.1 P in from an internal one, as the app's grooves have always reached, but never more
    /// than half the distance past the crest at which the groove would meet its neighbouring turn,
    /// `crest_flat / (2 (tan flank_lo + tan flank_hi))`. ISO 68-1's profile allows P/8 / (4 tan 30 degrees) =
    /// 0.054 P outside and P/4 / (4 tan 30 degrees) = 0.108 P inside, so an ISO thread takes the whole 0.05 P or
    /// 0.1 P; a narrower crest takes less (a 90 degree V's P/32). Parallel flanks never meet (the square thread):
    /// the whole 0.05 P or 0.1 P. A parallel section in a hole reaches no more than half the way to the axis
    /// ([`Groove::section`]).
    pub fn reach(&self) -> f64 {
        let usual = if self.internal { 0.1 } else { 0.05 } * self.pitch;
        let widen = det::tan(self.flank_lo) + det::tan(self.flank_hi);
        if widen > 0.0 {
            usual.min(self.crest_flat / (2.0 * widen))
        } else {
            usual
        }
    }

    /// The section a screw sweep carries to cut the groove from a face of radius `face_r`, millimetres: its points
    /// as (radius, axial position), the groove's root flat centred on z = 0 and its walls the groove's flanks, in
    /// the order the inner radius at -z, the outer at -z, the outer at +z, the inner at +z; and its axial width
    /// at its outermost radius into the air (its largest outside, its smallest inside). Where that width reaches a
    /// pitch, the turns of the groove would meet.
    ///
    /// A parallel groove's section is the groove from its root out to the face or its crest, whichever lies further
    /// into the air (out from a shaft, in towards a hole's axis), and on by its reach ([`Groove::reach`]), so that
    /// the cut leaves no skin of the face. In a hole it goes on by no more than half the way to the axis, which keeps
    /// the section off the axis in a hole of under two reaches' radius (`Custom Square1.125x1`'s minor radius,
    /// 0.0625 mm, against its reach of 0.1 mm). A taper groove's reaches past its crest by its reach, its edge on the
    /// cone whose radius changes by half the taper per unit of length along +z, as the groove's radii do along its
    /// thread; the crest cone at the standard's crest diameter then forms the crest. Its diameters grow towards +z
    /// for a positive taper, so a thread whose diameters grow towards -z of the section is cut with the groove's
    /// taper negated.
    pub fn section(&self, face_r: f64) -> (Vec<[f64; 2]>, f64) {
        let (tl, th) = (det::tan(self.flank_lo), det::tan(self.flank_hi));
        let reach = self.reach();
        if let Some(taper) = self.taper {
            // The depth from the root out towards the crest along the edge, dc + q z, meets the flanks z = -(h + d
            // tl) and z = h + d th.
            let o = if self.internal { -1.0 } else { 1.0 };
            let q = o * taper / 2.0;
            let h = self.width(self.root_r) / 2.0;
            let dc = o * (self.crest_r - self.root_r) + reach;
            let z_lo = -(h + dc * tl) / (1.0 + q * tl);
            let z_hi = (h + dc * th) / (1.0 - q * th);
            let r = |z: f64| self.root_r + o * (dc + q * z);
            let (root_lo, root_hi) = ([self.root_r, -h], [self.root_r, h]);
            let (edge_lo, edge_hi) = ([r(z_lo), z_lo], [r(z_hi), z_hi]);
            let points = if self.internal {
                vec![edge_lo, root_lo, root_hi, edge_hi]
            } else {
                vec![root_lo, edge_lo, edge_hi, root_hi]
            };
            return (points, z_hi - z_lo);
        }
        let (r0, r1) = if self.internal {
            // In by the reach, but never more than half the way to the axis.
            let inner = face_r.min(self.crest_r);
            ((inner - reach).max(inner / 2.0), self.root_r)
        } else {
            (self.root_r, face_r.max(self.crest_r) + reach)
        };
        let ((lo0, hi0), (lo1, hi1)) = (self.extents(r0), self.extents(r1));
        let wide = self.width(if self.internal { r0 } else { r1 });
        (vec![[r0, -lo0], [r1, -lo1], [r1, hi1], [r0, hi0]], wide)
    }

    /// The groove when it is one: every number finite, the radii, the depth and the pitch above zero, the root
    /// beyond the crest away from the teeth, the crest flat above zero and the groove's root (`root_flat` wide) not
    /// negative.
    fn checked(self, root_flat: f64) -> crate::Result<Groove> {
        let numbers = [
            self.flank_lo,
            self.flank_hi,
            self.crest_r,
            self.crest_flat,
            self.root_r,
            self.basic_depth,
            self.pitch,
            root_flat,
        ];
        let deeper = if self.internal {
            self.root_r > self.crest_r
        } else {
            self.root_r < self.crest_r
        };
        let ok = numbers.iter().all(|x| x.is_finite())
            && self.crest_r > 0.0
            && self.root_r > 0.0
            && self.basic_depth > 0.0
            && self.crest_flat > 0.0
            && self.pitch > 0.0
            && root_flat >= 0.0
            && deeper;
        if ok {
            Ok(self)
        } else {
            Err(SolidError::new(
                OP,
                ThreadFailure::Invalid {
                    why: "the thread's basic groove would not be a groove: the pitch is too fine for its clearances",
                },
            ))
        }
    }
}

/// A diameter of a modelled thread in a class ([`Thread::modelled_groove`]), millimetres: the middle of the class's
/// limits of it, `(smallest, largest)`, where both are given; else `moved`, where the basic form puts it once moved
/// with the flanks, but not past the one limit given.
fn placed(limits: (Option<f64>, Option<f64>), moved: f64) -> f64 {
    match limits {
        (Some(least), Some(most)) => (least + most) / 2.0,
        (Some(least), None) => moved.max(least),
        (None, Some(most)) => moved.min(most),
        (None, None) => moved,
    }
}

/// The basic dimensions of a unified thread or a special thread UNS (see [`Dimensions`]).
fn unified_dimensions(b: unified::Basic, unit: Unit) -> Dimensions {
    Dimensions {
        tpi: Some(b.tpi),
        pitch_diameter: Some(b.pitch_diameter),
        minor_internal: Some(b.minor_internal),
        root_external: Some(b.minor_external),
        ..Dimensions::new(unit, b.major, b.pitch)
    }
}

/// The basic dimensions of an ISO metric or MJ thread (see [`Dimensions`]).
fn metric_dimensions(b: metric::Basic, unit: Unit) -> Dimensions {
    Dimensions {
        pitch_diameter: Some(b.pitch_diameter),
        minor_internal: Some(b.minor_internal),
        root_external: Some(b.minor_external),
        root_radius: b.root_radius,
        ..Dimensions::new(unit, b.major, b.pitch)
    }
}

/// The basic dimensions of an Acme or Stub Acme thread (see [`Dimensions`]).
fn acme_dimensions(b: acme::Basic, unit: Unit) -> Dimensions {
    Dimensions {
        pitch_diameter: Some(b.pitch_diameter),
        minor_internal: Some(b.minor),
        root_external: Some(b.minor),
        thread_height: Some(b.height),
        ..Dimensions::new(unit, b.major, b.pitch)
    }
}

/// The basic dimensions of an inch or metric buttress thread (see [`Dimensions`]).
fn buttress_dimensions(b: buttress::Basic, unit: Unit) -> Dimensions {
    Dimensions {
        pitch_diameter: Some(b.pitch_diameter),
        minor_internal: Some(b.minor_internal),
        root_external: Some(b.minor_external),
        major_internal: b.major_internal,
        thread_height: Some(b.thread_height),
        ..Dimensions::new(unit, b.major, b.pitch)
    }
}

/// The basic dimensions of a trapezoidal thread (see [`Dimensions`]).
fn trapezoidal_dimensions(b: trapezoidal::Basic, unit: Unit) -> Dimensions {
    Dimensions {
        pitch_diameter: Some(b.pitch_diameter),
        minor_internal: Some(b.minor_internal),
        root_external: Some(b.minor_external),
        major_internal: Some(b.major_internal),
        crest_clearance: Some(b.crest_clearance),
        ..Dimensions::new(unit, b.major, b.pitch)
    }
}

/// The basic dimensions of a custom thread (see [`Dimensions`]): the internal major diameter where the profile puts
/// it above the major diameter.
fn custom_dimensions(b: custom::Basic, unit: Unit) -> Dimensions {
    Dimensions {
        pitch_diameter: Some(b.pitch_diameter),
        minor_internal: Some(b.minor_internal),
        root_external: Some(b.minor_external),
        major_internal: (b.major_internal > b.major).then_some(b.major_internal),
        thread_height: Some(b.thread_height),
        crest_clearance: b.crest_clearance,
        ..Dimensions::new(unit, b.major, b.pitch)
    }
}

/// The dimensions of a pipe thread (see [`Dimensions`]).
fn pipe_dimensions(t: pipe::Thread, unit: Unit) -> crate::Result<Dimensions> {
    match t.series() {
        pipe::Series::Npsm | pipe::Series::Npsl => {
            let class = if t.series() == pipe::Series::Npsm {
                pipe::Class::A2
            } else {
                pipe::Class::External
            };
            let l = t.limits(class)?.limits;
            let major = l.major_max.ok_or_else(|| SolidError::new(OP, ARITH))?;
            let tpi = t.tpi();
            Ok(Dimensions {
                pitch_diameter: l.pitch_max,
                ..Dimensions::new(unit, major, 1.0 / tpi)
            })
        }
        _ => match t.basic()? {
            pipe::Basic::Iso(b) => Ok(Dimensions {
                pitch_diameter: Some(b.pitch_diameter),
                minor_internal: Some(b.minor),
                root_external: Some(b.minor),
                thread_height: Some(b.height),
                ..Dimensions::new(unit, b.major, b.pitch_exact)
            }),
            pipe::Basic::American(b) => Ok(Dimensions {
                thread_height: Some(b.height),
                pitch_diameter_at_small_end: Some(b.e0),
                effective_thread_length: Some(b.l2),
                ..Dimensions::new(unit, b.outside_diameter, 1.0 / b.tpi)
            }),
        },
    }
}

impl fmt::Display for Thread {
    /// The designation ([`Thread::designation`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.designation())
    }
}

impl From<Thread> for FamilyThread {
    fn from(t: Thread) -> FamilyThread {
        t.family
    }
}

impl TryFrom<FamilyThread> for Thread {
    type Error = SolidError;

    /// The catalogue thread of a family's thread; `NotFound` when the catalogue does not list it.
    fn try_from(family: FamilyThread) -> crate::Result<Thread> {
        let missing = || {
            SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "thread in the catalogue",
                },
            )
        };
        let item = family.candidate_item().ok_or_else(missing)?;
        if item.family_threads().contains(&family) {
            Ok(Thread { family, item })
        } else {
            Err(missing())
        }
    }
}

macro_rules! family_conversions {
    ($($variant:ident: $module:ident),* $(,)?) => {
        $(
            impl TryFrom<$module::Thread> for Thread {
                type Error = SolidError;

                /// The catalogue thread of the family's thread; `NotFound` when the catalogue does not list it.
                fn try_from(t: $module::Thread) -> crate::Result<Thread> {
                    Thread::try_from(FamilyThread::$variant(t))
                }
            }

            impl TryFrom<Thread> for $module::Thread {
                type Error = SolidError;

                /// The family's thread of a catalogue thread; `NotFound` for a thread of another family.
                fn try_from(t: Thread) -> crate::Result<$module::Thread> {
                    match t.family {
                        FamilyThread::$variant(x) => Ok(x),
                        _ => Err(SolidError::new(
                            OP,
                            ThreadFailure::NotFound { what: concat!(stringify!($module), " thread") },
                        )),
                    }
                }
            }
        )*
    };
}

family_conversions!(
    Acme: acme,
    Buttress: buttress,
    CameraFilter: camera_filter,
    Hose: hose,
    Knuckle: knuckle,
    Metric: metric,
    Pg: pg,
    Pipe: pipe,
    Square: square,
    Sti: sti,
    Trapezoidal: trapezoidal,
    Unified: unified,
    Unj: unj,
    Whitworth: whitworth,
);

impl From<custom::Thread> for Thread {
    /// The catalogue thread of a custom thread: a thread of [`Item::Custom`], which the catalogue never lists (so
    /// `Thread::try_from` its [`FamilyThread`] refuses it, as it refuses every thread off the catalogue's lists).
    fn from(t: custom::Thread) -> Thread {
        Thread {
            family: FamilyThread::Custom(t),
            item: Item::Custom,
        }
    }
}

impl TryFrom<Thread> for custom::Thread {
    type Error = SolidError;

    /// The custom thread of a catalogue thread; `NotFound` for a thread of another family.
    fn try_from(t: Thread) -> crate::Result<custom::Thread> {
        match t.family {
            FamilyThread::Custom(x) => Ok(x),
            _ => Err(SolidError::new(
                OP,
                ThreadFailure::NotFound {
                    what: "custom thread",
                },
            )),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Finding threads
// ---------------------------------------------------------------------------------------------------------------

/// Every thread of the catalogue (2,204), in its order: [`Item::threads`] of every item of [`Item::ALL`].
pub fn all() -> Vec<Thread> {
    Item::ALL.into_iter().flat_map(Item::threads).collect()
}

/// The longest designation [`read`] and [`find`] read, in bytes; longer text is `NotFound` at once.
pub const MAX_DESIGNATION_BYTES: usize = 64;

/// Each family's reading of a designation, in the order [`read`] tries them first.
const READERS: [fn(&str) -> Option<FamilyThread>; 14] = [
    |s| {
        metric::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Metric)
    },
    |s| {
        camera_filter::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::CameraFilter)
    },
    |s| {
        unified::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Unified)
    },
    |s| unj::Thread::from_designation(s).ok().map(FamilyThread::Unj),
    |s| {
        pipe::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Pipe)
    },
    |s| {
        hose::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Hose)
    },
    |s| pg::Thread::from_designation(s).ok().map(FamilyThread::Pg),
    |s| {
        acme::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Acme)
    },
    |s| {
        trapezoidal::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Trapezoidal)
    },
    |s| {
        square::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Square)
    },
    |s| {
        buttress::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Buttress)
    },
    |s| {
        whitworth::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Whitworth)
    },
    |s| {
        knuckle::Thread::from_designation(s)
            .ok()
            .map(FamilyThread::Knuckle)
    },
    // The STI family reads a text only when it ends in `STI`, so a plain metric or unified designation (`M8x1`,
    // `1/4-20`) is never an insert's hole.
    |s| sti::Thread::from_designation(s).ok().map(FamilyThread::Sti),
];

/// Every catalogue thread some family reads the text as (the test checks that no catalogue designation is read
/// two ways).
#[cfg(test)]
pub(crate) fn readings(designation: &str) -> Vec<Thread> {
    if designation.len() > MAX_DESIGNATION_BYTES {
        return Vec::new();
    }
    READERS
        .iter()
        .filter_map(|read| read(designation))
        .filter_map(|f| Thread::try_from(f).ok())
        .collect()
}

/// A designation as [`read`] reads it: its thread, and what it says besides the size.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Reading {
    /// The thread.
    pub thread: Thread,
    /// The number of starts the designation gives by its lead, 1 to 8: 2 for `M16xPh3P1.5` (lead 3, pitch 1.5,
    /// ISO 965-1) and `Tr 40x14(P7)` (lead 14, pitch 7, ISO 2903); 1 for a designation that gives no lead.
    pub starts: u8,
    /// Whether the designation ends in `LH`, a left-hand thread (`M8x1-LH`, `Tr 40x7LH`, `1/4-20 UNC-2A-LH`).
    pub left_hand: bool,
    /// The tolerance class written after the size, as the thread's classes name it: `2A` of `1/4-20 UNC-2A`, `6g` of
    /// `M8x1-6g`, `2G` of `1/2-10 ACME-2G`, `2` of `2.5-8 BUTT-2A`, `A` of `G 1/2 A`; `None` where the designation
    /// writes none. A name only: on which side the thread has it is for [`Thread::classes`] to say.
    pub class: Option<String>,
}

/// A thread a designation names by a spelling the families' own readers do not take, with its starts and class.
struct Spelled {
    thread: Thread,
    starts: u8,
    class: Option<String>,
}

/// The readers of the spellings the families' own readers do not take, in the order [`read`] tries them. Each
/// gives `None` for a text that is not its spelling, so the next is tried, and the family's refusal for a text
/// that is its spelling but names no thread (a lead that is no whole number of pitches, a pitch too coarse).
/// A reader of one family's spellings: the thread a text names, None where the text is not of the
/// family, or the family's refusal.
type Speller = fn(&str) -> Option<crate::Result<Spelled>>;

const SPELLINGS: [Speller; 8] = [
    pipe_spelled,
    metric_spelled,
    unified_spelled,
    |s| plan_spelled(s, Item::Trapezoidal),
    |s| plan_spelled(s, Item::ButtressMetric),
    acme_spelled,
    buttress_spelled,
    custom_spelled,
];

/// The thread a designation names, with what it says besides its size. A designation is read in three steps (the
/// module doc, "Reading a designation"): the first step that gives a thread gives the answer.
///
/// 1. Each family reads the text in turn (metric, unified, UNJ, pipe, hose, Pg, Acme, trapezoidal, square,
///    buttress, Whitworth, knuckle, STI) and the first reading the catalogue lists is the answer: the catalogue's
///    own spelling (`M1`, `1 1/8-7 UNC`, `MJ1,6 x 0,35`, `.5-14NPSH`, `25BA`, `Rd 8 x 1/10`) or any spelling the
///    thread's family accepts (`M8x1.25`, `1-1/8-7 UNC`, `MJ1.6x0.35`); no catalogue designation has two (the
///    catalogue test, `threads/tests/catalogue.rs`). A text is read as an STI thread only when it contains `STI`
///    (the STI family itself also reads `M8x1` and `1/4-20` as insert holes).
/// 2. The pipe threads in any case and spacing, Rc and Rp among them, and an inch buttress size off the handbook's
///    preferred series.
/// 3. The spellings of the thread and hole tools, of a catalogue thread or of a size off the catalogue's lists
///    ([`Special`]), and a custom thread, `Custom <d>x<P>x<angle>` or `Custom <symbol><d>x<P>`
///    ([`custom::Thread::from_designation`]).
///
/// Each en dash is read as a hyphen first: ISO 965-1 writes a class after a dash, which typeset text gives as an en
/// dash (`M20 × 2 – 5H`). A trailing `LH` is then read and taken off ([`Reading::left_hand`]). Text longer than
/// [`MAX_DESIGNATION_BYTES`] and text no step reads give `NotFound`; a text a step reads that names no thread gives
/// that step's refusal (`M16xPh4P1.5`: a lead that is no whole number of pitches; `M5.5`: no coarse pitch;
/// `Custom 10x1.5x19`: a V's angle below 20 degrees). [`read_as_written`] also refuses what a designation writes
/// that its standard does not.
pub fn read(designation: &str) -> crate::Result<Reading> {
    let not_found = || {
        SolidError::new(
            OP,
            ThreadFailure::NotFound {
                what: "catalogue thread of that designation",
            },
        )
    };
    // However many en dashes it has, a text this long is too long once each is a hyphen.
    if designation.len() > MAX_DESIGNATION_BYTES.saturating_mul(EN_DASH.len_utf8()) {
        return Err(not_found());
    }
    let dashed = designation.replace(EN_DASH, "-");
    if dashed.len() > MAX_DESIGNATION_BYTES {
        return Err(not_found());
    }
    let (text, left_hand) = without_hand(&dashed);
    for reader in READERS {
        if let Some(thread) = reader(text).and_then(|f| Thread::try_from(f).ok()) {
            return Ok(Reading {
                thread,
                starts: 1,
                left_hand,
                class: None,
            });
        }
    }
    for spelling in SPELLINGS {
        if let Some(found) = spelling(text) {
            let s = found?;
            return Ok(Reading {
                thread: s.thread,
                starts: s.starts,
                left_hand,
                class: s.class,
            });
        }
    }
    Err(not_found())
}

/// The thread a designation names ([`read`], without what it says besides the size): a catalogue thread by the
/// catalogue's own spelling (`M1`, `1 1/8-7 UNC`, `MJ1,6 x 0,35`, `.5-14NPSH`, `25BA`, `Rd 8 x 1/10`) or any
/// spelling its family accepts (`M8x1.25`, `1-1/8-7 UNC`, `MJ1.6x0.35`); an internal pipe thread (`Rc 1/2`,
/// `Rp 1/2`); or a size its family's rule works out (`M7x0.9`, `1/4-21 UNC`, `Tr 25x5`).
pub fn find(designation: &str) -> crate::Result<Thread> {
    read(designation).map(|r| r.thread)
}

/// The dash ISO 965-1 writes before a class, as typeset text gives it: the en dash, U+2013, which [`read`] reads as
/// a hyphen.
const EN_DASH: char = '\u{2013}';

/// Why [`read_as_written`] refuses a designation: [`read`]'s refusal of its text, or what the text writes that its
/// standard does not, which [`read`] reads all the same.
#[derive(Clone, Debug, PartialEq)]
pub enum Misread {
    /// [`read`]'s refusal of the text.
    Refused(SolidError),
    /// An ISO metric size followed by a hyphen and an end shaped as a tolerance class (a grade and a letter, once
    /// or twice: `M8-5g`, `M8-6d`) that is no class of ISO 965-1, which gives an external thread's pitch diameter
    /// grades 3 to 9 and crest grades 4, 6 and 8 in positions e, f, g and h, and an internal thread's grades 4 to 8
    /// in positions G and H: the end as written.
    NotAClass(String),
    /// An ISO metric class written the same for both diameters (`M8-6g6g`), which ISO 965-1 writes once (`6g`):
    /// the class as written.
    RepeatedClass(String),
    /// A unified callout whose symbol (`UNC`, `UNF` or `UNEF`) names another series than the one its size and
    /// pitch stand in: `1/4-20 UNF` (ASME B1.1's UNF 1/4 in size has 28 threads per inch; 1/4-20 is UNC's).
    SymbolMismatch {
        /// The item the symbol names.
        named: Item,
        /// The thread the size and pitch name.
        found: Thread,
    },
}

/// The thread a designation names as its standard writes it: [`read`]'s reading of the text (its spaces trimmed),
/// refused ([`Misread`]) where the text writes what the standards do not: an ISO metric size followed by an end
/// shaped as a class that is no class of ISO 965-1 ([`Misread::NotAClass`]: `M8-5g`, where [`read`] reads no
/// thread); a unified callout whose symbol names another series than its size and pitch stand in
/// ([`Misread::SymbolMismatch`]: `1/4-20 UNF`, which [`read`] reads as `1/4-20 UNC`; `1/4-21 UNC`, which it reads as
/// the special thread `1/4-21 UNS`); and an ISO metric class written the same for both diameters
/// ([`Misread::RepeatedClass`]: `M8-6g6g`, which [`read`] reads as class `6g`). The checks are made in that order
/// on the callout as [`read`] reads it, each en dash a hyphen and a trailing `LH` taken off (`1/4-20 UNF -LH` and
/// `M8-6g6g-LH` are refused as `1/4-20 UNF` and `M8-6g6g` are; a reading keeps its hand, [`Reading::left_hand`]):
/// each on its text after the last hyphen (a class) or its last word (a unified symbol, before a class's hyphen);
/// the symbol `UN` and the special series' `UNS` name no series of their own.
pub fn read_as_written(designation: &str) -> Result<Reading, Misread> {
    let text = designation.trim();
    // The callout the checks look at, as `read` reads it: each en dash a hyphen, a trailing `LH` taken off.
    let dashed = text.replace(EN_DASH, "-");
    let (callout, _) = without_hand(&dashed);
    let reading = match read(text) {
        Ok(reading) => reading,
        Err(refused) => {
            return Err(not_a_class(callout).map_or(Misread::Refused(refused), Misread::NotAClass));
        }
    };
    if let Some(named) = unified_symbol(callout).filter(|&named| named != reading.thread.item()) {
        return Err(Misread::SymbolMismatch {
            named,
            found: reading.thread,
        });
    }
    if let Some(class) = repeated_class(callout, reading.thread) {
        return Err(Misread::RepeatedClass(class));
    }
    Ok(reading)
}

/// The ISO metric series (coarse, fine, and camera filter), whose classes are ISO 965-1's.
fn is_iso_metric(item: Item) -> bool {
    matches!(
        item,
        Item::IsoMetricCoarse | Item::IsoMetricFine | Item::CameraFilter
    )
}

/// The end of an ISO metric designation shaped as a tolerance class that is none ([`Misread::NotAClass`]): the text
/// after the callout's last hyphen, its spaces trimmed, is a grade and a letter once or twice (`5g`, `6d6d`) and
/// the text before it a size [`read`] reads as an ISO metric coarse or fine thread. `None` for any other text. The
/// callout is the text as [`read`] reads it, each en dash a hyphen and its hand taken off ([`read_as_written`]).
fn not_a_class(callout: &str) -> Option<String> {
    let (size, class) = callout.rsplit_once('-')?;
    let class = class.trim();
    let shaped = |grade: u8, letter: u8| grade.is_ascii_digit() && letter.is_ascii_alphabetic();
    let class_shaped = match *class.as_bytes() {
        [g, l] => shaped(g, l),
        [g1, l1, g2, l2] => shaped(g1, l1) && shaped(g2, l2),
        _ => false,
    };
    let iso_metric = || {
        read(size.trim())
            .is_ok_and(|r| is_iso_metric(r.thread.item()) && r.thread.dimensions().is_ok())
    };
    (class_shaped && iso_metric()).then(|| class.to_string())
}

/// An ISO metric class written the same for both diameters ([`Misread::RepeatedClass`]): the thread is of the ISO
/// metric coarse or fine series and the text after the callout's last hyphen (the text as [`read`] reads it, its
/// hand taken off: [`read_as_written`]), its spaces trimmed, is a grade and a letter twice over (`6g6g`). `None`
/// for any other designation.
fn repeated_class(callout: &str, thread: Thread) -> Option<String> {
    if !is_iso_metric(thread.item()) {
        return None;
    }
    let (_, class) = callout.rsplit_once('-')?;
    let class = class.trim();
    match *class.as_bytes() {
        [g1, l1, g2, l2]
            if g1 == g2 && l1 == l2 && g1.is_ascii_digit() && l1.is_ascii_alphabetic() =>
        {
            Some(class.to_string())
        }
        _ => None,
    }
}

/// The item a unified callout's symbol names ([`Misread::SymbolMismatch`]): its last word up to a class's hyphen,
/// `UNC`, `UNF` or `UNEF` in any case, of the callout as [`read`] reads it, its hand taken off
/// ([`read_as_written`]). `None` for any other text.
fn unified_symbol(callout: &str) -> Option<Item> {
    let word = callout.split_whitespace().next_back().unwrap_or_default();
    let symbol = word.split('-').next().unwrap_or_default();
    match symbol.to_ascii_uppercase().as_str() {
        "UNC" => Some(Item::Unc),
        "UNF" => Some(Item::Unf),
        "UNEF" => Some(Item::Unef),
        _ => None,
    }
}

/// The text without a trailing `LH` (in any case, after a hyphen or a space or right after the size), and whether
/// it had one.
fn without_hand(text: &str) -> (&str, bool) {
    let t = text.trim_end();
    let cut = t.len().checked_sub(2).and_then(|at| {
        let (head, tail) = (t.get(..at)?, t.get(at..)?);
        tail.eq_ignore_ascii_case("LH").then_some(head)
    });
    match cut {
        Some(head) => (head.trim_end().trim_end_matches('-').trim_end(), true),
        None => (text, false),
    }
}

/// A decimal number above zero in units of 10^-`places` (`2.5` with three places is 2500): digits with at most one
/// point, at most nine whole digits and at most `places` decimals after trailing zeros are dropped. `None` for
/// anything else.
fn fixed(text: &str, places: usize) -> Option<u64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let fraction = fraction.trim_end_matches('0');
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole)
        || !digits(fraction)
        || whole.len() > 9
        || fraction.len() > places
        || !text.bytes().any(|b| b.is_ascii_digit())
    {
        return None;
    }
    let padding = core::iter::repeat_n(b'0', places.saturating_sub(fraction.len()));
    let mut value: u64 = 0;
    for b in whole.bytes().chain(fraction.bytes()).chain(padding) {
        value = value
            .checked_mul(10)?
            .checked_add(u64::from(b.checked_sub(b'0')?))?;
    }
    (value > 0).then_some(value)
}

/// Threads per inch in hundredths: `20`, `11.5`, `11.75`, `4 1/2` or `4-1/2`.
fn tpi_hundredths(text: &str) -> Option<u32> {
    let t = text.trim();
    if t.contains('/') {
        return parse_fraction(t, 4)?.checked_mul(25);
    }
    u32::try_from(fixed(t, 2)?).ok()
}

/// The size and the threads per inch of `1/4-20`, `1-1/8-7`, `2-4 1/2` or `2-4-1/2`.
fn size_and_tpi(head: &str) -> Option<(&str, String)> {
    let (rest, last) = head.rsplit_once('-')?;
    if last.contains('/') && !last.trim().contains(' ') {
        // `2-4-1/2`: a whole number and a half of threads per inch, hyphenated.
        let (size, whole) = rest.rsplit_once('-')?;
        return Some((size.trim(), format!("{} {}", whole.trim(), last.trim())));
    }
    Some((rest.trim(), last.trim().to_string()))
}

/// The number of starts of a lead and a pitch (any one unit): their quotient, a whole number from 1 to 8.
fn starts_of(lead: u64, pitch: u64) -> Option<u8> {
    let n = lead.checked_div(pitch)?;
    if lead.checked_rem(pitch)? != 0 {
        return None;
    }
    u8::try_from(n).ok().filter(|k| (1..=8).contains(k))
}

/// The refusal of a lead that is no whole number of pitches from 1 to 8.
fn lead_refused() -> SolidError {
    SolidError::new(
        OP,
        ThreadFailure::Invalid {
            why: "the lead is not 1 to 8 times the pitch",
        },
    )
}

/// The thread a spelling names, from `listed` (the catalogue's thread of its numbers, if it has one) or else the
/// family's rule for the numbers ([`Special::thread`]).
fn listed_or_special(
    listed: Option<FamilyThread>,
    item: Item,
    major: u64,
    pitch: u64,
) -> crate::Result<Thread> {
    listed
        .and_then(|f| Thread::try_from(f).ok())
        .map_or_else(|| Special::thread(item, major, pitch), Ok)
}

/// An American pipe thread's designation as the pipe family's reader takes it: the size, the threads per inch if
/// given, a space and the symbol (`1/2-14NPT` is `1/2-14 NPT`). `None` for a text that ends in no such symbol.
fn american_pipe(upper: &str) -> Option<String> {
    ["DRYSEAL NPTF", "NPTF", "NPT", "NPSM", "NPSL"]
        .into_iter()
        .find_map(|symbol| {
            let head = upper.strip_suffix(symbol)?.trim_end().trim_end_matches('-');
            Some(format!("{} {symbol}", head.trim()))
        })
}

/// An ISO pipe thread's designation as the pipe family's reader takes it: the symbol as ISO 228-1 and ISO 7-1
/// write it (`G`, `R`, `Rc`, `Rp`; `BSPP` is G and `BSPT` R), a space and the size, with a G thread's class letter
/// after its size taken off (`G 1/2 A`, `G1/2B`). `None` for a text that starts with no such symbol.
fn iso_pipe(upper: &str) -> Option<(String, Option<String>)> {
    let (symbol, rest) = [
        ("BSPP", "G"),
        ("BSPT", "R"),
        ("RP", "Rp"),
        ("RC", "Rc"),
        ("R", "R"),
        ("G", "G"),
    ]
    .into_iter()
    .find_map(|(prefix, symbol)| Some((symbol, upper.strip_prefix(prefix)?.trim())))?;
    let (rest, class) = rest
        .strip_suffix(['A', 'B'])
        .filter(|_| symbol == "G")
        .map_or((rest, None), |size| (size.trim(), rest.get(size.len()..)));
    Some((format!("{symbol} {rest}"), class.map(str::to_string)))
}

/// The pipe threads in any case and spacing: `RP3/4`, `rc 1/2`, `G1/2A` (class A), `BSPP 1/4`, `BSPT 1/2`,
/// `1/2-14NPT`, `1 npt`, as the pipe family's reader takes them once the symbol is written as the standard writes
/// it. Rc and Rp stand in the item `BSPT (R, Rp, Rc)`; NPSC, NPSF and NPSI in none.
fn pipe_spelled(text: &str) -> Option<crate::Result<Spelled>> {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let upper = joined.to_ascii_uppercase();
    let (candidate, class) = american_pipe(&upper)
        .map(|c| (c, None))
        .or_else(|| iso_pipe(&upper))?;
    let t = pipe::Thread::from_designation(&candidate).ok()?;
    let family = FamilyThread::Pipe(t);
    let item = family.candidate_item()?;
    Some(Ok(Spelled {
        thread: Thread { family, item },
        starts: 1,
        class,
    }))
}

/// ISO metric and MJ: `M<d>x<p>` with any diameter and pitch, each to six decimals ([`Special`]), the multi-start
/// `M<d>xPh<lead>P<p>` (ISO 965-1), `M<d>` with the coarse pitch, each with a class after a hyphen (`M8x1-6g`),
/// spaces anywhere, `x` or `×`, a decimal point or comma.
fn metric_spelled(text: &str) -> Option<crate::Result<Spelled>> {
    let squeezed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    // A class after the size: the case of its letter names its side, so it is read before the text is folded.
    let (body, class) = match squeezed.rsplit_once('-') {
        Some((body, c)) => (body, Some(metric::Class::from_name(c)?.name())),
        None => (squeezed.as_str(), None),
    };
    let t = body
        .to_ascii_uppercase()
        .replace('×', "X")
        .replace(',', ".");
    let (profile, item, rest) = if let Some(r) = t.strip_prefix("MJ") {
        (metric::Profile::Mj, Item::Mj, r)
    } else {
        (
            metric::Profile::M,
            Item::IsoMetricFine,
            t.strip_prefix('M')?,
        )
    };
    let Some((d, pitch)) = rest.split_once('X') else {
        // `M8`: the coarse pitch, which the family's reader gives (`M5.5` and an MJ size have none).
        fixed(rest, MM_PLACES)?;
        let thread = metric::Thread::from_designation(body)
            .and_then(|m| Thread::try_from(FamilyThread::Metric(m)))
            .map_err(|_| {
                SolidError::new(
                    OP,
                    ThreadFailure::NotFound {
                        what: "coarse pitch of that metric diameter (give the pitch)",
                    },
                )
            });
        return Some(thread.map(|thread| Spelled {
            thread,
            starts: 1,
            class,
        }));
    };
    let d = fixed(d, MM_PLACES)?;
    let (pitch, starts) = match pitch.strip_prefix("PH").and_then(|r| r.split_once('P')) {
        Some((lead, p)) => {
            let (lead, p) = (fixed(lead, MM_PLACES)?, fixed(p, MM_PLACES)?);
            match starts_of(lead, p) {
                Some(n) => (p, n),
                None => return Some(Err(lead_refused())),
            }
        }
        None => (fixed(pitch, MM_PLACES)?, 1),
    };
    let listed = metric::find(profile, nm_to_mm(d), nm_to_mm(pitch))
        .ok()
        .map(FamilyThread::Metric)
        .or_else(|| {
            (profile == metric::Profile::M)
                .then(|| camera_filter::find(nm_to_mm(d), nm_to_mm(pitch)).ok())
                .flatten()
                .map(FamilyThread::CameraFilter)
        });
    Some(
        listed_or_special(listed, item, d, pitch).map(|thread| Spelled {
            thread,
            starts,
            class,
        }),
    )
}

/// Unified: `<size>-<tpi> UNC`, `UNF`, `UNEF`, `UN` or `UNS` with any size (`#10`, `1/4`, `1 1/4`, `0.25`) and
/// threads per inch, in any case, with a class `-1A` to `-3B` after the symbol. A size and pitch of a series is
/// that series' thread, whatever the symbol says; one no series has is a special thread UNS.
fn unified_spelled(text: &str) -> Option<crate::Result<Spelled>> {
    let upper = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    let (head, suffix) = upper.rsplit_once(' ')?;
    let (symbol, class) = suffix
        .split_once('-')
        .map_or((suffix, None), |(s, c)| (s, Some(c)));
    if !matches!(symbol, "UNC" | "UNF" | "UNEF" | "UN" | "UNS")
        || class.is_some_and(|c| !matches!(c, "1A" | "2A" | "3A" | "1B" | "2B" | "3B"))
    {
        return None;
    }
    let (size, tpi) = size_and_tpi(head)?;
    let size = unified::Size::parse(size)?;
    let tpi = tpi_hundredths(&tpi)?;
    let listed = unified::find(size.inches(), f64::from(tpi) / 100.0)
        .ok()
        .map(FamilyThread::Unified);
    let (major, tpi) = (u64::from(size.ten_thousandths()), u64::from(tpi));
    Some(
        listed_or_special(listed, Item::Uns, major, tpi).map(|thread| Spelled {
            thread,
            starts: 1,
            class: class.map(str::to_string),
        }),
    )
}

/// The threads on ISO 2902's plan: trapezoidal `Tr<d>x<p>`, the multi-start `Tr<d>x<lead>(P<p>)` (ISO 2903) and
/// `Tr<d>` with the preferred pitch of the plan's line, and the metric buttress thread `S` alike; each number to six
/// decimals ([`Special`]), spaces anywhere, `x` or `×`, a decimal point or comma, any case.
fn plan_spelled(text: &str, item: Item) -> Option<crate::Result<Spelled>> {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let t = t.to_ascii_uppercase().replace('×', "X").replace(',', ".");
    let prefix = if item == Item::Trapezoidal { "TR" } else { "S" };
    let rest = t.strip_prefix(prefix)?;
    if !rest.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let family = |d: u64, p: u64| -> Option<FamilyThread> {
        let (d, p) = (nm_to_mm(d), nm_to_mm(p));
        if item == Item::Trapezoidal {
            trapezoidal::find(d, p).ok().map(FamilyThread::Trapezoidal)
        } else {
            buttress::find_metric(d, p).ok().map(FamilyThread::Buttress)
        }
    };
    let Some((d, pitch)) = rest.split_once('X') else {
        // `Tr40`: the preferred pitch of the plan's line (ISO 2902), for the buttress thread one of its series.
        let d = fixed(rest, MM_PLACES)?;
        let preferred = u16::try_from(d / NM_PER_MM)
            .ok()
            .filter(|_| d % NM_PER_MM == 0)
            .and_then(trapezoidal::plan_line)
            .map(|line| u64::from(line.preferred().um()) * NM_PER_UM);
        let listed = preferred.and_then(|p| family(d, p));
        return Some(
            listed
                .and_then(|f| Thread::try_from(f).ok())
                .map(|thread| Spelled {
                    thread,
                    starts: 1,
                    class: None,
                })
                .ok_or_else(|| {
                    SolidError::new(
                        OP,
                        ThreadFailure::NotFound {
                            what: "standard pitch of that diameter (give the pitch)",
                        },
                    )
                }),
        );
    };
    let d = fixed(d, MM_PLACES)?;
    let (pitch, starts) = match pitch.split_once("(P") {
        Some((lead, p)) => {
            let lead = fixed(lead, MM_PLACES)?;
            let p = fixed(p.strip_suffix(')')?, MM_PLACES)?;
            match starts_of(lead, p) {
                Some(n) => (p, n),
                None => return Some(Err(lead_refused())),
            }
        }
        None => (fixed(pitch, MM_PLACES)?, 1),
    };
    Some(
        listed_or_special(family(d, pitch), item, d, pitch).map(|thread| Spelled {
            thread,
            starts,
            class: None,
        }),
    )
}

/// Whether a class written after an Acme designation is one: a grade and `G` or `C` (`2G`, `5C`).
fn acme_class(c: &str) -> bool {
    matches!(c.as_bytes(), [g, b'G' | b'C'] if g.is_ascii_digit())
}

/// Acme and Stub Acme: `<size>-<tpi> ACME` or `STUB ACME` with any size and threads per inch, in any case, with a
/// class after it or before the word (`1/2-10 ACME-2G`, `1/2-10-2G ACME`).
fn acme_spelled(text: &str) -> Option<crate::Result<Spelled>> {
    let upper = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    let (body, after) = upper
        .rsplit_once('-')
        .filter(|(_, c)| acme_class(c))
        .map_or((upper.as_str(), None), |(b, c)| (b.trim_end(), Some(c)));
    let (head, item) = match body.strip_suffix("STUB ACME") {
        Some(h) => (h, Item::StubAcme),
        None => (body.strip_suffix("ACME")?, Item::Acme),
    };
    let head = head.trim().trim_end_matches('-').trim();
    let (head, before) = head
        .rsplit_once('-')
        .filter(|(_, c)| acme_class(c.trim()))
        .map_or((head, None), |(h, c)| (h.trim(), Some(c.trim())));
    let (size, tpi) = size_and_tpi(head)?;
    let size = unified::Size::parse(size)?;
    let tpi = tpi_hundredths(&tpi)?;
    let series = if item == Item::StubAcme {
        acme::Series::Stub
    } else {
        acme::Series::GeneralPurpose
    };
    let listed = acme::find_in(series, size.inches(), f64::from(tpi) / 100.0)
        .ok()
        .map(FamilyThread::Acme);
    let (major, tpi) = (u64::from(size.ten_thousandths()), u64::from(tpi));
    Some(
        listed_or_special(listed, item, major, tpi).map(|thread| Spelled {
            thread,
            starts: 1,
            class: after.or(before).map(str::to_string),
        }),
    )
}

/// The class number of a class written after an inch buttress designation: a grade and the side's letter (`2A`,
/// `3B`), which the handbook's classes name by their grade.
fn buttress_class(c: &str) -> Option<&str> {
    match c.as_bytes() {
        [g, b'A' | b'B'] if g.is_ascii_digit() => c.get(..1),
        _ => None,
    }
}

/// The inch buttress thread: `<size>-<tpi> BUTT`, `N BUTT`, `PUSH-BUTT` or `PULL-BUTT` with any size and threads
/// per inch, in any case, with a class after it or before the word (`2.5-8 BUTT-2A`). The family's reader takes
/// any diameter from 1/2 to 24 in with a preferred pitch, the series' or not; another pitch is a size the
/// handbook's basic form gives, without its tolerances. Either way a size whose basic dimensions the rule refuses
/// (`1/2-1 BUTT`, a pitch too coarse for the diameter) is refused here, where it is read.
fn buttress_spelled(text: &str) -> Option<crate::Result<Spelled>> {
    let upper = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    let (body, after) = upper
        .rsplit_once('-')
        .and_then(|(b, c)| Some((b.trim_end(), buttress_class(c)?)))
        .map_or((upper.as_str(), None), |(b, c)| (b, Some(c)));
    let head = ["PUSH-BUTT", "PULL-BUTT", "N BUTT", "BUTT"]
        .into_iter()
        .find_map(|s| body.strip_suffix(s))?;
    let head = head.trim().trim_end_matches('-').trim();
    let (head, before) = head
        .rsplit_once('-')
        .and_then(|(h, c)| Some((h.trim(), buttress_class(c.trim())?)))
        .map_or((head, None), |(h, c)| (h, Some(c)));
    let class = after.or(before).map(str::to_string);
    let family = buttress::Thread::from_designation(&format!("{head} BUTT"))
        .ok()
        .filter(|t| t.series() == buttress::Series::Inch);
    if let Some(t) = family {
        // As `Special::thread` below: a size whose basic dimensions the family's rule refuses names no thread
        // (`1/2-1 BUTT`: the pitch is too coarse for the diameter).
        let thread = Thread {
            family: FamilyThread::Buttress(t),
            item: Item::ButtressInch,
        };
        return Some(thread.dimensions().map(|_| Spelled {
            thread,
            starts: 1,
            class,
        }));
    }
    let (size, tpi) = size_and_tpi(head)?;
    let size = unified::Size::parse(size)?;
    let tpi = tpi_hundredths(&tpi)?;
    let (major, tpi) = (u64::from(size.ten_thousandths()), u64::from(tpi));
    Some(
        Special::thread(Item::ButtressInch, major, tpi).map(|thread| Spelled {
            thread,
            starts: 1,
            class,
        }),
    )
}

/// A custom thread in millimetres, `Custom <d>x<P>x<angle>` for a V and `Custom <symbol><d>x<P>` for another
/// profile (`Custom 10x1.5x60`, `custom tr 20 x 2.5`): a text that starts with the word `Custom` is the custom
/// family's to read ([`custom::Thread::from_designation`]), which gives its thread, of [`Item::Custom`], or the
/// refusal that says why it names none. Its starts and hand are the thread feature's, and it has no class.
fn custom_spelled(text: &str) -> Option<crate::Result<Spelled>> {
    if !custom::is_custom(text) {
        return None;
    }
    Some(custom::Thread::from_designation(text).map(|t| Spelled {
        thread: Thread::from(t),
        starts: 1,
        class: None,
    }))
}
