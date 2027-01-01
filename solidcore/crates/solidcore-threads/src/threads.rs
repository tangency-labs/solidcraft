//! Screw threads computed from the rules of their standards.
//!
//! This module generates screw threads (the sizes of each series, their basic dimensions, and their limits of size
//! by tolerance class) from the true inputs and rules of the standards that define them, so that a CAD program can
//! compute a thread instead of shipping tables. It is the Rust form of a reference database of screw threads built
//! from free primary sources (the United States federal handbooks H28, military specifications, the free sample
//! pages of ISO standards). The database's Python scripts are the specification; its csv files are the oracle.
//!
//! # The front door: [`catalogue`]
//!
//! [`catalogue`] is one entry point over every family: the 2,204 threads of the catalogue in its 4 groups and
//! 30 standard items, found by designation or by item and numbers, each with the same view whatever its family:
//! its dimensions in the unit of its standard and in millimetres, its form (profile, flank angles, taper), its
//! tolerance classes with their limits, its tap drills and how well founded it is, the basic groove of each side
//! (the polygon a screw sweep cuts, with the section that cuts it) and the one drill a tapped hole takes and the
//! drills it accepts; and for each item the facts of its series, its sizes as a side takes them and the size a
//! cylinder takes ([`catalogue::Item::fit`]). A designation is read as thread and hole tools write it
//! ([`catalogue::read`]; as its standard writes it, [`catalogue::read_as_written`]): a catalogue thread in any
//! spelling, the internal pipe threads Rc and Rp,
//! or a size off the catalogue's lists that its family's rule works out (`M7x0.9`, `1/4-21 UNS`, `Tr 25x5`), with a
//! lead, a hand and a class. After the database's items the catalogue has one of its own, `Custom`, in a fifth
//! group: a thread no standard lists, a standard's profile at the diameter and pitch its designation gives
//! (`Custom 10x1.5x60`, `Custom Tr20x2.5`; [`custom`]), read and built as any other thread.
//!
//! ```
//! # mod solidcore { pub use solidcore_kernel::SolidError; pub use solidcore_threads::threads; } // the facade's paths
//! use solidcore::threads::catalogue::{self, Item, Pitch, Unit};
//! use solidcore::threads::ThreadFailure;
//! use solidcore::SolidError;
//!
//! // A class of a catalogue thread by its name, or the failure that says the thread has no such class.
//! let class = |t: catalogue::Thread, name: &str| {
//!     let found = t.classes().into_iter().find(|c| c.name() == name);
//!     found.ok_or_else(|| SolidError::new("example", ThreadFailure::NotFound { what: "class" }))
//! };
//!
//! // A metric thread by any usual spelling; the catalogue lists it as M8.
//! let m = catalogue::find("M8x1.25")?;
//! assert_eq!((m.item(), m.unit()), (Item::IsoMetricCoarse, Unit::Millimetre));
//! assert_eq!(m.form().included_angle(), Some(60.0));
//! let l = m.limits(class(m, "6g")?)?;
//! assert_eq!((l.limits.major_max, l.limits.pitch_min), (Some(7.972), Some(7.042)));
//! assert_eq!(m.tap_drill()?.first().map(|d| d.diameter_mm), Some(6.8)); // ISO 2306
//!
//! // An inch thread, and the same thread by its item and numbers.
//! let u = catalogue::find("1/4-20 UNC")?;
//! assert_eq!(Item::Unc.find(0.25, Pitch::Tpi(20.0))?, u);
//! assert_eq!(u.dimensions()?.pitch, 0.05);
//! let l = u.limits(class(u, "2B")?)?;
//! assert_eq!((l.limits.minor_min, l.limits_mm.minor_min), (Some(0.196), Some(4.9784)));
//! let drills = u.tap_drill()?; // ISO 2306's 5.1 mm and the handbook's inch drills
//! assert!(drills.iter().any(|d| d.drill.as_ref().and_then(|x| x.fraction.as_deref()) == Some("13/64")));
//!
//! // The items and their threads.
//! assert_eq!(catalogue::all().len(), 2204);
//! assert_eq!(Item::Unc.threads().len(), 33);
//! # Ok::<(), solidcore::SolidError>(())
//! ```
//!
//! What a family gives beyond the uniform view (allowances, tolerances, the cells kept as printed, the taper pipe
//! threads' gauging) is in its own module: [`catalogue::Thread::family_thread`] gives the family's thread.
//!
//! # The families
//!
//! - [`acme`]: Acme (general purpose classes 2G to 4G, centralizing classes 2C to 6C), Stub Acme and the dairy
//!   sanitary fitting threads, by the federal handbook H28 (1957) part III and FED-STD-H28/19A.
//! - [`buttress`]: the inch buttress thread in classes 1, 2 and 3, by handbook H28 (1957) part III section XIV, and
//!   the sizes and basic dimensions of the metric buttress thread of DIN 513 (no classes).
//! - [`camera_filter`]: photographic lens filter screw threads (ISO 1948:1987 / JIS B 7111:2019), on the ISO 68-1 M
//!   profile with ISO 724 basic dimensions and ISO 965-1 tolerance classes.
//! - [`catalogue`]: the front door above, over every family.
//! - [`custom`]: custom threads, `Custom <d>x<P>x<angle>` or `Custom <symbol><d>x<P>`: a V of any angle from 20
//!   to 90 degrees on ISO 68-1's
//!   construction, or the trapezoidal, Acme, metric and inch buttress or square form, at a diameter and pitch no
//!   standard lists (no classes).
//! - [`hose`]: the hose coupling threads NPSH and NH, nipple and coupling, by handbook H28 (1957) part II section X.
//! - [`knuckle`]: the knuckle thread Rd of DIN 405, sizes and basic dimensions inferred from one gauge maker's chart
//!   (no classes).
//! - [`metric`]: ISO metric coarse and fine (M) and MJ threads in the tolerance classes of ISO 965, by the free
//!   sample pages of ISO 261, 724 and 965 and FED-STD-H28/21B.
//! - [`num`]: exact rounding as the database's scripts round (Python's `round` on a float, decimal quantizing,
//!   the half-up rounding of the inch tables, inches to millimetres as the limits files write them), the exact
//!   fraction [`num::Ratio`], the R40 preferred numbers of ISO 3, and the text of inch sizes and drills.
//! - [`pg`]: the Pg conduit thread of DIN 40430, sizes and basic dimensions from publishers' tables (no classes).
//! - [`pipe`]: the ISO pipe threads G, R, Rc and Rp (ISO 228-1, ISO 7-1) and the American pipe threads NPT, NPTF,
//!   NPSM, NPSL, NPSC, NPSF and NPSI by handbook H28 (1957) part II, in their classes (A and B for G, 2A and 2B
//!   for NPSM, one tolerance a side for the others).
//! - [`square`]: the square thread, the sizes of one encyclopedia table on ISO 2902's plan of pitches (no
//!   classes).
//! - [`sti`]: tapped holes for helical coil screw thread inserts, inch sizes in classes 2B and 3B by MS33537E and
//!   metric sizes with their basic diameters.
//! - [`tap_drills`]: the tap drills of ISO 2306 for ISO metric, UNC, UNF, G and Rp threads, and the inch drills of
//!   handbook H28 (1969) appendix A3 for the unified threads in classes 1B, 2B and 3B.
//! - [`trapezoidal`]: ISO metric trapezoidal threads (Tr) in classes 7H, 7e, 8e, 8c and 9c, by ISO 2902, 2903 and
//!   2904.
//! - [`types`]: the shared vocabulary: [`Side`], [`Limits`], [`Provenance`], the values kept as printed
//!   ([`types::KeptAsPrinted`], [`types::KeptLimit`]), how a rule stands ([`types::Basis`], [`types::Standing`])
//!   and the checks every family makes of its numbers.
//! - [`unified`]: the unified inch threads (UNC, UNF, UNEF, 4UN to 32UN, UNS) in classes 1A to 3B, by the
//!   construction of handbook H28 (1969) part I.
//! - [`unj`]: UNJ threads in classes 3A and 3B, by MIL-S-8879C.
//! - [`whitworth`]: Whitworth BSW and BSF in the four classes (close, medium, free, loose) of handbook H28 (1944)
//!   appendix 4, and the BA series (no classes).
//!
//! # A family's own API
//!
//! ```
//! # mod solidcore { pub use solidcore_kernel::SolidError; pub use solidcore_threads::threads; } // the facade's paths
//! use solidcore::threads::unified::{self, Class, Options, Series};
//!
//! let t = unified::find(0.25, 20.0)?; // a thread of a series, by diameter (inches) and threads per inch
//! assert_eq!(t.designation(), "1/4-20 UNC");
//! assert_eq!(unified::Thread::from_designation("1-1/8-7 UNC")?.designation(), "1 1/8-7 UNC");
//! let l = t.limits(Class::A2)?; // as the federal handbook's table 2.21 prints it
//! assert_eq!(l.limits.pitch_max, Some(0.2164));
//! assert_eq!(l.limits.to_mm_as_written()?.pitch_max, Some(5.4966));
//!
//! // a special thread in no series, by the same construction
//! let s = unified::limits(0.3, 30.0, Series::Uns, Class::B2, Options::default())?;
//! assert!(s.limits.minor_min < s.limits.minor_max);
//! # Ok::<(), solidcore::SolidError>(())
//! ```
//!
//! # Units
//!
//! Numbers are `f64` in the unit of the standard: inches for inch standards, millimetres for metric ones. The
//! millimetre values of an inch standard are given exactly as the database writes them.
//!
//! # Never a panic, always a thread
//!
//! Every public function is total: whatever number a caller passes (NaN, infinities, zero, negative, absurdly
//! large), it gives a value, an `Err` or `None`, never a panic. The module does no file or network access and
//! builds for `wasm32-unknown-unknown`.
//!
//! An operation that refuses for a reason (a designation it cannot read, a thread it does not find, a size or pitch
//! its construction does not reach, a class the thread does not have) returns [`crate::Result`]; a failure is a
//! [`crate::SolidError::Failed`] whose reason is a [`ThreadFailure`] (read it with
//! [`crate::SolidError::thread_failure`]) and whose operation names the module that refused (`threads::unified`,
//! `threads::pipe::american`). A function with no reason to give returns an `Option`, `None` where it has no
//! answer: a series or a class by its name, the thread of a series at given numbers if the series has it, the size
//! a cylinder takes ([`catalogue::Item::fit`]), and the exact arithmetic of [`num`]. The helpers of [`num`] work
//! on numbers, not threads: they take zero and negative values as the scripts' expressions do
//! (`num::py_round(0.0, 2)` is `Some(0.0)`), and [`num`] says for which inputs each gives `None`.
//!
//! A result is always a thread or an error. Every function that gives limits of size checks them last with one
//! shared rule ([`Limits::checked_as_thread`]): every limit given is a finite number above zero, no largest limit
//! is below its smallest, and the diameters are in order, minor below pitch below major. A function asked for a
//! size or pitch its construction does not reach (a pitch too coarse for the diameter, or so fine that the
//! roundings cross) fails with [`ThreadFailure::Invalid`] instead of giving limits that are no thread; a tolerance
//! it gives beside the limits is above zero. Every row of the database's limits files passes the rule.
//!
//! # How it is tested
//!
//! `tests/data/threads` (in the solidcore-threads crate) holds copies of the database's csv files. Each family's test
//! regenerates every row of its files and compares every numeric cell with the stored one exactly (the same
//! `f64`), the text cells the rules give (designations, series, the length of engagement basis) exactly, and the
//! provenance columns through [`Provenance`]. Free-text notes are compared only for being present. A test reports
//! every difference (up to a limit) with the file, the row's key, the column, the expected and the produced value.
//! What a test does not compare it names, with the reason.
//!
//! What exists only to reproduce the database's files (the generated rows, the database's spellings and ids) is in
//! modules named `oracle`, compiled for the tests only and outside the documented API.
//!
//! Not upstream: SolidCraft's screw threads, kernel primitives because they compute the dimensions of a thread,
//! lengths any client could use (docs/layers.md §1). No recursion. Inputs are hostile: every number is checked
//! before it is used.

// The families, one module each, and the shared modules `num`, `oracle` and `types`, sorted.
pub mod acme;
pub mod buttress;
pub mod camera_filter;
pub mod catalogue;
pub mod custom;
pub mod hose;
pub mod knuckle;
pub mod metric;
pub mod num;
#[cfg(test)]
pub(crate) mod oracle;
pub mod pg;
pub mod pipe;
pub mod square;
pub mod sti;
pub mod tap_drills;
pub mod trapezoidal;
pub mod types;
pub mod unified;
pub mod unj;
pub mod whitworth;

#[cfg(test)]
mod tests;

pub use crate::error::threads::ThreadFailure;
pub use types::{Limits, Provenance, RestsOn, Side};
