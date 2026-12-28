//! A weld's saved symbol may have the kind `melt_through` on one side: AWS A2.4's melt-through mark,
//! opposite the groove of a full-penetration butt weld whose `root` is `melt_through`. An older
//! design keeps the symbol it saved, without the mark, until that symbol is next built from the
//! weld's settings. The last release does not know the kind: it warns about the newer format and
//! leaves the design's welds out, writing them back when it saves unless a weld was added there.
//! That save keeps the Browser's groups, but its welds and weld symbols are no longer in them, and
//! the order set for them is lost.
