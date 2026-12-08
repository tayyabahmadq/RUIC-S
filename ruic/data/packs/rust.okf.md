---
id: rust
type: pack
version: 1
pack_semver: 1.2.0
status: approved
model_ref: null
toolchain:
  check: cargo check --message-format=json
  lint: cargo clippy --all-targets -- -D warnings
  test: cargo test --no-fail-fast
  format: cargo fmt --check
  lockfile: Cargo.lock
verifiers_required: 3
ast_queries:
  - rust-fn-signature.scm
  - rust-pub-struct.scm
eval_tasks:
  - rust-handler-01
  - rust-handler-02
  - rust-type-conversion-01
  - rust-test-completion-01
---

<!-- section:standards -->
Rust 2021 edition. Every public item has a doc comment. All database access uses
parameterized queries. No `unwrap()` in generated handlers; return `Result` with
a typed error. Never log secrets. Deny-by-default authorization on every route
except /health and /metrics.

<!-- section:tool-usage -->
Run `cargo check --message-format=json` after every task. Parse diagnostics as
JSON; fix the first error class before re-running. Use `cargo clippy -- -D
warnings` at component boundaries. `cargo test --no-fail-fast` at integration.

<!-- section:idioms -->
Prefer `Result<T, ApiError>` over panics. Use `#[derive(Debug, Clone,
PartialEq, Eq, Serialize, Deserialize)]` on contract types. Keep handler bodies
under 40 lines; delegate to the domain service. Async handlers return
`Result<Json<T>, ApiError>`.

<!-- section:diagnostics_map -->
E0308 type mismatch: check the Contract IR type against the rendered Rust type.
E0432 unresolved import: ensure the module is declared in lib.rs.
E0382 borrow of moved value: clone only at the boundary; prefer references.
