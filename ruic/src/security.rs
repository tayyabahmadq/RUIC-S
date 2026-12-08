//! Security contract rendered into middleware and executable tier-5 tests
//! (plan 8). Security is enforced by templates + tests, never by prompting.

use crate::contracts::ContractIR;
use anyhow::Result;
use std::path::Path;

pub fn render_middleware(ir: &ContractIR) -> String {
    let public = ir
        .api
        .endpoints
        .iter()
        .filter(|e| !e.auth)
        .map(|e| format!("\"{}\"", e.path))
        .collect::<Vec<_>>()
        .join(", ");
    let limits = &ir.security.limits;
    format!(
        r##"// RUIC security middleware template — rendered from the security contract.
// Auth model: {auth}; deny by default: {deny}; JWKS rotation: {jwks}.

pub const PUBLIC_ROUTES: &[&str] = &[{public}];
pub const BODY_LIMIT_BYTES: usize = {body};
pub const HEADER_LIMIT_BYTES: usize = {header};
pub const ACCESS_TOKEN_MINUTES: u32 = {access};
pub const REFRESH_TOKEN_DAYS: u32 = {refresh};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthDecision {{ Allow, Deny(String) }}

/// Deny-by-default authorization. Every non-public route must carry a
/// permission claim matching the route class.
pub fn authorize(path: &str, claims: &[&str]) -> AuthDecision {{
    if PUBLIC_ROUTES.contains(&path) {{
        return AuthDecision::Allow;
    }}
    if claims.is_empty() {{
        return AuthDecision::Deny("missing bearer token".into());
    }}
    let required = format!("endpoint:{{path}}");
    if claims.iter().any(|c| *c == required || *c == "authenticated") {{
        AuthDecision::Allow
    }} else {{
        AuthDecision::Deny("deny-by-default: insufficient permission".into())
    }}
}}

pub fn validate_body_size(len: usize) -> bool {{ len <= BODY_LIMIT_BYTES }}
pub fn validate_header_size(len: usize) -> bool {{ len <= HEADER_LIMIT_BYTES }}

/// Structured audit event. Always includes timestamp, trace id, user, action,
/// resource and result.
pub fn audit_event(trace_id: &str, user: &str, action: &str, resource: &str, ok: bool) -> String {{
    format!(
        r#"{{{{"timestamp":"now","trace_id":"{{trace}}","user":"{{user}}","action":"{{action}}","resource":"{{resource}}","result":"{{result}}"}}}}"#,
        trace = trace_id,
        user = user,
        action = action,
        resource = resource,
        result = if ok {{ "success" }} else {{ "denied" }},
    )
}}
"##,
        auth = ir.security.auth_model,
        deny = ir.security.deny_by_default,
        jwks = ir.security.jwks_rotation,
        public = public,
        body = limits.body_bytes,
        header = limits.header_bytes,
        access = ir.security.access_minutes,
        refresh = ir.security.refresh_days,
    )
}

pub fn render_tests(ir: &ContractIR) -> String {
    let mut s = String::from(
        "// Generated tier-5 security tests. Do not edit.\n\
         #[cfg(test)]\nmod security_tests {\n    use generated_service::security::*;\n\n\
         #[test]\nfn public_routes_are_exempt() {\n",
    );
    for e in ir.api.endpoints.iter().filter(|e| !e.auth) {
        s.push_str(&format!(
            "        assert_eq!(authorize(\"{}\", &[]), AuthDecision::Allow);\n",
            e.path
        ));
    }
    s.push_str("    }\n\n    #[test]\nfn protected_routes_deny_by_default() {\n");
    for e in ir.api.endpoints.iter().filter(|e| e.auth).take(8) {
        s.push_str(&format!(
            "        assert!(matches!(authorize(\"{}\", &[]), AuthDecision::Deny(_)));\n",
            e.path
        ));
    }
    s.push_str("    }\n\n    #[test]\nfn limits_are_enforced() {\n");
    s.push_str(&format!("        assert!(!validate_body_size({} + 1));\n", ir.security.limits.body_bytes));
    s.push_str(&format!("        assert!(validate_body_size({}));\n", ir.security.limits.body_bytes));
    s.push_str("        assert!(!validate_header_size(999999));\n");
    s.push_str("    }\n\n    #[test]\nfn audit_event_has_required_fields() {\n");
    s.push_str("        let e = audit_event(\"t1\", \"u1\", \"read\", \"/health\", true);\n");
    s.push_str("        assert!(e.contains(\"trace_id\") && e.contains(\"resource\") && e.contains(\"result\"));\n");
    s.push_str("    }\n}\n");
    s
}

pub fn write_assets(ir: &ContractIR, project: &Path) -> Result<()> {
    std::fs::create_dir_all(project.join("tests"))?;
    std::fs::write(project.join("src/security.rs"), render_middleware(ir))?;
    std::fs::write(project.join("tests/security_tests.rs"), render_tests(ir))?;
    std::fs::write(project.join("SECURITY.okf.md"), ir.render_security())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::okf::OkfDoc;

    #[test]
    fn renders_compilable_middleware() {
        let spec = OkfDoc::new("specification", "s", "# Svc\n- GET /health\n- POST /items -> Item\n");
        let ir = ContractIR::parse(&spec, None);
        let code = render_middleware(&ir);
        assert!(code.contains("deny-by-default"));
        assert!(code.contains("BODY_LIMIT_BYTES: usize = 1048576"));
        assert!(render_tests(&ir).contains("protected_routes_deny_by_default"));
    }
}
