# RUIC — Merged System Architecture

This repository now contains **one product with three cooperating layers**. The merge is
integrative rather than a rewrite: each original project keeps its own code, tests and
governance rules, and a thin, well-defined bridge makes them behave as one system.

## The three layers

| Layer | Directory | What it contributes |
| --- | --- | --- |
| Native desktop Control Deck | `ruic/src/gui.rs` + `ruic/src/bin/ruic-deck.rs` (Rust/egui) | Chat, Overview, Command, Findings, Crew and Preview views rendered natively; reads the same event log, pipeline and model roster as the CLI. **Default desktop entry point.** |
| Local-first generation agent | `ruic/` (Rust, single binary) | Master Plan v1.1 pipeline: OKF memory, pager, packs, structured interview, contract IR + deterministic renderers, scaffold-first generation, ReAct tool loop, five verification tiers, security contract, Phase 0 eval gate, placement validator |
| Multi-model orchestration engine | `opus-deck-software/` (TypeScript, frozen) | LEAD/ENGINEER/SECURITY crew, COMMONS Brain, State Contracts, Laya routing, Zeak economics, TRY BOX learning, collectors, audit and merge. Available via `ruic engine`, unused by the GUI by default. |
| Legacy Electron Control Deck | `app/` (Electron, unused by default) | Preserved unchanged ? still passes its 7-item gate and can point at the Rust bridge if needed. |

## How they are joined

### 1. Model runtime bridge (optional, for legacy consumers)

`ruic serve` starts a **loopback-only HTTP server** (`127.0.0.1:11435` by default) that
implements the subset of Ollama's API already used by the Control Deck and the engine:

- `GET /api/tags` — model roster
- `POST /api/embeddings` — deterministic hashed embeddings
- `POST /api/chat` — NDJSON streaming with exactly one terminal `done` chunk (engine rule R21/R24)
- `POST /api/generate` — legacy generation
- `POST /v1/chat/completions` — OpenAI-compatible SSE streaming, terminated by `[DONE]`
- `GET /ruic/v1/status`, `/context`, `/events`, `/contracts` — RUIC introspection

When the legacy Electron deck is used, set `OLLAMA_HOST=http://127.0.0.1:11435` before starting it. The
engine's injected `Transport`, the app's transport factory and all API-key handling stay
exactly where they are. Nothing in `app/` or `opus-deck-software/` had to be edited, so
the frozen-engine baseline (R18) and the bridge-contract tests remain valid.

With real GGUF models installed, the same backend can be the embedded llama.cpp backend.
Without them it uses the deterministic offline backend, so the whole merge is runnable with
zero downloads.

### 2. Shared on-disk state

`ruic::commons::CommonsStore` writes the same `COMMONS/STATE/*.json` files the TypeScript
Brain reads: `contracts.json`, `state.json`, `trybox.json`, `vectors.json`, `findings.json`,
plus `STATE/digest.md` and the append-only `DELTA/txn.jsonl`. Writes are atomic
(temp-file + rename) and carry `schema_version: 1.0.0`; an unknown major version is
rejected, matching the engine's `ContractValidationError` rule.

In the other direction, RUIC's own append-only `EVENTS.jsonl` is projected into
`STATE/digest.md` so the engine's Brain sees generation progress. RUIC's immutable
`.okf.md` documents remain the audit source of truth; the COMMONS files are the
language-neutral projection both runtimes can read.

### 3. Shared event vocabulary

RUIC events use the same envelope as the Control Deck bridge:
`{ id: "evt-000001", type, payload, at }`. Phase changes, task completions, findings,
routing and gate decisions are recorded once in the Rust event log and can be replayed
through `GET /ruic/v1/events` or `ruic memory events`.

### 4. One CLI

`scripts/ruic.ps1` (Windows) and `scripts/ruic.sh` (Linux/macOS) dispatch to:

- the Rust binary for `doctor`, `init`, `run`, `contracts`, `scaffold`, `verify`, `eval`,
  `packs`, `models`, `memory`, `serve`, `status`, `report`, `config`, `crew`;
