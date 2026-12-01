//! A drawing's revision record saves its revision clouds, `clouds`: each bound to a row, on a sheet or
//! in a view, with its outline's corners and its arc size. A record with no clouds writes none, so
//! older drawings read as they are, with no upgrade step. The last release warns about the newer
//! drawing format and opens a drawing with clouds without its revision record, which it keeps
//! unread and writes back when saved.
