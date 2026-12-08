# RUIC — Multi-model orchestration layer

This document describes the orchestration features added on top of the Rust
agent. They turn the "models coordinate through shared memory" design into a
visible, signed, replayable conversation without ever letting one model call
another directly.

## 1. Model-to-model message bus

- Messages live in `COMMONS/STATE/messages.json` with envelope
  `{"schemaVersion":"1.0.0","messages":[...]}` — readable by both runtimes.
- Every post also appends a `message.posted` event to `EVENTS.jsonl`, so the
  conversation is part of the same append-only journal as phases and tasks.
- Message shape: `id`, `fromModel`, `fromRole`, `toModel`, `toRole`, `channel`
  (`task` / `review` / `security` / `learning` / `general`), `body`, `taskId`,
  `at`, and a signature.
- The coder tool surface includes `post_message`, so a real model can leave a
  note for another role inside the sandbox; the offline backend emits the same
  turns deterministically via the topic router.

## 2. Declarative topic wiring

`TopicBus` holds `event type -> [subscribed roles]`. Default wiring:

| Event | Subscribers |
| --- | --- |
| `phase.change` | engineer, security, learning |
| `task.claimed` | lead, security |
| `task.completed` | lead, security, learning |
| `task.failed` | lead, critic, learning |
| `finding.raised` | engineer, lead |
| `finding.resolved` | security, lead |
| `gate.approved` | engineer, security |
| `run.completed` | lead, security, learning |

`bus.subscribe(topic, role)` is additive, so new roles (e.g. an auditor) can be
wired without code changes to the pipeline. Concrete mappings produce useful
turns: completed task → engineer tells security "audit the diff" and tells the
lead "done in N steps"; failure → engineer asks the lead to re-scope and asks
learning to record the signature; a raised finding → security tells the
engineer exactly where to fix it.

## 3. Model signatures

Every completed task is signed by the model that performed it:

```
{ modelId, role, taskId, outputHash: sha256(final model output), at }
```

The signature is stored in the COMMONS State Contract's `signatures` array
(an additive field the engine's zod schema safely strips) and in the
`task.completed` event payload. The native deck shows `signed by <model> · hash
<prefix>` in the task ledger and on every crew-chat bubble.

## 4. Crew chat view and presence

The native Rust deck (`ruic deck`) now has a **Crew Chat** view rendering
signed model turns as bubbles, grouped by channel, with role-based presence
pills (`◉ role · status · task`) in the top bar and in the chat view. Presence
events are emitted when an engineer starts/finishes a task and when the critic
reviews an escalation.

## 5. Hash-chained journal

`EVENTS.jsonl` is now tamper-evident: each event carries `prev_hash` and
`hash = sha256(prev_hash | id | type | payload | at)`. Genesis uses 64 zeros.
Legacy journals are upgraded on open. Verify with:

```powershell
ruic verify-chain
ruic memory verify-chain
```

`memory diff` compares the current snapshot with the previous one and reports
added/removed/changed entities. The previous snapshot is preserved at
`SNAPSHOT.prev.json` on every rebuild.

## 6. Per-task guide ranking

Verified guides from `COMMONS/STATE/guides.md` are no longer injected
newest-first. `Pager::rank_snippets` scores each guide against the actual task
text with BM25 and only the top two are added to that task's context.

## 7. Crew health for every role

`ruic doctor` and the deck's Crew view probe **all** roles (lead, engineer,
security, critic, learning, system) rather than only the lead. A role is
healthy when its backend can serve it; the deterministic offline backend always
serves all roles, so the system remains fully functional with zero model files.

## CLI surface

```
ruic messages            # signed crew conversation
ruic verify-chain        # journal integrity
ruic memory diff         # snapshot delta
ruic memory verify-chain # same check under the memory verb
```

All data is local, append-only where it matters, and shared with the frozen
TypeScript engine through the same COMMONS conventions.
