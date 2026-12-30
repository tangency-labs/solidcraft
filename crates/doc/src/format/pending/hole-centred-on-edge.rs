//! A Single hole, a cylinder or a cone placed by one reference edge may be centred on that edge:
//! the reference then saves `centred: true`, and the feature stands opposite the edge's middle at
//! its distance. References without it are read and rebuilt as before. No design is rewritten. The
//! last release warns about the newer format number and puts the feature at its distance from the
//! edge, where it was when it was saved.
