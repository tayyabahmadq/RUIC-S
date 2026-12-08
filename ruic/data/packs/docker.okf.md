---
id: docker
type: pack
version: 1
pack_semver: 0.2.0
status: approved
toolchain:
  check: docker build --check .
  lint: hadolint --format json Dockerfile
  test: docker run --rm image /health
  format: ""
  lockfile: Cargo.lock
verifiers_required: 1
ast_queries: []
eval_tasks:
  - docker-build-01
---

<!-- section:standards -->
Multi-stage build. Non-root user. Healthcheck present. No secrets in layers.

<!-- section:tool-usage -->
`docker build --check` is the verifier. Deferred to v1.1 per the scope ladder;
deployment is generated as instructions in v1.
