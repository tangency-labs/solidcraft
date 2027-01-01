//! A design's model cache keeps, for each piece a feature split off a body, the name of the body it
//! came from (`split_from`). A hole callout reads it to find material a later Join left as a lump
//! of the hole's own body. A cache saved before this has none: opened with it, such a lump reads
//! as a body of its own, and the hole as open, until the design is evaluated again; the next save
//! writes it. The last release ignores the records it does not know.
