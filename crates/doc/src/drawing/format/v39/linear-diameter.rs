//! A drawing's diameter dimension can be shown as a linear dimension (#32740): a `radial`
//! dimension's kind may hold `linear`, the way it runs (`horizontal`, `vertical` or `along` a
//! direction), its extension lines from the circle's two sides and its line between them, with
//! the diameter's symbol. Older designs need no transformation: none of them has `linear`, and
//! their diameters keep their leaders. The last release warns about the newer format number; it
//! can't read `linear`, so it keeps what it can't read.
