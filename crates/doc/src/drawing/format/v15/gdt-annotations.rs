//! Drawings save their GD&T (#26059): feature control frames (`feature_frames`) and datum features
//! (`datum_features`) on their views, each with what it controls by name, its place on paper and its
//! characteristic, tolerance and datum letters; and the drawing's ISO or ASME choice
//! (`gdt_standard`) once it is made. An older drawing has none of them and opens unchanged. The last
//! release warns about the newer format number, opens what it can read and keeps the rest: it sets
//! the frames and datums aside and writes them back when it saves.
