//! A dimension's text (`override_text`) may hold `{qty}` beside `{value}` (#32090): how many holes
//! alike the Hole feature's hole it measures is, its own and the copies later Patterns and Mirrors
//! make, counted as its hole callout counts them, so a text such as `{qty}× {value} THRU` follows
//! the model. Only a text that holds it changes; an older drawing's text can't hold it (its braces
//! were doubled when templates came in), so nothing in it is rewritten. The last release does not
//! know the name: it opens a drawing that has it with a warning about the newer format, keeps what
//! it can't read through a save, and opens the rest.
