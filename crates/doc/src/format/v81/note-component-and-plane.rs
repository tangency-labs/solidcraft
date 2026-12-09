//! Save each note's component (`component`, left out for the root) and the annotation plane it lies
//! on (`plane`, left out when it has none), RFC 0025 §4.1. Older designs' notes have neither and
//! open exactly as before: the root's, on no plane, and nothing is rewritten. The last release
//! warns about the newer format number and opens the design; it reads each note without the two
//! fields, so they are lost if it saves the design.
