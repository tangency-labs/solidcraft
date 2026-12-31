//! A line-to-circle distance dimension (`LineCircleDistance`) can carry `side`: `true` or `false`,
//! the side of the line it was placed on (#45442), omitted when unknown. Older designs have no
//! such key and measure from the centre's distance whichever side it is on, as before. The last
//! release opens a design that has it with a warning about the newer format and keeps the key,
//! which it doesn't read, when it saves.
