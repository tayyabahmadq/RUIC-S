---
id: typescript
type: pack
version: 1
pack_semver: 0.4.0
status: approved
toolchain:
  check: tsc --noEmit --pretty false
  lint: eslint . --format json
  test: node --test
  format: prettier --check .
  lockfile: package-lock.json
verifiers_required: 1
ast_queries:
  - ts-export-signature.scm
eval_tasks:
  - ts-api-client-01
  - ts-openapi-types-01
---

<!-- section:standards -->
Strict TypeScript. All API clients are generated from the OpenAPI contract;
never hand-write request shapes. No `any`. Unknown fields are rejected at the
boundary.

<!-- section:tool-usage -->
`tsc --noEmit` is the verifier. ESLint with the JSON formatter feeds the repair
loop.

<!-- section:idioms -->
Use `satisfies` for contract-derived literals. Prefer `Result`-style error
unions over thrown exceptions in domain code.