- the engine CLI for `engine …`;
- both for `build` and `test`;
- `deck`, which launches the **native Rust Control Deck** (`ruic-deck`). No Electron, Node or bridge is needed; the GUI has an optional button to start the bridge for legacy clients.

## Data flow for a full run

```
brief -> [Rust] interview -> SPECIFICATION.okf.md (approved)
      -> [Rust] five-domain ARCHITECTURE.okf.md
      -> [Rust] Contract IR -> openapi.yaml / migration.sql / types.rs / security.okf.md
      -> [Rust] scaffold -> compiling workspace (todo!() stubs)
      -> [Rust] task graph -> ReAct loop (tools + critic) -> tasks + COMMONS contracts
      -> [Rust] 5 verification tiers -> REVIEW.okf.md
      -> [Rust] REPORT.okf.md + snapshot + COMMONS digest projection
      -> [Rust GUI] live event stream read directly from EVENTS.jsonl
```

The TypeScript crew can be used on the same `COMMONS/` directory for a second pass
(audit, remediation, merge) because both runtimes agree on the state schema.

## Running it

```powershell
# Windows (PowerShell)
powershell -ExecutionPolicy Bypass -File scripts\ruic.ps1 build
powershell -ExecutionPolicy Bypass -File scripts\ruic.ps1 doctor
powershell -ExecutionPolicy Bypass -File scripts\ruic.ps1 run --brief "payment API with JWT + Postgres" --yes
powershell -ExecutionPolicy Bypass -File scripts\ruic.ps1 deck   # native Rust GUI
```

```bash
# Linux / macOS
./scripts/ruic.sh build
./scripts/ruic.sh doctor
./scripts/ruic.sh run --brief "payment API with JWT + Postgres" --yes
./scripts/ruic.sh deck
```

## Verification

- Rust: `cargo test --manifest-path ruic/Cargo.toml` — 37 tests covering budgets, OKF,
  memory, pager/BM25, packs, question banks, contracts, scaffold, tool sandbox, ReAct,
  verification tiers, security, eval gate, bridge protocol and the full pipeline.
- Engine: `npm test` in `opus-deck-software/`.
- App: `npm test` in `app/` (bridge contract, reconstruction, keys, FreeLLM).
- Full gate: `scripts/ruic.ps1 test` then `npm run gate` in `app/`.

## Deliberate boundaries

1. The Rust binary makes **no external network calls** at generation time. `ruic serve`
   only binds loopback.
2. The offline backend is deterministic and produces compiling scaffold output; real
   model-quality evidence still requires the Phase 0 harness with actual GGUF files on
   the target hardware (plan section 10).
3. The embedded llama.cpp backend is an optional integration point (`llama` feature).
   The default build has no native dependencies so the merged system is always runnable.
4. The TypeScript engine remains frozen (R18). Integration is additive and lives in the
   Rust adapter plus launcher environment, not in engine source.


## Multi-model orchestration layer (new)

The Rust system now implements the missing collaboration layer directly:

- **Model-to-model messages** in `COMMONS/STATE/messages.json`, mirrored as
  `message.posted` events. Roles post notes to each other through a declarative
  `TopicBus` (`task.completed` ? security + lead, `task.failed` ? lead + critic +
  learning, `finding.raised` ? engineer, etc.). A `post_message` tool lets real
  models do the same inside the sandbox.
- **Model signatures** on every task: `{modelId, role, taskId, outputHash, at}`,
  stored in the State Contract and shown in the deck's task ledger.
- **Crew Chat view** in the native deck: signed message bubbles plus live
  role-based presence pills (`role ? status ? task`).
- **Hash-chained event journal** (`prev_hash` + SHA-256 per event) with
  `ruic verify-chain` and `ruic memory diff` for tamper evidence and snapshots.
- **BM25-ranked guides** per task instead of newest-first injection.
- **Crew health for all roles** in `ruic doctor` and the deck's Crew view.

Full details: `docs/ORCHESTRATOR-FEATURES.md`.
