//! Offline consumer: created response, bare decision, caller-owned pins, clock.
use std::{env, error::Error, fs, process};

use chrono::{DateTime, Utc};
use nod_proto::{verify_decision_receipt, Decision, PinnedKey, ReceiptVerificationInput, Request};
use serde::Deserialize;

#[derive(Deserialize)]
struct Created {
    request: Request,
}

#[derive(Deserialize)]
struct SavedKey {
    user_id: String,
    device_id: Option<String>,
    key_id: String,
    public_key: String,
}

#[derive(Deserialize)]
struct SavedKeys {
    keys: Vec<SavedKey>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() != 4 {
        return Err(
            "usage: verify_receipt CREATED.json DECISION.json PINS.json NOW_RFC3339".into(),
        );
    }
    let created: Created = serde_json::from_slice(&fs::read(&args[0])?)?;
    let decision: Decision = serde_json::from_slice(&fs::read(&args[1])?)?;
    let saved: SavedKeys = serde_json::from_slice(&fs::read(&args[2])?)?;
    let pins: Vec<PinnedKey> = saved
        .keys
        .into_iter()
        .map(|key| PinnedKey {
            user_id: key.user_id,
            device_id: key.device_id,
            key_id: key.key_id,
            public_key: key.public_key,
        })
        .collect();
    let now: DateTime<Utc> = args[3].parse()?;
    match verify_decision_receipt(ReceiptVerificationInput {
        request: &created.request,
        decision: &decision,
        pinned_keys: &pins,
        now,
        max_clock_skew: None,
        strict_time: true,
    }) {
        Ok(receipt) => {
            println!(
                "{}: {}/{} signed {}",
                receipt.request_id, receipt.user_id, receipt.device_id, receipt.option_id
            );
            for warning in receipt.warnings {
                eprintln!("warning: {warning}");
            }
            // The application still decides whether this actor and option suffice.
        }
        Err(error) => {
            eprintln!("receipt refused: {error}");
            process::exit(1);
        }
    }
    Ok(())
}
