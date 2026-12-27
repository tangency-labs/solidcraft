//! A Thicken feature may save `varying` (#34045): a thickness that varies across the sheet, a size
//! that varies (`SizePlaces`): `at`, the point where the feature's `thickness` is, and `then`, the
//! other places, each `{at, size}`; it changes at a constant rate between them. This build writes
//! one place in `then` and refuses more by name; a later one that builds a thickness between more
//! places saves them in the same list. Each place is kept on a sheet, in the sheet's own frame, so
//! it stays there when the sheet's part moves: all on the first of `bodies`, or on the sheets that
//! `places_on` names, one for each place, the first place's first. It is written where they are not
//! all on that one, as with sheets of several parts, or where `bodies` names none.
//! A Thicken given one thickness saves none of these, as before, so
//! older designs need no transformation. The last release warns about the newer format number; it
//! can't read `varying`, so it keeps what it can't read and thickens the sheet by `thickness`
//! everywhere, the thickness at the first place.
//! With it, the feature also saves `distances_saved_with`: the thickness it goes with as
//! `distance`, and in `settings` the sheets as `bodies` (each the id of the feature that made it
//! and its place among that feature's bodies, then that feature's component where it isn't the
//! root), `body_features`, and `places_on` as `bodies` is. An older build writes them all back as
//! they came, whatever it did to the feature; where the thickness or the sheets are not the same any
//! more, or a sheet is in another component, this build drops them with a warning, and the sheet is
//! `thickness` thick everywhere, as that build showed.
//! Where they are the same, the model that build saved with the design (the sheet `thickness` thick
//! everywhere) is not taken for the feature's, nor kept as the saved body: the design is evaluated.
//! So it does with a feature given to `timeline.add` as a file has it, always: the ids don't say
//! which design they are of.
