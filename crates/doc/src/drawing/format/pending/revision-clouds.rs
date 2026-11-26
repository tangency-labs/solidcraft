//! A drawing's revision record saves its revision clouds, `clouds`: each bound to a row, on a sheet or
//! in a view, with its outline's corners and its arc size. A record with no clouds writes none, so no
//! step rewrites older drawings. The last release refuses a drawing with this format's number.
