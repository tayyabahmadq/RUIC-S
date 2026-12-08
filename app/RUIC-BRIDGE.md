# Control Deck ↔ RUIC bridge

No source file in this app was changed by the merge. Instead, the unified launcher
(`scripts/ruic.ps1 deck` / `scripts/ruic.sh deck`) starts the Rust agent's loopback
bridge and sets:

```
OLLAMA_HOST=http://127.0.0.1:11435
```

The existing transport factory and the frozen engine therefore keep using the Ollama
endpoints they already know, but the responses come from the Rust agent. The bridge
implements:

- `/api/tags`, `/api/embeddings`, `/api/chat`, `/api/generate`
- `/v1/chat/completions` (SSE, terminated by a single `[DONE]`)
- `/ruic/v1/status`, `/ruic/v1/context`, `/ruic/v1/events`, `/ruic/v1/contracts`

The engine rule that every consumer stops at the first `done`/`[DONE]` chunk is honoured.
API keys never cross the bridge; the bridge is loopback-only and makes no outbound calls.

Open `http://127.0.0.1:11435/ruic/v1/status` while the deck is running to see the Rust
side's budget and placement report. Full merge details are in `../docs/MERGED-SYSTEM.md`.
