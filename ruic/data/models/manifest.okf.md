---
id: model-manifest
type: model-manifest
version: 1
status: approved
verified: 2026-11-19
---

# Model manifest (sizes verified from bartowski GGUF releases, llama.cpp b3772)

| Model | Q4_K_M | Q5_K_M | Q8_0 | Role |
| --- | --- | --- | --- | --- |
| Qwen2.5-3B-Instruct | 1.93 GB | 2.22 GB | 3.29 GB | orchestrator |
| Qwen2.5-Coder-1.5B-Instruct | 0.99 GB | 1.13 GB | 1.65 GB | coder |
| Qwen2.5-1.5B-Instruct | 0.99 GB | 1.13 GB | 1.65 GB | critic |
| Qwen2.5-Coder-7B-Instruct | 4.68 GB | 5.44 GB | 8.10 GB | tier B |

Install with `ruic models` for the roster and `ruic models verify` to compute
SHA-256 checksums of installed GGUF files. The agent never downloads models at
generation time. Sources are listed in the Master Implementation Plan, section 15.4.
