//! A pitch circle can draw its radial centre lines from the circle's centre out through each hole
//! (`from_centre: true` in its record). It is left out when the lines cross their holes alone, as
//! those of every older drawing do, so older drawings look as before and nothing is rewritten. The
//! last release warns about the newer format number and opens the drawing without such a pitch
//! circle, whose record it can't read, and keeps the record when it saves.
