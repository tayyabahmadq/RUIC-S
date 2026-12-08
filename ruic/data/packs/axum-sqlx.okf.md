---
id: axum-sqlx
type: pack
version: 1
pack_semver: "0.7"
status: approved
model_ref: null
toolchain:
  check: cargo check --message-format=json
  lint: cargo clippy --all-targets -- -D warnings
  test: cargo test --no-fail-fast
  format: cargo fmt --check
  lockfile: Cargo.lock
verifiers_required: 2
ast_queries:
  - rust-handler-signature.scm
eval_tasks:
  - axum-handler-jwt-01
  - axum-handler-validation-01
  - sqlx-migration-01
  - sqlx-parameterized-query-01
---

<!-- section:standards -->
Pinned to axum 0.7 and sqlx 0.8 (versions are pinned here and in the scaffold
manifest so the patterns the model sees are the patterns that compile). Every
route is registered in the State router. Middleware order: trace -> auth ->
authorization -> validation -> handler.

<!-- section:tool-usage -->
Use `sqlx::query_as::<_, T>` with bind parameters; never format SQL strings.
Migrations live in migrations/0001_init.sql and are rendered from Contract IR.

<!-- section:idioms -->
Pinned axum 0.7 idiom: `Router::new().route("/health", get(health))` with
`State<AppState>` and `Json<T>` extractors. Return `StatusCode` plus `Json` for
errors. Use `axum::extract::rejection::JsonRejection` for strict validation with
unknown-field rejection.

<!-- section:diagnostics_map -->
axum handler signature error: check extractor order (State must precede body).
sqlx macro error: run against DATABASE_URL or use the offline metadata cache.
