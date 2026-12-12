# Web client: polls, tasks and forms — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Polls, task lists (and My tasks) and forms/applications work against the real server in the web client.

**Architecture:** A live `collaboration` adapter (`services/http/collaboration.ts`) for polls, tasks and forms joins the forums adapter; the channel views in `ChannelViews.tsx` gain creation and moderation.

**Tech Stack:** React 19, TanStack Query, vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-12-webui-polls-tasks-forms-design.md`

## Global Constraints

- Ids tagged `<origin>|<id>`; calls go to the id's server; ids from another server rejected `invalid_id` before any request.
- Poll: question 1–300, 2–10 options of 1–100, `closesAt` future and ≤ 1 year. Task title 1–200; `due` `YYYY-MM-DD`; priority `high|medium|low`. Form: 1–20 fields; field id `[a-z0-9_-]{1,40}` unique; choice 2–20 options.
- Polls and task lists refetch every 30 s while mounted.
- Commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Test command: `cd app && npm run -s typecheck && npx vitest run`.

## Review Focus

1. A task assigned to me on server B appears in My tasks while signed in to A and B, and completing it goes to B.
2. A form answer refused by the server shows each `answers.<field>` message under its field and keeps the answers.
3. Voting twice quickly or withdrawing a vote leaves the counts as the server says, not double-counted locally.
4. A form channel with no form yet shows "no form" (not an error) and lets the owner create one.
5. Assigning a task to someone who has left shows the server's refusal.

---

### Task 1: Live collaboration service

**Files:** Create `app/src/services/http/collaboration.ts` (+ test). Modify `services/types.ts` (CollaborationService), `types/models.ts` (Poll, TaskItem, FormDefinition, FormResponse), `services/http/forums.ts` (`liveCollaboration` takes both), `createHttpServices.ts`, mocks.

**Interfaces — Produces:**
- `listPolls(channelId): Poll[]` (all pages); `createPoll(channelId, { question, options: string[], closesAt?: string | null }): Poll`; `vote(pollId, option: number | null): Poll`; `closePoll(pollId): Poll`; `deletePoll(pollId): void`
- `listTasks(channelId: Id | null): TaskItem[]` (null: `GET /tasks` on every signed-in server, left-out reported as `tasks`); `createTask(channelId: Id | null, input: { title; assigneeId?: Id | null; due?: string | null; priority?: TaskItem['priority'] }, serverId?: string): TaskItem`; `updateTask(id, patch: Partial<Pick<TaskItem, 'title' | 'assigneeId' | 'due' | 'priority' | 'done'>>): TaskItem`; `deleteTask(id): void`
- `getForm(channelId): FormDefinition | null` (404 → null); `saveForm(channelId, { title, description, fields }): FormDefinition`; `submitForm(channelId, answers): FormDefinition`; `listResponses(channelId): FormResponse[]`; `decideResponse(responseId, 'approve' | 'deny'): void`
- `FormResponse { id; channelId; userId; fields: FormField[]; answers: Record<string,string>; status: 'submitted'|'pending'|'approved'|'denied'; reviewerId: Id|null; createdAt }`

- [ ] Tests: each route and body; ids tagged (poll author, task creator/assignee, response user); vote sends `{ option }` (null withdraws) and returns the server's poll; `listTasks(null)` merges servers and reports one that failed; `createTask(null, …, B)` posts `/tasks` on B; `updateTask` sends `assigneeId` untagged and refuses another server's id; `getForm` → null on 404; `submitForm` rejects with the server's fields intact.
- [ ] RED, implement, GREEN. Commit `feat(web): polls, tasks and forms from the server`.

### Task 2: Polls

**Files:** `ChannelViews.tsx` PollView (+ `PollView.test.tsx`); `hooks/queries.ts` (`usePolls` refetch 30 s).

- [ ] Tests: counts and percentages from the server (`totalVotes`), my vote pressed; clicking my vote withdraws (`vote(id, null)`); New poll sends question, trimmed non-empty options and no `closesAt` when blank; author sees Close and Delete, others do not; closed poll disables voting and says Closed.
- [ ] RED, implement, GREEN. Commit `feat(web): create, vote and close polls`.

### Task 3: Tasks

**Files:** `ChannelViews.tsx` TaskListView (+ `TaskListView.test.tsx`); `OverviewPanels.tsx` MyTasksPanel; `hooks/queries.ts` (`useTasks` refetch 30 s).

- [ ] Tests: add a task with assignee (member list of the channel's community), due day and priority; complete/reopen; change assignee; creator sees Delete; My tasks shows tasks from two servers and adds a personal task on the chosen server; server refusal shown.
- [ ] RED, implement, GREEN. Commit `feat(web): manage task lists and my tasks`.

### Task 4: Forms and applications

**Files:** `ChannelViews.tsx` FormView → new `features/channels/FormViews.tsx` (FormView, FormBuilder, FormResponses) (+ test).

- [ ] Tests: no form → member sees "No form yet", owner sees Create form; builder saves fields (text, long text, choice with options, required); answering shows field errors from `ApiError.fields['answers.<id>']`; status line per `myStatus`; decided application is read-only; owner sees Responses with Approve/Deny for pending application responses.
- [ ] RED, implement, GREEN. Commit `feat(web): build, answer and review forms`.

### Task 5: Walkthrough

- [ ] Live (alice in browser, bob via API): poll channel → create poll → bob votes → alice sees counts after refresh → close; list channel → add task assigned to bob → bob completes → alice sees done; My tasks shows a task bob assigns to alice; application channel → alice builds form → bob applies with a missing required answer (400) then properly → alice approves → bob status approved. Screenshots to `/mnt/tank/claude-vms/artifacts/muster-webui-polls/`.
