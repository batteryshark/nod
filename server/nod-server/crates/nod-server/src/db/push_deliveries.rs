use sqlx::{Row, SqlitePool};

use crate::error::ApiError;

#[derive(Clone)]
pub(crate) struct PushJob {
    pub request_id: String,
    pub device_id: String,
    pub attempts: i64,
    pub claim_generation: i64,
}

/// After this many sends the admin page says the alert didn't arrive. Nod keeps
/// trying for as long as the card waits.
pub(crate) const MISSED_AFTER: i64 = 3;
/// Why a phone with no push token got no alert. The admin page matches on it.
pub(crate) const NOT_REGISTERED: &str = "not signed up for alerts";
// A task is cancelled after 60s, including preparation and the send.
pub(crate) const LEASE_SECONDS: i64 = 90;

pub(crate) async fn recover_pushes(pool: &SqlitePool) -> Result<(), ApiError> {
    // An interrupted send may have reached Apple. Reusing apns-collapse-id
    // minimizes duplicate visible notifications when recovering that send.
    // Never reset another worker's healthy lease, including at startup. NULL
    // leases are legacy interrupted jobs.
    sqlx::query("UPDATE push_deliveries SET status='queued', lease_until=NULL, error='interrupted push lease expired',updated_at=? WHERE status='sending' AND (lease_until IS NULL OR lease_until<=unixepoch())")
        .bind(super::now_string())
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn claim_pushes(pool: &SqlitePool, limit: i64) -> Result<Vec<PushJob>, ApiError> {
    let rows = sqlx::query("UPDATE push_deliveries SET status='sending',claim_generation=claim_generation+1,lease_until=unixepoch()+? WHERE (request_id,device_id) IN (SELECT request_id,device_id FROM push_deliveries WHERE status='queued' AND (lease_until IS NULL OR lease_until<=unixepoch()) ORDER BY updated_at LIMIT ?) RETURNING request_id,device_id,attempts,claim_generation")
        .bind(LEASE_SECONDS).bind(limit.max(0)).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|row| PushJob {
            request_id: row.get("request_id"),
            device_id: row.get("device_id"),
            attempts: row.get("attempts"),
            claim_generation: row.get("claim_generation"),
        })
        .collect())
}

pub(crate) struct PushProgress<'a> {
    pub job: &'a PushJob,
    pub status: &'a str,
    pub error: Option<&'a str>,
}

/// A send that goes back to `queued` waits first: 1 second, then twice as long
/// after every failure, up to 5 minutes. Its `lease_until` is when that is over.
pub(crate) async fn update_push(
    pool: &SqlitePool,
    progress: PushProgress<'_>,
) -> Result<(), ApiError> {
    let result = sqlx::query("UPDATE push_deliveries SET status=?1,updated_at=?2,error=?3,lease_until=CASE WHEN ?1='queued' THEN unixepoch()+MIN(300,1<<MIN(attempts-1,9)) ELSE lease_until END WHERE request_id=?4 AND device_id=?5 AND status='sending' AND claim_generation=?6 AND lease_until>unixepoch() AND attempts=?7")
        .bind(progress.status).bind(super::now_string()).bind(progress.error)
        .bind(&progress.job.request_id).bind(&progress.job.device_id).bind(progress.job.claim_generation).bind(progress.job.attempts).execute(pool).await?;
    if result.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound.into());
    }
    Ok(())
}

/// The alert isn't wanted any more. One that already counted as missed stays
/// missed, with the time and error of its last send.
pub(crate) async fn end_push(
    pool: &SqlitePool,
    job: &PushJob,
    reason: &str,
) -> Result<(), ApiError> {
    let missed = job.attempts >= MISSED_AFTER;
    let result = sqlx::query("UPDATE push_deliveries SET status=IIF(?1,'failed','skipped'),updated_at=IIF(?1,updated_at,?2),error=IIF(?1,error,?3) WHERE request_id=?4 AND device_id=?5 AND status='sending' AND claim_generation=?6 AND lease_until>unixepoch() AND attempts=?7")
        .bind(missed).bind(super::now_string()).bind(reason)
        .bind(&job.request_id).bind(&job.device_id).bind(job.claim_generation).bind(job.attempts).execute(pool).await?;
    if result.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound.into());
    }
    Ok(())
}

/// Persist the attempt before any outward send, only while still owning this
/// generation. A failed fence or DB write must stop the task, not send anyway.
pub(crate) async fn begin_attempt(pool: &SqlitePool, job: &mut PushJob) -> Result<(), ApiError> {
    let result = sqlx::query("UPDATE push_deliveries SET attempts=attempts+1,updated_at=? WHERE request_id=? AND device_id=? AND status='sending' AND claim_generation=? AND lease_until>unixepoch() AND attempts=?")
        .bind(super::now_string()).bind(&job.request_id).bind(&job.device_id)
        .bind(job.claim_generation).bind(job.attempts).execute(pool).await?;
    if result.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound.into());
    }
    job.attempts += 1;
    Ok(())
}

/// Clear only the sent token, while this attempt still owns a live claim.
/// The ownership check and device mutation share one SQLite writer statement.
pub(crate) async fn clear_invalid_push_token(
    pool: &SqlitePool,
    job: &PushJob,
    token: Option<&str>,
) -> Result<bool, ApiError> {
    let result = sqlx::query("UPDATE devices SET push_token=NULL WHERE id=? AND push_token=? AND EXISTS (SELECT 1 FROM push_deliveries WHERE request_id=? AND device_id=? AND status='sending' AND claim_generation=? AND lease_until>unixepoch() AND attempts=?)")
        .bind(&job.device_id)
        .bind(token)
        .bind(&job.request_id)
        .bind(&job.device_id)
        .bind(job.claim_generation)
        .bind(job.attempts)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() == 1)
}
