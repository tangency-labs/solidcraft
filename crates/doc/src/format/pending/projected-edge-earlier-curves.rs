//! A sketch link that projects a model edge can save `earlier_curves`: for a curve that took the
//! place of others when the edge moved and its pieces were laid out anew, the ids of those (#26530).
//! It is saved when the sketch is edited after that. Walls, and the rounds on them, saved under the
//! ids of the curves that are gone are found by it. An older design has none; its curves are still
//! those its features were made from, and it gets them when they are laid out anew.
//! The last release warns about the newer format number, opens what it can read and keeps the rest:
//! it ignores `earlier_curves`, and such a round asks for its edge again, as it did there before.
