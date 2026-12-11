//! A dimension's corner can name one edge, with `end_of_first: "alone"`: the end of that edge that
//! no other edge of its body reaches, as where a revolved face closes on its axis, a dome's tip
//! (#30320). Written only when such a point or edge is picked as a corner. An older drawing has
//! none: its corners name 2 to 16 edges and read as they did. The last release can't read the
//! value, so it warns about the newer format number, sets such a dimension (or note, or centre
//! line) aside and keeps it through a save, and opens the rest.
