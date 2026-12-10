//! A drawing may save whether its views draw tangent edges (`tangent_edges`: `hide` or `show`), which
//! every view follows unless it chooses itself; a template saved with it gives it to every drawing made
//! from it. An older drawing has none and its views hide tangent edges as before. The last release
//! warns about the newer format, opens the drawing with its views hiding them, and keeps the field.
