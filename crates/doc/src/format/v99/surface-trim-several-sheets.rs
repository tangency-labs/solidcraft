//! A mutual Surface Trim can trim three or more surfaces against one another in one feature
//! (#34049): the surfaces after `with` are saved in `with_more`, and what to keep of each in
//! `keep_with_more` (one list of points per surface, as `keep_with` is for `with`). Older designs
//! need no transformation: a trim without the fields saves as before and trims two surfaces. The
//! last release opens a design saved by this build with a warning about its newer format number;
//! it does not read the two fields, so it trims only `body` and `with` against each other and
//! leaves the other surfaces whole.
