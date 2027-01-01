//! Save what a weld runs from and to (#24180 W32): `limits`, a face, a corner of a part or a plane at either
//! end with its offset, which the weld follows; `extent` then holds what they last measured. A weld without
//! them saves no `limits`, and older designs have none: their From/To is the numbers typed, as before. The
//! last release warns about the newer format, and preserves the weld data it cannot read when saving.
