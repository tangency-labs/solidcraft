//! Primary linear units field and title block cell (ASME Y14.5-2018 §1.6; ISO 129-1). A title
//! block's cell or a note can read its drawing's primary length unit
//! (`{"source": "drawing", "key": "units"}`), resolving `follow_model` to the design's units and
//! `fixed` to the drawing's own unit. The built-in title block gains a `units` cell (`Dimensions
//! in`) reading this field. An older drawing keeps the title block it was saved with. The last
//! release warns about the newer format number, opens what it can read and keeps the rest.
