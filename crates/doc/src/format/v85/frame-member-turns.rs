//! A Frame Member can turn each of its members about its own line: `turns` on a `frame_member`
//! feature, each member's own turn in degrees by its line's (or pair's) id, added to its group's
//! angle, saved only for a member turned by something other than whole turns. Older designs need
//! no transformation: they have no `turns`, and every member is placed as before. The last
//! release warns about the newer format, opens the design with those members unturned, and drops
//! `turns` when it saves.
