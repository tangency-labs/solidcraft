//! A design's properties can carry `cache_level`: a whole number from 1 to 9, the Deflate level
//! every save of that design compresses its saved model at (`metadata.cache_level`, #19988). It is
//! saved only when set. An older design has none and saves at the default level, as it did; every
//! release reads a saved model written at any level. The last release opens a design that has it
//! with a warning about the newer format and keeps the key, which it doesn't read, when it saves.
