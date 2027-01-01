//! `appearances.features` holds the appearance given to a feature, by the feature's id: it shows on
//! the faces that feature made, wherever later features cut, copy or move them (#45714). A design
//! without it has none and keeps its bytes. No step is needed. The last release warns about the
//! newer format, shows those faces in the look of their body, and keeps the field when saving. If the
//! design's last other appearance is cleared there, it says that the field could not be kept.
