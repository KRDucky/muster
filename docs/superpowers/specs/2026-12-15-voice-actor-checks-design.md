# Voice PR 3 and 4: checks into each community's task, then batched checks — design

Approved by Ian on 2026-12-15 (option 2: split into two PRs). Follows
`2026-12-14-voice-community-actor-design.md` ("Delivery" item 3) and the items PR 2 (#160) moved to PR 3.

## Why

Ian's ask after #153: "simplify the design or spread it out ... so you dont have collisions". PRs 1 and 2 gave each
community its own media task and routing task. The checks that guard voice actions still run outside those tasks,
so a race can slip in between a check and the action. PR 3 closes those windows. PR 4 makes the checks cheap.

## Goals

- PR 3: every check that guards a voice action runs inside the community's task, right before the action.
- PR 4: a routing pass and the 15 s check each work out permissions with a few queries, not one per member, and one
  stuck community never delays another's 15 s check.
- No change to the web client, the HTTP/WS API, the database schema or private calls.

Non-goals: new voice features; changing who may hear whom. Anti-goals: behaviour changes hidden in either PR; a
batched answer that ever differs from the per-member check.

## Approaches considered

1. **One PR with all four items.** Finishes the series at once, but a large diff; #160 showed a wide scope keeps
   review finding edge cases.
2. **Two PRs — chosen.** PR 3 is correctness (checks and transmissions into the tasks, with race tests). PR 4 is
   performance (batched permissions, parallel 15 s check). Each is reviewed for one concern, and the Postgres review
   applies to PR 4 alone.

## PR 3: checks into the community's task

**Transmissions (whispers, broadcasts, nets).** The shared `transmit::Transmissions` map becomes part of the
community's routing task state (`Routes`).
- `POST /voice/transmit` runs inside the routing task: read the speaker's voice state, check the server mute and
  `transmit::check`, then record. A speaker no longer in this community gets today's 409 "Join a voice channel
  first".
- Ending a transmission (`DELETE /voice/transmit`, join, leave, moderation, the routing pass) also runs in the task.
- Ordering rule: join and move write the new voice state first, then end the transmission. So a start that read the
  old channel is ended after it, and a start that runs later reads the new channel. Today the end comes first; this
  order is the fix for window 1.

**Media actions.** Creating a transport, producing, and WHIP publish check `voice.connect` (and `may_send` for
produce and publish) inside the community's media task, in the same job that acts. `media::revoke` closes members
from inside that task too. A kick then either fails the create's check or is followed by a revoke that closes the
new transport (window 2).

**15 s check.** "Joined voice but never connected media" is decided inside the community's media task: read who has
media and take out the rest in the same job, so a connect cannot land between the read and the take-out (window 3).
`take_out` keeps its `joined_at` guard.

**Tests.** One red→green test per window, shown red by reverting the piece it guards (red-green-revert, as the
first design says), using test-only pause points: a move during whisper start, a kick during transport
create, and the 15 s check versus a fresh connect. Existing voice, whisper, net, moderation and media tests stay green.

## PR 4: batched checks

- A permission snapshot for one community (owner, suspended/deleting, members, their roles, the roles, overrides,
  channel placement), loaded with a few queries on one connection, answering `has(user, channel_or_community,
  permission)` in memory. It generalises `permissions::channel_viewers`.
- The routing pass, `transmit::check`/`audience` inside the pass, and `media::revoke` use the snapshot.
- `rooms::reconcile_with` checks communities concurrently, each bounded by a timeout; a timed-out community is logged
  and tried again next interval.
- Parity test: on a fixture with mixed roles, user and role overrides at group, category and channel, a suspended
  community and a deleting one, the snapshot's answers equal `check_in_shared`'s for every (user, place, permission).

## Left to the builder

Names, the request shapes, the reconcile timeout value, and how tests hold a task mid-request (PR 1's `hold` is
the precedent).
