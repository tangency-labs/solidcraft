//! A drawing's centre mark can now be on a whole slot: `slot` names the other round end of the slot
//! its `edge` is one end of, and the mark is halfway between the two (#38838). Older drawings have no
//! such mark and open unchanged; nothing in them is rewritten, and a mark on one circle or arc saves
//! as before. The last release doesn't know `slot`: it warns about the newer drawing format number,
//! opens the rest of the drawing, and sets aside each such mark, keeping it as it was saved through a
//! save.
