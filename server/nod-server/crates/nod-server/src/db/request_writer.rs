use std::sync::Arc;

use sqlx::{Acquire, Sqlite, SqlitePool, Transaction};
use tokio::sync::{oneshot, Mutex, Semaphore};

use crate::error::ApiError;

pub(crate) struct RequestWriter {
    slots: Semaphore,
    batch: Arc<Mutex<Option<Batch>>>,
}

struct Batch {
    transaction: Transaction<'static, Sqlite>,
    waiters: Vec<oneshot::Sender<bool>>,
    failed: bool,
}

impl Default for RequestWriter {
    fn default() -> Self {
        Self {
            slots: Semaphore::new(16),
            batch: Default::default(),
        }
    }
}

impl RequestWriter {
    pub async fn run<T>(
        &self,
        pool: &SqlitePool,
        write: impl for<'a, 'b> AsyncFnOnce(&'a mut Transaction<'b, Sqlite>) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let _slot = self.slots.acquire().await.expect("writer never closes");
        let mut guard = self.batch.lock().await;
        if guard.is_none() {
            *guard = Some(Batch {
                transaction: pool.begin_with("BEGIN IMMEDIATE").await?,
                waiters: Vec::new(),
                failed: false,
            });
            // FIFO: writers already waiting can share this commit. No timer or
            // extra delay for a single caller. The committer outlives its caller.
            let shared = self.batch.clone();
            tokio::spawn(async move {
                let mut guard = shared.lock().await;
                let batch = guard.take().expect("one committer per batch");
                let committed = if batch.failed {
                    let _ = batch.transaction.rollback().await;
                    false
                } else {
                    match batch.transaction.commit().await {
                        Ok(()) => true,
                        Err(err) => {
                            tracing::error!(error = %err, "request batch commit failed");
                            false
                        }
                    }
                };
                for reply in batch.waiters {
                    let _ = reply.send(committed);
                }
            });
        }
        let batch = guard.as_mut().unwrap();
        let failed = || ApiError::Internal("request batch did not commit".into());
        if batch.failed {
            return Err(failed());
        }
        let (tx, rx) = oneshot::channel();
        batch.waiters.push(tx);
        // Check rollback even for an application error: a broken outer
        // transaction cannot safely commit its neighbors.
        let result = match batch.transaction.begin().await {
            Ok(mut savepoint) => {
                let result = write(&mut savepoint).await;
                let closed = if result.is_ok() {
                    savepoint.commit().await
                } else {
                    savepoint.rollback().await
                };
                if let Err(err) = closed {
                    batch.failed = true;
                    Err(err.into())
                } else {
                    result
                }
            }
            Err(err) => {
                batch.failed = true;
                Err(err.into())
            }
        };
        drop(guard);
        if rx.await != Ok(true) && result.is_ok() {
            return Err(failed());
        }
        result
    }
}
