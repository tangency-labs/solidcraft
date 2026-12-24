//! A face attachment on a sheet metal panel may save `held` (#39066): where the panel's bend lay in
//! the flat pattern when the sketch was attached (`at`, and the way the bend runs, `along`). The
//! sketch then keeps its place from the bend, where it kept it from the flat pattern's origin and
//! slid along the flange as the sheet grew. Older designs need no transformation: without the
//! field a sketch stays where the design saved it, and gets the field the next time the design is
//! edited. The last release warns about the newer format, opens what it can read and keeps the
//! field it cannot read when saving.
