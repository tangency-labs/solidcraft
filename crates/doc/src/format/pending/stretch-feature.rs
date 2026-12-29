//! Stretch (#20512): a new feature type, `stretch`, saves the body it stretches (`body`) and up
//! to three stretches along its component's axes (`stretches`), applied in order. Each saves the
//! way its moving side goes (`direction`: `plus_x` … `minus_z`), an optional face it measures the
//! cut from (`from`, a point on the face), the cut plane's distance along the direction from that
//! face or, with none, from the side that stays put (`at`, a length expression), and how far the
//! moving side goes (`distance`, a length expression; negative shrinks). The feature also saves
//! `fill_straight` (true only, left out when false): a face sloping or curving across a cut is cut
//! through, a stretch's gap filled with the section at the cut drawn straight. Older designs have no such
//! feature and open as before. The last release warns about the newer format number and keeps a
//! Stretch it cannot read as it was saved, without applying it.
