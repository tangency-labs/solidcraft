//! A Pattern of components can take its places from a Rectangular or Circular Pattern of features (a
//! row of holes): it saves the layout `follow` instead of a count and spacing of its own (#39271). It
//! holds the pattern it follows, the hole the components sit in, and which hole each of its copies is
//! in. An older design has no such pattern and opens as it did, so no step is needed. The last release
//! opens a design that has one with a newer-format warning: it can't read the layout, so the copies stay
//! where they were saved, and it keeps the feature as it is when it saves the design.
