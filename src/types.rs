use serde::{Deserialize, Serialize};

/// What fails a CI audit's verdict
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailOn {
    /// Critical or serious findings the baseline did not have
    NewSerious,
    /// Any critical or serious finding
    AnySerious,
    /// Never fail, only report
    Never,
}

/// A CI audit's verdict: still running, passed, failed, or could not run
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pending,
    Pass,
    Fail,
    Error,
}

impl Verdict {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Error => "error",
        }
    }
}

/// What `POST /v1/audits` takes
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fail_on: Option<FailOn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<u32>,
}

/// A started CI audit, as `POST /v1/audits` answers
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedAudit {
    pub id: String,
    pub app_url: String,
}

/// A finding a status response lists
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub rule_id: String,
    pub severity: String,
    pub page_path: String,
    pub summary: String,
}

/// The audit a CI audit was compared with
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Baseline {
    pub completed_at: Option<String>,
}

/// A CI audit's status, as `GET /v1/audits/:id` answers (the fields the CLI reads)
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditStatus {
    pub url: String,
    pub status: String,
    pub error: Option<String>,
    pub score: Option<f64>,
    pub pages_checked: u64,
    pub failed_pages: u64,
    pub baseline: Option<Baseline>,
    pub new_serious: u64,
    pub verdict: Verdict,
    #[serde(default)]
    pub findings: Vec<Finding>,
}
