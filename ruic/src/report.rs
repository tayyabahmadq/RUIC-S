//! Delivery report and immutable review documents.

use crate::contracts::ContractIR;
use crate::okf::{self, OkfDoc};
use crate::verify::TierResult;
use anyhow::Result;
use serde_json::Value;

pub fn render(
    brief: &str,
    ir: &ContractIR,
    tiers: &[TierResult],
    tasks_total: usize,
    tasks_ok: usize,
    extra: Option<&Value>,
) -> String {
    let mut s = String::new();
    s.push_str("# RUIC Delivery Report\n\n");
    s.push_str(&format!("**Brief:** {brief}\n\n"));
    s.push_str(&format!(
        "**Service:** {} v{}  \n**Endpoints:** {}  \n**Entities:** {}\n\n",
        ir.api.title,
        ir.api.version,
        ir.api.endpoints.len(),
        ir.entities.len()
    ));
    s.push_str("## Pipeline\n\n");
    for (i, phase) in [
        "0 Doctor", "1 Interview", "2 Architecture", "3 Contracts", "4 Scaffold",
        "5 Planning", "6 Execution", "7 Integration", "8 Delivery",
    ]
    .iter()
    .enumerate()
    {
        s.push_str(&format!("{}. {}\n", i + 1, phase));
    }
    s.push_str(&format!(
        "\n**Tasks:** {tasks_ok}/{tasks_total} completed\n\n"
    ));
    s.push_str("## Verification tiers\n\n");
    s.push_str("| Tier | Check | Result |\n| --- | --- | --- |\n");
    for t in tiers {
        s.push_str(&format!(
            "| {} | {} | {} |\n",
            t.tier,
            t.name,
            if t.ok { "PASS" } else { "FAIL" }
        ));
    }
    if let Some(x) = extra {
        s.push_str("\n## Notes\n\n```json\n");
        s.push_str(&serde_json::to_string_pretty(x).unwrap_or_default());
        s.push_str("\n```\n");
    }
    s
}

pub fn review_doc(tiers: &[TierResult]) -> OkfDoc {
    let mut body = String::from("# Verification Review\n\n");
    for t in tiers {
        body.push_str(&format!("- [{}] tier {} {}: {}\n", if t.ok { "x" } else { " " }, t.tier, t.name, t.detail));
    }
    let mut doc = OkfDoc::new(okf::types::REVIEW, "REVIEW", body);
    doc.front.status = "immutable".into();
    doc
}

pub fn write(store: &crate::memory::MemoryStore, content: &str) -> Result<()> {
    let mut doc = OkfDoc::new(okf::types::REPORT, "REPORT", content);
    doc.front.status = "immutable".into();
    store.write("REPORT.okf.md", doc, crate::memory::WriteMode::Force)?;
    std::fs::write(store.root.join("REPORT.md"), content)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::okf::OkfDoc;

    #[test]
    fn report_contains_tiers() {
        let ir = ContractIR::parse(
            &OkfDoc::new("specification", "s", "# Svc\n- GET /health\n"),
            None,
        );
        let tiers = vec![TierResult { tier: 1, name: "syntax", ok: true, detail: "ok".into() }];
        let text = render("build api", &ir, &tiers, 2, 2, None);
        assert!(text.contains("| 1 | syntax | PASS |"));
        assert!(text.contains("2/2 completed"));
    }
}
