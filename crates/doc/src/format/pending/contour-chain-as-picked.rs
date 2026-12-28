//! A contour flange made before 0.75.0 keeps the side of its line its metal was on (#42731): a
//! `sheet_contour` feature's `as_picked: true`, saved only where it is set. Its chain then runs from
//! the first of its curves with a free end, as it was built; without the field it runs from the end
//! on the curve drawn first, whatever order the curves were picked in. A design from before format
//! 104 gets the field on each contour flange of more than one curve when it is read
//! (`keep_contour_sides` in `format.rs`): by the original format's number, so there is no step here,
//! and a design 0.75.0 saved keeps the side it has there. The last release warns about the newer
//! format, opens the design, and builds these flanges from the end drawn first, as it does already.
