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
    use RiskLevel::{High, Medium};

    let fields = &request.fields;
    let target = field(fields, "Target").unwrap_or("").to_ascii_lowercase();
    let caps = field(fields, "Capabilities")
        .unwrap_or("")
        .to_ascii_lowercase();
    let scopes: Vec<_> = caps.split(',').map(str::trim).collect();

    // First matching scope decides the card. Only single guest capabilities
    // and complementary project duties need to consult this caller's history.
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
            return Ok(advice(
                High,
                "Approval would allow commands to run as the host account, outside a sandbox.",
            ));
        }
    }
    if let Some(review) = shell_advice(request, &scopes) {
        return Ok(review);
    }
    if target == "guest" {
        match scopes.as_slice() {
            ["view", "control"] | ["control", "view"] => {
                return Ok(advice(
                    Medium,
                    "Approval would allow both viewing and operating the guest desktop.",
                ));
            }
            [cap @ ("view" | "control")] => {
                return single_guest_advice(db, issuer, fields, cap, notes).await;
            }
            _ => {}
        }
    }
    if scopes.contains(&"manage organization roles") {
        return Ok(advice(High, "Approval would let this caller manage roles across the organization, even during a short grant."));
    }
    if target == "all tenant archives" && scopes.contains(&"export contents") {
        return Ok(advice(High, "Approval would disclose the contents of every tenant archive. Ending the grant would not recall exported copies."));
    }
    if let Some(both) = paired_project_duties(db, issuer, fields, &scopes).await? {
        let mut review = advice(
            High,
            &format!(
                "Approving both requests would let this caller {both} on the same project target."
            ),
        );
        review.history = Some("This caller recently requested the other capability for the same target. The earlier request need not have been approved.".into());
        return Ok(review);
    }
    Ok(advice(
        Medium,
        "Nod does not recognize a specific access scope here; check what approval would allow.",
    ))
}

fn shell_advice(request: &CreateDecisionRequest, scopes: &[&str]) -> Option<RiskAdvice> {
    use RiskLevel::{High, Medium};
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
        return Some(advice(
            High,
            "The request describes broad command access that could change files or settings.",
        ));
    }
    if ssh {
        if matches!(scopes, ["forced command"] | ["read-only"]) {
            return Some(advice(Medium, "The card describes restricted SSH; verify that the remote account enforces the limit."));
        }
        return Some(advice(High, "SSH is described without a clear command restriction; approval could allow an interactive shell."));
    }
    None
}

async fn single_guest_advice(
    db: &mut SqliteConnection,
    issuer: Option<&str>,
    fields: &[CardField],
    capability: &str,
    notes: &[AdvisorNote],
) -> Result<RiskAdvice, ApiError> {
    use RiskLevel::{High, Low, Medium};

    let (mut review, other) = if capability == "view" {
        (
            advice(Low, "The requested scope is guest viewing only; screen contents may still be sensitive."),
            "control",
        )
    } else {
        (
            advice(Medium, "Approval would allow operations on the guest, including changes to its running state."),
            "view",
        )
    };

    let project = field(fields, "Project");
    if let Some(machine) = field(fields, "Machine") {
        let account = field(fields, "Account");
        let paired = recent_fields(db, issuer).await?.iter().any(|prior| {
            field(prior, "Machine") == Some(machine)
                && field(prior, "Project") == project
                && field(prior, "Account") == account
                && field(prior, "Target").is_some_and(|v| v.eq_ignore_ascii_case("guest"))
                && field(prior, "Capabilities").is_some_and(|v| v.eq_ignore_ascii_case(other))
        });
        if paired {
            review.level = Medium;
            review.history = Some("If both this and a recent request from this caller were approved, the guest could be viewed and operated.".into());
            return Ok(review);
        }
    }
    if let Some((signal, scope)) = guest_note_signal(db, issuer, project, capability, notes).await?
    {
        let (level, signal, effect) = match (signal, &review.level) {
            (Signal::Routine, Medium) => (Low, "Routine", "lowered from medium to low"),
            (Signal::Routine, Low) => (Low, "Routine", "already low, no change"),
            (Signal::Caution, Low) => (Medium, "Caution", "raised from low to medium"),
            (Signal::Caution, Medium) => (High, "Caution", "raised from medium to high"),
            (_, High) => return Ok(review),
        };
        review.level = level;
        review.context = Some(format!("{signal} for this {scope}; {effect}."));
    }
    Ok(review)
}

