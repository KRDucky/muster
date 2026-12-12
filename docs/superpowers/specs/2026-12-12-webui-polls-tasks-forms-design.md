# Web client: polls, tasks and forms (PR 5a) — design

Part of the live-wiring series (`2026-12-11-webui-live-wiring-design.md`): server-tagged ids
`<origin>|<id>`, unwired services reject `not_available`, every id routes to its server.
PR 5 is split: **5a** (this) wires the channel-scoped tools; **5b** rebuilds the calendar and
availability around the server's occurrence and UTC-hour model.

## Why

Testers can create poll, list, form and application channels on the alpha server, but the
screens show mock data or "not available", and there is no way to create a poll, a task or a form.

## Goals

- **Polls** (API.md "Polls"): a poll channel lists its polls newest first with counts, the total
  and my vote; I vote, change or withdraw my vote; anyone who may post creates a poll (question,
  2–10 options, optional closing time); the author or the community owner closes or deletes it.
  Closed polls show results only.
- **Tasks** (API.md "Task lists"): a list channel shows open tasks then done ones; anyone who may
  post adds a task (title, assignee from the community's members, due day, priority), completes
  or reopens it, changes its assignee, due day and priority; the creator or the owner deletes it.
  **My tasks** lists my personal tasks and the tasks assigned to me on every signed-in server
  (servers that did not answer are named), and adds personal tasks on a chosen server.
- **Forms and applications** (API.md "Forms"): a member answers the channel's form, sees their
  status (submitted / pending / approved / denied) and the server's per-field refusals under each
  field; a decided application is read-only. The owner creates and edits the form (title,
  description, fields: label, kind text/long text/choice, required, choices, help) and reviews
  responses, approving or denying applications.
- Polls and task lists refresh every 30 seconds while shown (the server sends no realtime events
  for them) and after each of my changes.

## Non-goals

Calendar and availability (PR 5b); poll results by voter (votes are secret); task search or
filters; form field `minLength` editing and reordering beyond add/remove; real permission
checks beyond "community owner" (roles come with PR 7).

## How

- `CollaborationService` grows to the server's operations: polls (`listPolls`, `createPoll`,
  `vote`, `closePoll`, `deletePoll`), tasks (`listTasks`, `createTask`, `updateTask`,
  `deleteTask`), forms (`getForm` → `null` before one is saved, `saveForm`, `submitForm`,
  `listResponses`, `decideResponse`). The live adapter covers all of it with forums, so nothing in
  collaboration stays `not_available`.
- Models follow the server: `Poll` gains `authorId`, `totalVotes`; counts include my vote.
  `TaskItem` gains `creatorId`. `FormDefinition` gains `myStatus`; new `FormResponse`.
- Moderation shows for the author/creator or the community owner (`canManageStructure`), as in
  forums.

## Left to the builder

Layout of the creation forms and the response list, copy beyond the above.
