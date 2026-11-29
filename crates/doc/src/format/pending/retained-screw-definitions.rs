//! The model cache can hold offset screw-sweep faces as their exact construction, with the
//! source profile, signed offset, certified spline net and the half angle of each span. An edge
//! can hold its parametric curve on such a sweep or refer to one shared by other edges.
//! Older cached geometry keeps its existing surfaces and curves. No timeline upgrade is needed.
//! The last release warns about the newer format. It skips a cached body with an unknown record
//! kind, rebuilds the model from its timeline, and retains the newer design data when saving.
