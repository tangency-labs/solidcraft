//! Screw threads ([`Threads`]): the catalogue of standard threads, its items (series) with the
//! facts of each series and the threads of an item (as a side takes them, by their numbers, the
//! size a cylinder takes), a thread found by its designation with its dimensions, form and
//! tolerance classes, its full spelling, the limits of size of one class, the tap drills, the one
//! drill a tapped hole takes and the drills it accepts, the radii a thread spans and whether a face
//! takes it, the basic groove of one side with its geometry (its width and extents, at another
//! major diameter, where a taper thread starts, how far its cutting section reaches and that
//! section), the groove and face diameter of a modelled thread, and a custom thread's designation.
//! The values and refusals are the record's (`solidcore_record::threads`).

use solidcore_record::threads::{
    CatalogueItem, CatalogueThread, ClassLimits, CustomProfile, DefaultDrill, FitRule, TapDrill, ThreadClass, ThreadGroove, ThreadItem,
    ThreadRefusal, ThreadSide,
};

use crate::Backend;

/// The thread catalogue of one kernel ([`crate::OpKind::Threads`]).
pub trait Threads: Backend {
    /// Every item of the catalogue, in its order, with the catalogue's names for it and for its
    /// group and the facts of its series: the standards' series, then `Custom` alone in the last
    /// group.
    fn items(&self) -> Vec<CatalogueItem>;
    /// One item of the catalogue, as [`Threads::items`] lists it.
    fn item(&self, item: ThreadItem) -> CatalogueItem;
    /// The threads of `item` by their designations, in the catalogue's order: by major diameter,
    /// then from the coarsest pitch. None for `Custom`, which lists no sizes.
    fn designations(&self, item: ThreadItem) -> Vec<String>;
    /// The threads of `item` as a side takes them, by their designations, in the catalogue's order:
    /// ISO 7-1's R threads on a shaft, each size's Rc and then its Rp in a hole; any other item's
    /// designations made on that side.
    fn designations_on(&self, item: ThreadItem, side: ThreadSide) -> Vec<String>;
    /// The thread `item` lists with this basic major diameter and pitch, millimetres (to 1e-9 mm),
    /// by its designation as listed (`M8`, not `M8x1.25`).
    fn size_of(&self, item: ThreadItem, major_mm: f64, pitch_mm: f64) -> Option<String>;
    /// The threads `item` lists at this basic major diameter, millimetres (to 1e-9 mm), by their
    /// designations, in the catalogue's order.
    fn sizes_at(&self, item: ThreadItem, major_mm: f64) -> Vec<String>;
    /// The largest basic major diameter of the threads `item` lists, millimetres.
    fn largest_major(&self, item: ThreadItem) -> Option<f64>;
    /// A size of `item` by its basic major diameter and pitch, millimetres: the listed one's
    /// designation where one matches, else for an item with sizes off its lists its family's
    /// spelling (`M8.5x1`).
    ///
    /// # Errors
    ///
    /// `ThreadRefusal::NotFound` for an item that has its listed sizes alone and for millimetre
    /// numbers of more than six decimals; the kernel's refusal of numbers that are no length or
    /// make no thread of the item.
    fn write_size(&self, item: ThreadItem, major_mm: f64, pitch_mm: f64) -> Result<String, ThreadRefusal>;
    /// The size of `item` a cylinder of `diameter_mm` takes on a side, by the standards' sizes,
    /// basic diameters and tap drills (a hole by `rule`); `None` where it takes none.
    fn fit(&self, item: ThreadItem, diameter_mm: f64, side: ThreadSide, rule: FitRule) -> Option<String>;
    /// The thread a designation names, with what the designation says besides the size (its
    /// starts, its hand, a class): the catalogue's own spelling (`1/4-20 UNC`, `M8`), any spelling
    /// the thread's family accepts (`M8x1.25`, `1-1/8-7 UNC`), an internal pipe thread (`Rc 1/2`),
    /// a size off the catalogue's lists the kernel works out by its family's rule (`M7x0.9`), or a
    /// custom thread, a standard's profile at the diameter and pitch its designation gives
    /// (`Custom 10x1.5x60`, `Custom Tr20x2.5`), read as its standard writes it (a class after a
    /// hyphen or ISO 965-1's dash).
    ///
    /// # Errors
    ///
    /// `ThreadRefusal::NotFound` where the kernel reads the text as no thread;
    /// `ThreadRefusal::NotAClass`, `ThreadRefusal::RepeatedClass` and
    /// `ThreadRefusal::SymbolMismatch` for what a designation writes that its standard does not
    /// (`M8-5g`, `M8-6g6g`, `1/4-20 UNF`); any other refusal is the kernel's, for numbers that make
    /// no thread or working out the thread's dimensions.
    fn find(&self, designation: &str) -> Result<CatalogueThread, ThreadRefusal>;
    /// The full designation of the thread a designation names: its size as [`Threads::find`]
    /// spells it, then `-` and the class, then `-LH` (`M8x1-6g-LH`, `1/4-20 UNC-2A-LH`).
    ///
    /// # Errors
    ///
    /// As [`Threads::find`].
    fn spell(&self, designation: &str, class: Option<&str>, left_hand: bool) -> Result<String, ThreadRefusal>;
    /// Whether a face of `diameter_mm` takes the thread a designation names on a side: within one
    /// pitch of the thread's diameters (a shaft of its major, a hole of its internal minor to
    /// major), or [`Threads::fit`] on its series, with the thread itself among its sizes, picks a
    /// size of the thread's basic major diameter for it.
    ///
    /// # Errors
    ///
    /// As [`Threads::find`].
    fn fits(&self, designation: &str, side: ThreadSide, diameter_mm: f64) -> Result<bool, ThreadRefusal>;
    /// The radii the thread a designation names spans on a side, (inner, outer), millimetres, from
    /// its basic dimensions.
    ///
    /// # Errors
    ///
    /// As [`Threads::find`]; the kernel's refusal working out the dimensions.
    fn span(&self, designation: &str, side: ThreadSide) -> Result<(f64, f64), ThreadRefusal>;
    /// The one drill to make a tapped hole of the thread a designation names with, with the unit
    /// of the table it comes from and that table.
    ///
    /// # Errors
    ///
    /// As [`Threads::default_tap_drill`].
    fn default_drill(&self, designation: &str) -> Result<DefaultDrill, ThreadRefusal>;
    /// The drills a tapped hole of the thread a designation names accepts, (smallest, largest),
    /// millimetres: a class's internal minor diameter limits, else the basic minor diameter to the
    /// tap drill, a taper thread's drill to its minor diameter at the gauge plane.
    ///
    /// # Errors
    ///
    /// As [`Threads::find`]; `ThreadRefusal::ClassNotOffered` for a class the thread lacks, and
    /// `ThreadRefusal::Invalid` for a class of the external thread.
    fn tap_drill_range(&self, designation: &str, class: Option<&ThreadClass>) -> Result<(f64, f64), ThreadRefusal>;
    /// A groove's axial width at radius `r`, millimetres.
    fn groove_width(&self, g: &ThreadGroove, r: f64) -> f64;
    /// A groove's (-z, +z) extents at radius `r`, millimetres, its root flat centred on z = 0.
    fn groove_extents(&self, g: &ThreadGroove, r: f64) -> (f64, f64);
    /// A groove's major radius, millimetres.
    fn groove_major_r(&self, g: &ThreadGroove) -> f64;
    /// The same groove where the thread's major diameter is `major_diameter`, millimetres.
    fn groove_at_major(&self, g: &ThreadGroove, major_diameter: f64) -> ThreadGroove;
    /// The major diameter where a thread of a groove starts at its free end, millimetres.
    fn groove_start_major(&self, g: &ThreadGroove) -> f64;
    /// How far a groove's cutting section reaches past the face or the crest into air,
    /// millimetres, from its profile.
    fn groove_reach(&self, g: &ThreadGroove) -> f64;
    /// The section a screw sweep carries to cut a groove from a face of radius `face_r`: its
    /// (radius, axial) points, millimetres, and its axial width at its outermost radius.
    fn groove_section(&self, g: &ThreadGroove, face_r: f64) -> (Vec<[f64; 2]>, f64);
    /// The designation of a custom thread of a profile at a major diameter and pitch, millimetres
    /// (`Custom 10x1.5x60`).
    ///
    /// # Errors
    ///
    /// The kernel's refusal of the numbers.
    fn custom_designation(&self, profile: CustomProfile, major_mm: f64, pitch_mm: f64) -> Result<String, ThreadRefusal>;
    /// The limits of size of the thread a designation names, in one of its classes: in the unit of
    /// its standard and in millimetres, with where they come from.
    ///
    /// # Errors
    ///
    /// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread;
    /// `ThreadRefusal::ClassNotOffered` where the thread has no class of that name and side;
    /// `ThreadRefusal::Invalid` for a taper pipe thread, which is toleranced by gauging and has no
    /// limits of size.
    fn limits(&self, designation: &str, class: &ThreadClass) -> Result<ClassLimits, ThreadRefusal>;
    /// The tap drills of the thread a designation names: every drill of every table that has the
    /// thread. Empty for a thread the kernel holds no drill for.
    ///
    /// # Errors
    ///
    /// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread; any other
    /// refusal is the kernel's, working out the drills.
    fn tap_drills(&self, designation: &str) -> Result<Vec<TapDrill>, ThreadRefusal>;
    /// The basic groove of one side of the thread a designation names, millimetres and radians:
    /// the polygon a screw sweep cuts.
    ///
    /// # Errors
    ///
    /// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread;
    /// `ThreadRefusal::Invalid` for the knuckle thread, whose round form is no polygon.
    fn groove(&self, designation: &str, side: ThreadSide) -> Result<ThreadGroove, ThreadRefusal>;
    /// The groove a modelled thread of one side of the thread a designation names is cut with,
    /// millimetres and radians, its face first set to [`Threads::modelled_crest_diameter`]: with no
    /// class the basic groove ([`Threads::groove`]); with a class of the side (by its name and side,
    /// as [`Threads::find`] lists them) the thread at the middle of the class's limits of size, with
    /// the basic groove's flanks. The class is `class`; a class the designation writes is not read.
    ///
    /// # Errors
    ///
    /// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread;
    /// `ThreadRefusal::ClassNotOffered` where the thread has no class of that name and side;
    /// `ThreadRefusal::Invalid` for a class of the other side, for any class of a taper thread (it
    /// is toleranced by gauging) and for the knuckle thread, whose round form is no polygon.
    fn modelled_groove(&self, designation: &str, side: ThreadSide, class: Option<&ThreadClass>) -> Result<ThreadGroove, ThreadRefusal>;
    /// The diameter the face of a modelled thread of one side is set to before its groove is cut,
    /// millimetres: the crest of [`Threads::modelled_groove`]. With no class a shaft's basic major
    /// diameter or a hole's basic minor diameter (a taper thread's at its gauge plane, where its
    /// face is a cone); with a class the middle of the class's limits of that diameter.
    ///
    /// # Errors
    ///
    /// As [`Threads::modelled_groove`].
    fn modelled_crest_diameter(&self, designation: &str, side: ThreadSide, class: Option<&ThreadClass>) -> Result<f64, ThreadRefusal>;
    /// The one drill to make a tapped hole of the thread a designation names with, millimetres.
    ///
    /// # Errors
    ///
    /// `ThreadRefusal::NotFound` where the kernel reads the designation as no thread; any other
    /// refusal is the kernel's, working out the drill.
    fn default_tap_drill(&self, designation: &str) -> Result<f64, ThreadRefusal>;
}
