//! A sketch saves `clear_offsets`: which of its open free-form offsets are kept no nearer to their
//! whole source than their distance (#36504), each by the id of its first curve. Such an offset is
//! cut where it would come nearer, so it can be several curves with gaps between them. An older
//! design has no `clear_offsets`: its offsets rebuild as they were, too near ones included, until
//! their distance is edited. The last release warns about the newer format number and opens the
//! design. It rebuilds an offset that needed no cut as here. One that was cut has more curves than
//! its own rebuild makes, so it reports that the offset's shape changed.
