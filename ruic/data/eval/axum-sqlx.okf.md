---
id: axum-sqlx-eval
type: eval-set
version: 1
status: approved
pack: axum-sqlx
tasks: 20
---

# axum-sqlx eval tasks

- axum-handler-jwt-01: endpoint handler with auth and validation
- axum-handler-validation-01: strict unknown-field rejection
- sqlx-migration-01: migration from entity contract
- sqlx-parameterized-query-01: repository query with bind parameters
- axum-error-mapping-01: typed error to status code
- axum-state-01: State extractor wiring
- sqlx-transaction-01: transactional write
- axum-openapi-01: handler matches OpenAPI contract
- axum-health-01: public health route
- axum-audit-01: structured audit event emission
- (10 additional regression tasks derived from the four base kinds)
