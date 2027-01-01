//! A note may save that it is part of the requirements (`"requirement": true`): an instruction for
//! whoever makes or checks the part, not a personal reminder (#36559). It is saved only when set,
//! so a design without such a note saves as before, and every note of an older design opens as a
//! personal one. The last release opens a design that has one with a warning about the newer format
//! number, shows the note as a personal one and keeps the field it doesn't read when saving.
