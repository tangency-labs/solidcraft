//! A drawing view can save `unlit_visible` as its model or reference visual style. It shows
//! assigned face colours without lighting, with visible edges. Older drawings keep their styles
//! and need no upgrade step. The last release warns about the newer drawing format, opens what it
//! can read and keeps the views it cannot read.
