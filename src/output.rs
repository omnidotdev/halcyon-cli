use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::check::Report;

/// The report for people: the verdict, score and counts, then up to 20 of the
/// findings that count against the verdict
pub fn render_human(report: &Report) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}", report.outcome.message);

    if let Some(status) = &report.status {
        let score = status
            .score
            .map_or_else(|| "not scored".to_string(), |score| score.to_string());
        let pages = if status.failed_pages > 0 {
            format!("{} ({} could not load)", status.pages_checked, status.failed_pages)
        } else {
            status.pages_checked.to_string()
        };
        let compared = status.baseline.as_ref().map_or_else(
            || "no earlier audit, so every serious finding counts".to_string(),
            |baseline| {
                format!(
                    "audit of {}",
                    baseline
                        .completed_at
                        .as_deref()
                        .and_then(|date| date.get(..10))
                        .unwrap_or("an earlier date")
                )
            },
        );

        let _ = writeln!(out);
        let _ = writeln!(out, "  URL            {}", status.url);
        let _ = writeln!(out, "  Score          {score}");
        let _ = writeln!(out, "  Serious        {}", status.new_serious);
        let _ = writeln!(out, "  Pages checked  {pages}");
        let _ = writeln!(out, "  Compared with  {compared}");

        if !status.findings.is_empty() {
            let _ = writeln!(out);
            for found in &status.findings {
                let _ = writeln!(
                    out,
                    "  {:<9} {}  {}  {}",
                    found.severity, found.rule_id, found.page_path, found.summary
                );
            }

            let shown = status.findings.len() as u64;
            if status.new_serious > shown {
                let _ = writeln!(
                    out,
                    "  Showing {shown} of {}. The report lists every finding.",
                    status.new_serious
                );
            }
        }
    }

    if let Some(url) = &report.app_url {
        let _ = writeln!(out);
        let _ = writeln!(out, "Report: {url}");
    }

    out
}

/// The report for scripts: the verdict, exit code and message, with the last
/// status response as the API sent it under `audit`
pub fn render_json(report: &Report) -> Value {
    json!({
        "auditId": report.audit_id,
        "verdict": report.outcome.verdict.as_str(),
        "exitCode": report.outcome.exit_code,
        "message": report.outcome.message,
        "score": report.status.as_ref().and_then(|status| status.score),
        "newSerious": report.status.as_ref().map(|status| status.new_serious),
        "reportUrl": report.app_url,
        "audit": report.raw,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{render_human, render_json};
    use crate::check::Report;
    use crate::outcome::{error_outcome, outcome_of};
    use crate::types::{AuditStatus, Verdict};

    fn failed() -> Report {
        let raw = json!({
            "id": "a1",
            "url": "https://preview.example.com/",
            "status": "completed",
            "error": null,
            "score": 71,
            "pagesChecked": 5,
            "failedPages": 1,
            "baseline": null,
            "newSerious": 21,
            "verdict": "fail",
            "findings": [{
                "domain": "accessibility",
                "ruleId": "image-alt",
                "severity": "critical",
                "pagePath": "/pricing",
                "summary": "Images need alternative text"
            }],
            "appUrl": "https://halcyon.omni.dev/audits/a1"
        });
        let status: AuditStatus = serde_json::from_value(raw.clone()).unwrap();

        Report {
            outcome: outcome_of(Verdict::Fail, 21, None, 20),
            audit_id: Some("a1".to_string()),
            app_url: Some("https://halcyon.omni.dev/audits/a1".to_string()),
            status: Some(status),
            raw: Some(raw),
        }
    }

    #[test]
    fn human_output_lists_the_verdict_counts_and_findings() {
        let out = render_human(&failed());

        assert!(out.starts_with("Halcyon found 21 new serious issues\n"));
        assert!(out.contains("  Score          71\n"));
        assert!(out.contains("  Pages checked  5 (1 could not load)\n"));
        assert!(out.contains("no earlier audit, so every serious finding counts"));
        assert!(out.contains("  critical  image-alt  /pricing  Images need alternative text\n"));
        assert!(out.contains("Showing 1 of 21."));
        assert!(out.ends_with("Report: https://halcyon.omni.dev/audits/a1\n"));
    }

    #[test]
    fn json_output_carries_the_verdict_and_the_raw_status() {
        let out = render_json(&failed());

        assert_eq!(out["auditId"], "a1");
        assert_eq!(out["verdict"], "fail");
        assert_eq!(out["exitCode"], 1);
        assert_eq!(out["score"], 71.0);
        assert_eq!(out["newSerious"], 21);
        assert_eq!(out["audit"]["findings"][0]["ruleId"], "image-alt");
    }

    #[test]
    fn json_output_for_an_error_before_any_audit() {
        let out = render_json(&Report {
            outcome: error_outcome("HALCYON_API_KEY is not set".to_string()),
            audit_id: None,
            app_url: None,
            status: None,
            raw: None,
        });

        assert_eq!(out["verdict"], "error");
        assert_eq!(out["exitCode"], 2);
        assert!(out["auditId"].is_null());
        assert!(out["audit"].is_null());
    }
}
