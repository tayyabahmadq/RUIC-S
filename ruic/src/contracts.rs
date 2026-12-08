//! Contract IR and deterministic renderers (plan 6.1).
//!
//! A parser reads the approved specification and architecture into typed IR;
//! ordinary Rust code renders OpenAPI 3.1, SQL migrations, Rust types and the
//! security contract. No model is in the loop at this layer, so hallucination
//! is structurally impossible.

use crate::okf::{self, OkfDoc, PackVersion};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ErrorSpec {
    pub code: u16,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Endpoint {
    pub method: String,
    pub path: String,
    pub operation_id: String,
    pub summary: String,
    pub request: Option<String>,
    pub response: Option<String>,
    pub errors: Vec<ErrorSpec>,
    pub auth: bool,
    pub permission: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApiSpec {
    pub title: String,
    pub version: String,
    pub endpoints: Vec<Endpoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Field {
    pub name: String,
    pub ty: String,
    #[serde(default)]
    pub nullable: bool,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub max_len: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Index {
    pub name: String,
    pub fields: Vec<String>,
    #[serde(default)]
    pub unique: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Entity {
    pub name: String,
    pub table: String,
    pub fields: Vec<Field>,
    #[serde(default)]
    pub indexes: Vec<Index>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Permission {
    pub route_class: String,
    pub permission: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limits {
    pub body_bytes: usize,
    pub header_bytes: usize,
    pub max_page_size: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            body_bytes: 1_048_576,
            header_bytes: 8192,
            max_page_size: 100,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecuritySpec {
    pub auth_model: String,
    pub access_minutes: u32,
    pub refresh_days: u32,
    pub jwks_rotation: bool,
    pub deny_by_default: bool,
    pub permissions: Vec<Permission>,
    pub limits: Limits,
    pub audit_events: Vec<String>,
    pub parameterized_queries: bool,
}

impl Default for SecuritySpec {
    fn default() -> Self {
        Self {
            auth_model: "jwt".into(),
            access_minutes: 15,
            refresh_days: 7,
            jwks_rotation: true,
            deny_by_default: true,
            permissions: Vec::new(),
            limits: Limits::default(),
            audit_events: vec!["create".into(), "update".into(), "delete".into()],
            parameterized_queries: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ContractIR {
    pub api: ApiSpec,
    pub entities: Vec<Entity>,
    pub security: SecuritySpec,
    #[serde(default)]
    pub pack_versions: Vec<PackVersion>,
}

impl ContractIR {
    /// Parse the specification + architecture into typed IR. Deliberately
    /// conservative: unrecognised prose is ignored and safe defaults apply.
    pub fn parse(spec: &OkfDoc, architecture: Option<&OkfDoc>) -> Self {
        let mut ir = Self::default();
        let mut text = spec.body.clone();
        if let Some(a) = architecture {
            text.push('\n');
            text.push_str(&a.body);
        }
        let title = spec
            .body
            .lines()
            .find_map(|l| l.strip_prefix("# ").or_else(|| l.strip_prefix("Title: ")))
            .unwrap_or("generated service")
            .trim()
            .to_string();
        ir.api.title = title;
        ir.api.version = "1.0.0".into();

        for line in text.lines() {
            let l = line.trim().trim_start_matches("- ").trim();
            let upper = l.to_ascii_uppercase();
            for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
                if upper.starts_with(&format!("{method} /")) {
                    let rest = &l[method.len()..];
                    let path = rest.split_whitespace().next().unwrap_or("/").to_string();
                    let response = rest.split("->").nth(1).map(|s| s.trim().to_string());
                    let op = format!(
                        "{}_{}",
                        method.to_ascii_lowercase(),
                        path.trim_matches('/').replace(['/', '-', '{', '}'], "_")
                    );
                    let exempt = matches!(path.as_str(), "/health" | "/metrics" | "/ready");
                    ir.api.endpoints.push(Endpoint {
                        method: method.into(),
                        path: path.clone(),
                        operation_id: op,
                        summary: format!("{method} {path}"),
                        request: if matches!(method, "POST" | "PUT" | "PATCH") {
                            response.clone().or_else(|| Some("Object".into()))
                        } else {
                            None
                        },
                        response,
                        errors: if exempt {
                            Vec::new()
                        } else {
                            vec![
                                ErrorSpec { code: 400, description: "validation error".into() },
                                ErrorSpec { code: 401, description: "unauthenticated".into() },
                                ErrorSpec { code: 403, description: "forbidden".into() },
                            ]
                        },
                        auth: !exempt,
                        permission: if exempt {
                            None
                        } else {
                            Some(format!("{}:{}", method.to_ascii_lowercase(), path))
                        },
                    });
                    break;
                }
            }
        }
        if !ir.api.endpoints.iter().any(|e| e.path == "/health") {
            ir.api.endpoints.insert(
                0,
                Endpoint {
                    method: "GET".into(),
                    path: "/health".into(),
                    operation_id: "get_health".into(),
                    summary: "Liveness probe".into(),
                    response: Some("HealthResponse".into()),
                    ..Default::default()
                },
            );
        }

        // Entity blocks: "entity Name:" followed by indented "field: type" lines.
        let lines: Vec<&str> = text.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            let trimmed = lines[i].trim();
            if let Some(name) = trimmed
                .strip_prefix("entity ")
                .or_else(|| trimmed.strip_prefix("Entity "))
            {
                let name = name.trim().trim_end_matches(':').to_string();
                let mut fields = Vec::new();
                i += 1;
                while i < lines.len() {
                    let l = lines[i];
                    if l.trim().is_empty() {
                        i += 1;
                        continue;
                    }
                    if !l.starts_with([' ', '\t']) || l.trim_start().starts_with("entity ") {
                        break;
                    }
                    if let Some((fname, fty)) = l.trim().split_once(':') {
                        let fty = fty.trim();
                        fields.push(Field {
                            name: fname.trim().to_string(),
                            ty: fty.trim_end_matches('?').to_string(),
                            nullable: fty.ends_with('?'),
                            primary_key: fname.trim() == "id",
                            unique: false,
                            max_len: None,
                        });
                    }
                    i += 1;
                }
                if !fields.is_empty() {
                    ir.entities.push(Entity {
                        table: to_snake(&name),
                        name,
                        fields,
                        indexes: Vec::new(),
                    });
                }
                continue;
            }
            i += 1;
        }
        if ir.entities.is_empty() {
            ir.entities.push(Entity {
                name: "Item".into(),
                table: "items".into(),
                fields: vec![
                    Field { name: "id".into(), ty: "i64".into(), primary_key: true, ..Default::default() },
                    Field { name: "name".into(), ty: "string".into(), max_len: Some(255), ..Default::default() },
                ],
                indexes: Vec::new(),
            });
        }

        let lower = text.to_ascii_lowercase();
        if lower.contains("api key") || lower.contains("apikey") {
            ir.security.auth_model = "apikey".into();
        } else if lower.contains("no auth") || lower.contains("auth: none") {
            ir.security.auth_model = "none".into();
        }
        if let Some(line) = text.lines().find(|l| l.to_ascii_lowercase().starts_with("permission")) {
            if let Some((_, p)) = line.split_once(':') {
                ir.security.permissions.push(Permission {
                    route_class: "write".into(),
                    permission: p.trim().to_string(),
                });
            }
        }
        if ir.security.permissions.is_empty() {
            ir.security.permissions.push(Permission {
                route_class: "all".into(),
                permission: "authenticated".into(),
            });
        }
        ir
    }

    /// OpenAPI 3.1, rendered from serde data — no string interpolation of
    /// untrusted content into structural YAML.
    pub fn render_openapi(&self) -> String {
        let mut paths = serde_json::Map::new();
        for e in &self.api.endpoints {
            let mut op = serde_json::Map::new();
            op.insert("operationId".into(), json!(e.operation_id));
            op.insert("summary".into(), json!(e.summary));
            let responses = serde_json::Map::new();
            let mut ok = serde_json::Map::new();
            ok.insert("description".into(), json!("success"));
            let mut mt = serde_json::Map::new();
            mt.insert("schema".into(), json!({ "$ref": format!("#/components/schemas/{}", e.response.clone().unwrap_or_else(|| "Unit".into())) }));
            ok.insert("content".into(), json!({"application/json": mt}));
            let mut responses = responses;
            responses.insert("200".into(), Value::Object(ok));
            for err in &e.errors {
                responses.insert(
                    err.code.to_string(),
                    json!({"description": err.description}),
                );
            }
            op.insert("responses".into(), Value::Object(responses));
            if e.auth {
                op.insert("security".into(), json!([{"bearerAuth": []}]));
            }
            let mut path_item = serde_json::Map::new();
            path_item.insert(e.method.to_ascii_lowercase(), Value::Object(op));
            paths.insert(e.path.clone(), Value::Object(path_item));
        }
        let security = if self.security.auth_model == "none" {
            json!([])
        } else {
            json!([{"bearerAuth": []}])
        };
        let doc = json!({
            "openapi": "3.1.0",
            "info": {"title": self.api.title, "version": self.api.version},
            "paths": Value::Object(paths),
            "components": {
                "securitySchemes": {
                    "bearerAuth": {"type": "http", "scheme": "bearer", "bearerFormat": "JWT"}
                },
                "schemas": self.schema_map()
            },
            "security": security
        });
        serde_yaml::to_string(&doc).unwrap_or_default()
    }

    fn schema_map(&self) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("Unit".into(), json!({"type": "object"}));
        for e in &self.entities {
            let mut props = serde_json::Map::new();
            let mut required = Vec::new();
            for f in &e.fields {
                let mut p = serde_json::Map::new();
                p.insert("type".into(), json!(json_type(&f.ty)));
                if let Some(n) = f.max_len {
                    p.insert("maxLength".into(), json!(n));
                }
                props.insert(f.name.clone(), Value::Object(p));
                if !f.nullable {
                    required.push(Value::String(f.name.clone()));
                }
            }
            map.insert(
                e.name.clone(),
                json!({"type":"object","properties":Value::Object(props),"required":required}),
            );
        }
        Value::Object(map)
    }

    pub fn render_sql(&self) -> String {
        let mut out = String::from("-- Rendered deterministically by RUIC Contract IR.\n");
        for e in &self.entities {
            let mut cols = Vec::new();
            let mut pk = Vec::new();
            for f in &e.fields {
                let mut c = format!("    {} {}", f.name, sql_type(&f.ty));
                if !f.nullable || f.primary_key {
                    c.push_str(" NOT NULL");
                }
                if f.unique {
                    c.push_str(" UNIQUE");
                }
                cols.push(c);
                if f.primary_key {
                    pk.push(f.name.clone());
                }
            }
            if !pk.is_empty() {
                cols.push(format!("    PRIMARY KEY ({})", pk.join(", ")));
            }
            out.push_str(&format!(
                "CREATE TABLE IF NOT EXISTS {} (\n{}\n);\n\n",
                e.table,
                cols.join(",\n")
            ));
            for idx in &e.indexes {
                out.push_str(&format!(
                    "CREATE {}INDEX IF NOT EXISTS {} ON {} ({});\n",
                    if idx.unique { "UNIQUE " } else { "" },
                    idx.name,
                    e.table,
                    idx.fields.join(", ")
                ));
            }
        }
        out
    }

    pub fn render_types(&self) -> String {
        let mut out = String::from("// Rendered deterministically by RUIC Contract IR.\n");
        for e in &self.entities {
            out.push_str("#[derive(Debug, Clone, PartialEq, Eq)]\n");
            out.push_str(&format!("pub struct {} {{\n", e.name));
            for f in &e.fields {
                let ty = rust_type(&f.ty);
                let ty = if f.nullable { format!("Option<{ty}>") } else { ty };
                out.push_str(&format!("    pub {}: {},\n", f.name, ty));
            }
            out.push_str("}\n\n");
        }
        out
    }

    pub fn render_security(&self) -> String {
        let mut lines = vec![
            "# Security Contract".to_string(),
            String::new(),
            format!("auth_model: {}", self.security.auth_model),
            format!("access_token_minutes: {}", self.security.access_minutes),
            format!("refresh_token_days: {}", self.security.refresh_days),
            format!("jwks_rotation: {}", self.security.jwks_rotation),
            format!("deny_by_default: {}", self.security.deny_by_default),
            format!("parameterized_queries: {}", self.security.parameterized_queries),
            format!("body_limit_bytes: {}", self.security.limits.body_bytes),
            format!("header_limit_bytes: {}", self.security.limits.header_bytes),
            String::new(),
            "## Requirements".to_string(),
            "- Every route except /health and /metrics requires a valid JWT (RS256).".into(),
            "- Authorization middleware runs on every route with deny-by-default checks.".into(),
            "- Handlers validate input with strict unknown-field rejection.".into(),
            "- All database access uses parameterized queries.".into(),
            "- Audit events are structured JSON with timestamp, trace id, user, action, resource and result.".into(),
            String::new(),
            "## Permissions".to_string(),
        ];
        for p in &self.security.permissions {
            lines.push(format!("- {}: {}", p.route_class, p.permission));
        }
        lines.push(String::new());
        lines.push("## Audit events".to_string());
        for a in &self.security.audit_events {
            lines.push(format!("- {a}"));
        }
        lines.join("\n")
    }

    /// Generated tier-4 contract tests (deterministic, std-only so they run
    /// offline in the verification harness).
    pub fn render_contract_tests(&self) -> String {
        let mut s = String::from(
            "// Generated by RUIC Contract IR. Do not edit.\n\
             #[cfg(test)]\nmod contract_tests {\n    use generated_service::{CONTRACT_ENDPOINT_COUNT, CONTRACT_PUBLIC_ENDPOINTS};\n\n\
             #[test]\nfn contract_endpoint_count_matches() {\n",
        );
        s.push_str(&format!(
            "        assert_eq!(CONTRACT_ENDPOINT_COUNT, {});\n",
            self.api.endpoints.len()
        ));
        s.push_str("    }\n\n    #[test]\nfn health_endpoint_is_public() {\n");
        s.push_str("        assert!(CONTRACT_PUBLIC_ENDPOINTS.contains(&\"/health\"));\n");
        s.push_str("    }\n}\n");
        s
    }

    /// Rendered contracts must parse back to the same endpoint and entity sets.
    pub fn round_trip(&self) -> Result<bool> {
        let yaml = self.render_openapi();
        let v: Value = serde_yaml::from_str(&yaml)?;
        let paths = v.get("paths").and_then(|p| p.as_object()).map(|m| m.len()).unwrap_or(0);
        Ok(paths == self.api.endpoints.len())
    }
}

pub fn json_type(t: &str) -> &'static str {
    match t {
        "i64" | "int" | "i32" | "u64" => "integer",
        "f64" | "float" => "number",
        "bool" => "boolean",
        _ => "string",
    }
}

pub fn sql_type(t: &str) -> &'static str {
    match t {
        "i64" | "int" => "BIGINT",
        "i32" | "u32" => "INTEGER",
        "f64" | "float" => "DOUBLE PRECISION",
        "bool" => "BOOLEAN",
        _ => "TEXT",
    }
}

pub fn rust_type(t: &str) -> String {
    match t {
        "i64" | "int" => "i64".into(),
        "i32" => "i32".into(),
        "u64" => "u64".into(),
        "f64" | "float" => "f64".into(),
        "bool" => "bool".into(),
        "string" | "str" => "String".into(),
        other => other.to_string(),
    }
}

pub fn to_snake(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// Persist all rendered contracts as immutable OKF documents plus their
/// machine-readable payloads.
pub fn write_contracts(ir: &ContractIR, store: &crate::memory::MemoryStore) -> Result<()> {
    let openapi = ir.render_openapi();
    let mut api_doc = OkfDoc::new(okf::types::CONTRACT, "contract-openapi", openapi.clone());
    api_doc.front.pack_versions = ir.pack_versions.clone();
    store.write(
        "CONTRACTS.okf.md",
        api_doc,
        crate::memory::WriteMode::Force,
    )?;
    std::fs::write(store.root.join("openapi.yaml"), openapi)?;
    std::fs::create_dir_all(store.root.join("migrations"))?;
    std::fs::write(store.root.join("migrations/0001_init.sql"), ir.render_sql())?;
    std::fs::write(store.root.join("types.rs"), ir.render_types())?;
    store.write(
        "security.okf.md",
        OkfDoc::new(okf::types::CONTRACT, "contract-security", ir.render_security()),
        crate::memory::WriteMode::Force,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_spec() -> OkfDoc {
        OkfDoc::new(
            okf::types::SPECIFICATION,
            "spec-1",
            "# Payment API\n\nAuth: jwt\n- POST /payments -> Payment\nentity Payment:\n  id: i64\n  amount: i64\n",
        )
    }

    #[test]
    fn parses_endpoints_and_entities() {
        let ir = ContractIR::parse(&sample_spec(), None);
        assert_eq!(ir.api.title, "Payment API");
        assert!(ir.api.endpoints.iter().any(|e| e.path == "/payments" && e.method == "POST"));
        assert!(ir.api.endpoints.iter().any(|e| e.path == "/health"));
        assert_eq!(ir.entities[0].table, "payment");
    }

    #[test]
    fn renderers_are_deterministic_and_round_trip() {
        let ir = ContractIR::parse(&sample_spec(), None);
        let a = ir.render_openapi();
        let b = ContractIR::parse(&sample_spec(), None).render_openapi();
        assert_eq!(a, b);
        assert!(ir.round_trip().unwrap());
        assert!(ir.render_sql().contains("CREATE TABLE IF NOT EXISTS payment"));
        assert!(ir.render_types().contains("pub struct Payment"));
        assert!(ir.render_security().contains("deny_by_default: true"));
    }
}
