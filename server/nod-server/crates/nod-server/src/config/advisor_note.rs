use std::{fs, io::ErrorKind, path::Path};

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Deserialize, Serialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub(crate) enum Signal {
    Routine,
    Caution,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IssuerNote {
    pub signal: Signal,
    pub note: String,
}

pub(crate) fn valid_note_text(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 160
}

#[derive(Debug, Clone)]
pub(crate) struct AdvisorNote {
    pub issuer_token_id: String,
    pub project: Option<String>,
    pub capability: Option<String>,
    pub signal: Signal,
}

impl AdvisorNote {
    pub(super) fn load(data_dir: &Path) -> anyhow::Result<Vec<Self>> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FileNote {
            issuer_token_id: String,
            project: Option<String>,
            capability: Option<String>,
            signal: Signal,
            note: String,
        }

        let bytes = match fs::read(data_dir.join("advisor-note.json")) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err).context("cannot read advisor-note.json"),
        };
        let entries: Vec<FileNote> = serde_json::from_slice(&bytes).map_err(|_| {
            anyhow::anyhow!("invalid advisor-note.json: expected a list of operator notes")
        })?;
        if entries.len() > 32 {
            bail!("advisor-note.json allows at most 32 notes");
        }
        let mut notes = Vec::new();
        for (index, entry) in entries.into_iter().enumerate() {
            let issuer_token_id = uuid::Uuid::parse_str(&entry.issuer_token_id).map_err(|_| {
                anyhow::anyhow!(
                    "invalid issuer token ID at entry {} in advisor-note.json",
                    index + 1
                )
            })?;
            if entry
                .project
                .as_deref()
                .is_some_and(|p| p.is_empty() || p.trim() != p)
                || !matches!(entry.capability.as_deref(), None | Some("view" | "control"))
                || !valid_note_text(&entry.note)
            {
                bail!(
                    "invalid scope or note at entry {} in advisor-note.json",
                    index + 1
                );
            }
            // Keep the private prose out of request processing, logs and card storage.
            notes.push(Self {
                issuer_token_id: issuer_token_id.to_string(),
                project: entry.project,
                capability: entry.capability,
                signal: entry.signal,
            });
        }
        Ok(notes)
    }
}