async fn paired_project_duties(
    db: &mut SqliteConnection,
    issuer: Option<&str>,
    fields: &[CardField],
    scopes: &[&str],
) -> Result<Option<&'static str>, ApiError> {
    let (Some(project), Some(target)) = (field(fields, "Project"), field(fields, "Target")) else {
        return Ok(None);
    };
    let duties: Vec<_> = scopes
        .iter()
        .filter_map(|cap| complementary_duty(cap))
        .collect();
    if duties.is_empty() {
        return Ok(None);
    }
    let machine = field(fields, "Machine");
    for prior in recent_fields(db, issuer).await? {
        if field(&prior, "Project") != Some(project)
            || field(&prior, "Target") != Some(target)
            || field(&prior, "Machine") != machine
        {
            continue;
        }
        let Some(prior_caps) = field(&prior, "Capabilities") else {
            continue;
        };
        // The object must match too: editing final copy doesn't confer power to publish drafts.
        for &(other, object, both) in &duties {
            if prior_caps.split(',').any(|cap| {
                let (verb, obj) = duty(cap.trim());
                verb.eq_ignore_ascii_case(other) && obj.eq_ignore_ascii_case(object)
            }) {
                return Ok(Some(both));
            }
        }
    }
    Ok(None)
}

async fn guest_note_signal(
    db: &mut SqliteConnection,
    issuer: Option<&str>,
    project: Option<&str>,
    capability: &str,
    file_notes: &[AdvisorNote],
) -> Result<Option<(Signal, &'static str)>, ApiError> {
    let Some(issuer) = issuer else {
        return Ok(None);
    };
    for note in file_notes {
        if note.issuer_token_id == issuer
            && note.project.as_deref().is_none_or(|p| project == Some(p))
            && note.capability.as_deref().is_none_or(|c| c == capability)
        {
            let scope = match (note.project.is_some(), note.capability.is_some()) {
                (false, false) => "caller",
                (true, false) => "caller and project",
                (false, true) => "caller and capability",
                (true, true) => "caller, project and capability",
            };
            return Ok(Some((note.signal, scope)));
        }
    }
    // Request creation reads only the fallback signal, never the private prose.
    let signal = sqlx::query_scalar::<_, Signal>(
        "SELECT advisor_signal FROM issuer_tokens WHERE id = ? AND advisor_signal IS NOT NULL",
    )
    .bind(issuer)
    .fetch_optional(db)
    .await?;
    Ok(signal.map(|s| (s, "caller")))
}

fn duty(cap: &str) -> (&str, &str) {
    cap.split_once(char::is_whitespace)
        .map_or((cap, ""), |(verb, object)| (verb, object.trim()))
}

fn complementary_duty(cap: &str) -> Option<(&str, &str, &'static str)> {
    let (verb, object) = duty(cap);
    let (other, both) = match verb {
        "submit" => ("approve", "submit and approve"),
        "approve" => ("submit", "submit and approve"),
        "edit" => ("publish", "edit and publish"),
        "publish" => ("edit", "edit and publish"),
        "write" => ("deploy", "write and deploy"),
        "deploy" => ("write", "write and deploy"),
        _ => return None,
    };
    Some((other, object, both))
}

async fn recent_fields(
    db: &mut SqliteConnection,
    issuer: Option<&str>,
) -> Result<Vec<Vec<CardField>>, ApiError> {
    let Some(issuer) = issuer else {
        return Ok(Vec::new());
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
    Ok(rows
        .iter()
        .filter_map(|json| serde_json::from_str(json).ok())
        .collect())
}
