//! The rule catalog: every diagnostic tunelint can emit.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Warning,
    Error,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RuleInfo {
    pub code: &'static str,
    pub name: &'static str,
    pub severity: Severity,
    pub summary: &'static str,
}

const fn rule(
    code: &'static str,
    name: &'static str,
    severity: Severity,
    summary: &'static str,
) -> RuleInfo {
    RuleInfo {
        code,
        name,
        severity,
        summary,
    }
}

use Severity::{Error, Warning};

pub const RULES: &[RuleInfo] = &[
    rule(
        "FMT001",
        "invalid-json",
        Error,
        "Line is not valid JSON.",
    ),
    rule(
        "FMT002",
        "not-an-object",
        Error,
        "Record is valid JSON but not an object.",
    ),
    rule(
        "FMT003",
        "unknown-schema",
        Warning,
        "Record matches none of the known layouts (messages, prompt/completion, instruction/output, text).",
    ),
    rule(
        "FMT004",
        "blank-line",
        Warning,
        "Blank line inside the file; some loaders fail on these.",
    ),
    rule(
        "FMT005",
        "invalid-utf8",
        Error,
        "Line is not valid UTF-8.",
    ),
    rule(
        "REC001",
        "empty-field",
        Error,
        "A required text field is missing, not a string, or empty.",
    ),
    rule(
        "CHAT001",
        "bad-messages",
        Error,
        "`messages` is not a non-empty array.",
    ),
    rule(
        "CHAT002",
        "bad-role",
        Error,
        "Message is not an object or has a missing or unknown role.",
    ),
    rule(
        "CHAT003",
        "empty-content",
        Error,
        "Message has no content (assistant messages with tool calls are exempt).",
    ),
    rule(
        "CHAT004",
        "repeated-role",
        Error,
        "Two user or two assistant messages in a row.",
    ),
    rule(
        "CHAT005",
        "no-assistant",
        Error,
        "Conversation has no assistant message, so there is nothing to learn from.",
    ),
    rule(
        "CHAT006",
        "last-not-assistant",
        Warning,
        "Conversation does not end with an assistant message.",
    ),
    rule(
        "CHAT007",
        "system-not-first",
        Error,
        "System message appears after the first position.",
    ),
    rule(
        "TXT001",
        "truncated-answer",
        Warning,
        "The answer looks cut off: an unclosed code block, or a long answer ending mid-sentence.",
    ),
    rule(
        "LEN001",
        "length-outlier",
        Warning,
        "Record is far longer than the rest of the dataset.",
    ),
    rule(
        "SEC001",
        "secret",
        Error,
        "Text contains a credential: an API key, access token or private key.",
    ),
    rule(
        "PII001",
        "email-address",
        Warning,
        "Text contains an email address.",
    ),
    rule(
        "PII002",
        "phone-number",
        Warning,
        "Text contains a phone number.",
    ),
    rule(
        "PII003",
        "card-number",
        Warning,
        "Text contains a payment card number (passes the Luhn check).",
    ),
    rule(
        "DUP001",
        "exact-duplicate",
        Error,
        "Record is identical to an earlier one in the same split.",
    ),
    rule(
        "DUP002",
        "normalized-duplicate",
        Warning,
        "Record differs from an earlier one only in letter case or whitespace.",
    ),
    rule(
        "DUP003",
        "near-duplicate",
        Warning,
        "Record is nearly identical to an earlier one in the same split (a few words differ).",
    ),
    rule(
        "LEAK001",
        "train-eval-leak",
        Error,
        "Record appears in both the training and the evaluation split.",
    ),
    rule(
        "LEAK002",
        "near-duplicate-leak",
        Warning,
        "Record is nearly identical to one in the other split (a few words differ).",
    ),
];

pub fn find(code: &str) -> Option<&'static RuleInfo> {
    RULES.iter().find(|r| r.code == code)
}
