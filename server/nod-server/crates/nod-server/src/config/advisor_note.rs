use std::{fs, io::ErrorKind, path::Path};

use anyhow::{bail, Context};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Signal {
    Routine,
    Caution,
}

#[derive(Debug, Clone)]
pub(crate) struct AdvisorNote {
    pub issuer_token_id: String,
    pub project: String,
    pub signal: Signal,
}

impl AdvisorNote {
    pub(super) fn load(data_dir: &Path) -> anyhow::Result<Option<Self>> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FileNote {
            issuer_token_id: String,
            project: String,
            signal: Signal,
            note: String,
        }

        let bytes = match fs::read(data_dir.join("advisor-note.json")) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err).context("cannot read advisor-note.json"),
        };
        let note: FileNote = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid advisor-note.json: check fields and signal"))?;
        if uuid::Uuid::parse_str(&note.issuer_token_id).is_err()
            || note.project.trim().is_empty()
            || note.project != note.project.trim()
            || note.note.trim().is_empty()
            || note.note.chars().count() > 160
        {
            bail!("advisor-note.json needs an issuer token ID, project and 1–160 character note");
        }
        // The operator's prose stays in the file, never in advice, logs or card storage.
        Ok(Some(Self {
            issuer_token_id: note.issuer_token_id,
            project: note.project,
            signal: note.signal,
        }))
    }
}
