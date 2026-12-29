//! Save the design's bend notes (`bend_notes`, RFC 0025 §4.6): each one's id, the bend's inner face
//! by persistent name, and where it shows (`component`, `plane`, `at`, `hidden`, each left out at
//! its default). The note's text is read from the bend and never saved. Older designs have none
//! and open exactly as before; nothing is rewritten. The last release warns about the newer format
//! number and opens the design without them, so they are lost if it saves the design.
