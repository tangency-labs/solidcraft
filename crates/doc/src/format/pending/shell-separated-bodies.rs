//! Shell results now separate newly disconnected material regions into named bodies, as
//! Boolean cuts already do. Cavities remain with their containing region. This result
//! correction changes the visible body count on rebuild, with no legacy switch. Older
//! designs also receive the correction. The last release opens a newer design with a
//! warning and preserves unknown data; rebuilding there can recombine the shell pieces.
