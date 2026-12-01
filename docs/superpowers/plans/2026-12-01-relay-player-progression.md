# Relay Player Progression Implementation Plan

**Goal** Implement the approved [progression design](../specs/2026-12-01-relay-player-progression.md).

**Architecture** The C++ client reports attributed kills from the local lawn. The shared Rust room service sequences reports, calculates progress and returns it in room snapshots. The client uses that snapshot for the seed bank and HUD. The seed chooser uses the existing Imitater dialog.

**Constraints** Preserve workspace edits. Static validation only, including `cl /Zs` for changed C++ files. Keep bilingual strings and regenerate locale resources using the project procedure.

1. Add the match-scoped room command `M match_id KILL sequence kind`. Acknowledge with `KILLED sequence`. Start sequence at 1 for each member and match. Accept repeats without awarding again. Append the recipient's `level xp` to `ROOM` after the mower mask for compatibility with clients that stop after the mask. Store per-player entry/current progress in the room and commit progress on victory.
2. Implement client queueing and parse the optional `ROOM` progress into `RelayClient::RoomInfo`. `RelayClient::ReportKill(ZombieType)` takes the local zombie type. Retain queued events through connection loss, flush in order, and wait for them before reporting a clear.
3. Attribute plant and hypnotized-zombie kills at lethal paths. Apply progression with the normal board update and initial layout. Grow the bank without reinitializing existing packets. Draw the green HUD below the bank, using the room’s member name and avatar. Verify 6 and 10 slot layouts, and suppress local HUD while viewing teammates.
4. Remove the relay-only Imitater selection screen. Drive the built-in chooser from eligible owned cards during equip and use the original chosen seed’s copy type when writing packets. Handle closing the dialog, re-equipping, and short available decks.
5. Update protocol and play docs, regenerate locale resources, and validate changes statically. Review duplicate and out-of-order reports, the last kill before clear, reconnect, match isolation, high-level slot growth, and Imitater selection and deselection.
