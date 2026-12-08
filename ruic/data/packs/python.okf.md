---
id: python
type: pack
version: 1
pack_semver: 0.3.0
status: approved
toolchain:
  check: mypy --strict .
  lint: ruff check --output-format json
  test: pytest -q
  format: black --check .
  lockfile: requirements.lock
verifiers_required: 1
ast_queries:
  - py-function-signature.scm
eval_tasks:
  - py-handler-01
  - py-type-conversion-01
---

<!-- section:standards -->
Python 3.12 with strict type hints. Every function has annotations. All SQL is
parameterized.

<!-- section:tool-usage -->
`mypy --strict` is the verifier. `ruff check --output-format json` feeds the
repair loop.

<!-- section:idioms -->
Use `Result[T, E]`-style union returns instead of broad exceptions. Dataclasses
for contract types.
