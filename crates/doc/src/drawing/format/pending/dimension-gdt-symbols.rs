//! A dimension's text (`override_text`) may hold a GD&T symbol beside `{value}` (#32090), by the
//! name its feature control frame is saved under: `{straightness}`, `{flatness}`, `{roundness}`,
//! `{cylindricity}`, `{line_profile}`, `{surface_profile}`, `{parallelism}`, `{perpendicularity}`,
//! `{angularity}`, `{position}`, `{concentricity}`, `{symmetry}`, `{circular_runout}` or
//! `{total_runout}`. The sheet draws it with the frame's own strokes, at the text's height. Only a
//! text that holds one changes; an older drawing's text can't hold one (its braces were doubled
//! when templates came in, and any other name was refused), so nothing in it is rewritten. The
//! last release does not know the names: its check of a dimension's text refuses them, so it can't
//! open a drawing that has one, and asks for an update instead.
