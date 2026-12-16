use crate::types::Verdict;

/// Exit code when the check passed
pub const EXIT_PASS: u8 = 0;

/// Exit code when the audit found blocking issues
pub const EXIT_FAIL: u8 = 1;

/// Exit code when the check could not run or finish
pub const EXIT_ERROR: u8 = 2;

/// How a check ends: its reported verdict, exit code and message
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Pass, fail or error; a timeout reports error
    pub verdict: Verdict,
    pub exit_code: u8,
    pub message: String,
}

const fn plural(count: u64, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 { one } else { many }
}

/// Map a verdict to the check's outcome: pass exits 0, fail exits 1, and an
/// error, or a verdict still pending when the wait ran out, exits 2
pub fn outcome_of(verdict: Verdict, new_serious: u64, error: Option<&str>, timeout_minutes: u64) -> Outcome {
    match verdict {
        Verdict::Pass => Outcome {
            verdict,
            exit_code: EXIT_PASS,
            message: if new_serious > 0 {
                format!(
                    "Halcyon check passed ({new_serious} serious {} not blocking)",
                    plural(new_serious, "finding", "findings")
                )
            } else {
                "Halcyon check passed".to_string()
            },
        },
        Verdict::Fail => Outcome {
            verdict,
            exit_code: EXIT_FAIL,
            message: format!(
                "Halcyon found {new_serious} new serious {}",
                plural(new_serious, "issue", "issues")
            ),
        },
        Verdict::Pending => Outcome {
            verdict: Verdict::Error,
            exit_code: EXIT_ERROR,
            message: format!(
                "The audit did not finish within {timeout_minutes} minutes. It keeps running; see the report for its result"
            ),
        },
        Verdict::Error => error_outcome(error.map_or_else(
            || "Halcyon could not check the site".to_string(),
            |reason| format!("Halcyon could not check the site: {reason}"),
        )),
    }
}

/// An error outcome with a message
pub const fn error_outcome(message: String) -> Outcome {
    Outcome {
        verdict: Verdict::Error,
        exit_code: EXIT_ERROR,
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::{EXIT_ERROR, EXIT_FAIL, EXIT_PASS, outcome_of};
    use crate::types::Verdict;

    #[test]
    fn pass_exits_0() {
        let outcome = outcome_of(Verdict::Pass, 0, None, 20);

        assert_eq!(outcome.exit_code, EXIT_PASS);
        assert_eq!(outcome.verdict, Verdict::Pass);
        assert_eq!(outcome.message, "Halcyon check passed");
    }

    #[test]
    fn pass_with_findings_that_do_not_block_exits_0() {
        let outcome = outcome_of(Verdict::Pass, 3, None, 20);

        assert_eq!(outcome.exit_code, EXIT_PASS);
        assert_eq!(
            outcome.message,
            "Halcyon check passed (3 serious findings not blocking)"
        );
    }

    #[test]
    fn fail_exits_1_and_counts_the_issues() {
        let one = outcome_of(Verdict::Fail, 1, None, 20);
        assert_eq!(one.exit_code, EXIT_FAIL);
        assert_eq!(one.verdict, Verdict::Fail);
        assert_eq!(one.message, "Halcyon found 1 new serious issue");

        assert_eq!(
            outcome_of(Verdict::Fail, 4, None, 20).message,
            "Halcyon found 4 new serious issues"
        );
    }

    #[test]
    fn error_exits_2_with_the_reason() {
        let outcome = outcome_of(Verdict::Error, 0, Some("The audited URL answered with HTTP 500"), 20);

        assert_eq!(outcome.exit_code, EXIT_ERROR);
        assert_eq!(
            outcome.message,
            "Halcyon could not check the site: The audited URL answered with HTTP 500"
        );
        assert_eq!(outcome_of(Verdict::Error, 0, None, 20).exit_code, EXIT_ERROR);
    }

    #[test]
    fn a_pending_verdict_at_the_timeout_is_an_error() {
        let outcome = outcome_of(Verdict::Pending, 0, None, 20);

        assert_eq!(outcome.exit_code, EXIT_ERROR);
        assert_eq!(outcome.verdict, Verdict::Error);
        assert!(outcome.message.contains("within 20 minutes"));
    }
}
