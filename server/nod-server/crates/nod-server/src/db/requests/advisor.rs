use nod_proto::{CardField, CreateDecisionRequest, RiskAdvice, RiskLevel};
use sqlx::SqliteConnection;

use crate::{
    config::{AdvisorNote, Signal},
    error::ApiError,
};

fn advice(level: RiskLevel, reason: &str) -> RiskAdvice {
    RiskAdvice {
        level,
        reason: reason.to_owned(),
        history: None,
        context: None,
    }
}

// Only unambiguous labeled fields describe a scope. In particular, the standard
// Factory guest card's body warns about host execution too.
fn field<'a>(fields: &'a [CardField], label: &str) -> Option<&'a str> {
    let mut matches = fields
        .iter()
        .filter(|f| f.label.trim().eq_ignore_ascii_case(label));
    let value = matches.next()?.value.trim();
    (!value.is_empty() && matches.next().is_none()).then_some(value)
}

pub(super) async fn assess(
    db: &mut SqliteConnection,
    request: &CreateDecisionRequest,
    issuer: Option<&str>,
    notes: &[AdvisorNote],
) -> Result<RiskAdvice, ApiError> {
    use RiskLevel::{High, Low, Medium};

    let fields = &request.fields;
    let target = field(fields, "Target").unwrap_or("").to_ascii_lowercase();
    let caps = field(fields, "Capabilities")
        .unwrap_or("")
        .to_ascii_lowercase();
    let scopes: Vec<_> = caps.split(',').map(str::trim).collect();
    if target == "host" {
        let execute = scopes.contains(&"execute");
        if scopes.contains(&"files") {
            let reason = if execute {
                "Approval would let the caller run unsandboxed commands, read files and replace writable files as the host account, even outside the project."
            } else {
                "Approval would let the caller read files and replace writable files as the host account, even outside the project."
            };
            return Ok(advice(High, reason));
        }
        if execute {
            return Ok(advice(High, "Approval would allow commands to run as the host account, outside a sandbox."));
        }
    }

    // Look at each description separately: do not manufacture a phrase across
    // fields, or mistake a response deadline for a limit on the access itself.
    let descriptions = [&request.title, &request.summary, &request.body_markdown];
    let mut ssh = scopes.contains(&"ssh");
    let mut broad = false;
    for description in descriptions {
        let text = description.to_ascii_lowercase();
        ssh |= text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == "ssh");
        broad |= [
            "arbitrary commands",
            "unrestricted shell",
            "arbitrary ssh",
            "unrestricted ssh",
            "full ssh",
        ]
        .iter()
        .any(|phrase| text.contains(phrase));
    }
    if broad {
        return Ok(advice(High, "The request describes broad command access that could change files or settings."));
    }
    if ssh {
        if matches!(scopes.as_slice(), ["forced command"] | ["read-only"]) {
            return Ok(advice(Medium, "The card describes restricted SSH; verify that the remote account enforces the limit."));
        }
        return Ok(advice(High, "SSH is described without a clear command restriction; approval could allow an interactive shell."));
    }

    if target == "guest" {
        if matches!(scopes.as_slice(), ["view", "control"] | ["control", "view"]) {
            return Ok(advice(Medium, "Approval would allow both viewing and operating the guest desktop."));
        }
        if matches!(scopes.as_slice(), ["view"] | ["control"]) {
            let other = if scopes == ["view"] { "control" } else { "view" };
            let mut review = if scopes == ["view"] {
                advice(Low, "The requested scope is guest viewing only; screen contents may still be sensitive.")
            } else {
                advice(Medium, "Approval would allow operations on the guest, including changes to its running state.")
            };
            if requested_other_guest_scope(db, issuer, fields, other).await? {
                review.level = Medium;
                review.history = Some("If both this and a recent request from this caller were approved, the guest could be viewed and operated.".into());
            } else if let Some(note) = notes.iter().find(|note| {
                issuer == Some(note.issuer_token_id.as_str())
                    && note.project.as_deref().is_none_or(|p| field(fields, "Project") == Some(p))
                    && note.capability.as_deref().is_none_or(|c| scopes == [c])
            }) {
                let scope = match (note.project.is_some(), note.capability.is_some()) {
                    (false, false) => "caller",
                    (true, false) => "caller and project",
                    (false, true) => "caller and capability",
                    (true, true) => "caller, project and capability",
                };
                let (level, signal, effect) = match (note.signal, &review.level) {
                    (Signal::Routine, Medium) => (Low, "Routine", "lowered from medium to low"),
                    (Signal::Routine, Low) => (Low, "Routine", "already low, no change"),
                    (Signal::Caution, Low) => (Medium, "Caution", "raised from low to medium"),
                    (Signal::Caution, Medium) => (High, "Caution", "raised from medium to high"),
                    (_, High) => return Ok(review),
                };
                review.level = level;
                review.context = Some(format!("{signal} for this {scope}; {effect}."));
            }
            return Ok(review);
        }
    }
    Ok(advice(Medium, "Nod does not recognize a specific access scope here; check what approval would allow."))
}

async fn requested_other_guest_scope(
    db: &mut SqliteConnection,
    issuer: Option<&str>,
    fields: &[CardField],
    other: &str,
) -> Result<bool, ApiError> {
    let (Some(issuer), Some(machine)) = (issuer, field(fields, "Machine")) else {
        return Ok(false);
    };
    // The issuer index orders equal keys by rowid. Read at most 12 prior cards;
    // pending and denied requests are signals, not evidence of a grant.
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT fields_json FROM (
             SELECT fields_json, created_at FROM requests
             WHERE created_by_issuer_token_id=? ORDER BY rowid DESC LIMIT 12
         ) WHERE created_at >= strftime('%Y-%m-%dT%H:%M:%fZ','now','-1 day')",
    )
    .bind(issuer)
    .fetch_all(db)
    .await?;
    for json in rows {
        let Ok(prior) = serde_json::from_str::<Vec<CardField>>(&json) else {
            continue;
        };
        if field(&prior, "Machine") == Some(machine)
            && field(&prior, "Project") == field(fields, "Project")
            && field(&prior, "Account") == field(fields, "Account")
            && field(&prior, "Target").is_some_and(|v| v.eq_ignore_ascii_case("guest"))
            && field(&prior, "Capabilities").is_some_and(|v| v.eq_ignore_ascii_case(other))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
