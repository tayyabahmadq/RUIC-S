---
id: k8s
type: pack
version: 1
pack_semver: 0.2.0
status: approved
toolchain:
  check: kubectl apply --dry-run=client -f manifest.yaml
  lint: kubeval manifest.yaml
  test: ""
  format: ""
  lockfile: Cargo.lock
verifiers_required: 1
ast_queries: []
eval_tasks:
  - k8s-manifest-01
---

<!-- section:standards -->
Requests and limits set. Liveness and readiness probes. deny-by-default
NetworkPolicy. Deferred to v1.1 per the scope ladder.
