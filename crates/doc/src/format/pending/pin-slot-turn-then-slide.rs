//! A pin-slot joint can save `turn_then_slide`. Its slide stays at its minimum until the
//! angle reaches its maximum, and the angle stays there until the slide returns. Older
//! designs leave both motions independent. The last release warns about the newer format,
//! opens what it can read and keeps the fields it does not understand.
