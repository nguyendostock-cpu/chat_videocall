//! Internal `SqliteReadOnlyPool` (`Semaphore` + `Mutex` + `spawn_blocking`, zero `r2d2`)
//! and query layer (`WP-04`, `ADR-002`, `BLK-G2-01`, `MED-G2-04`).

mod mappers;
mod message_queries;
mod queries;
mod search;

use std::fmt;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::spawn_blocking;

use crate::storage::{DbConnectionFactory, StorageError};

/// RAII guard returning a borrowed read-only `SQLite` connection to the pool before releasing its
/// semaphore permit.
struct PooledConnGuard {
    conn: Option<Connection>,
    pool: Arc<Mutex<Vec<Connection>>>,
    semaphore: Arc<Semaphore>,
    _permit: OwnedSemaphorePermit,
}

impl PooledConnGuard {
    fn conn(&self) -> Result<&Connection, StorageError> {
        self.conn
            .as_ref()
            .ok_or_else(|| StorageError::Pool("pooled connection missing".to_owned()))
    }
}

impl Drop for PooledConnGuard {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            if self.semaphore.is_closed() {
                drop(conn);
                return;
            }
            match self.pool.lock() {
                Ok(mut guard) => guard.push(conn),
                Err(poisoned) => poisoned.into_inner().push(conn),
            }
        }
    }
}

/// Lightweight internal read-only `SQLite` connection pool (~60 lines of safe Rust; zero `r2d2`).
///
/// Opens 2–4 `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` connections via
/// [`DbConnectionFactory`] so UI queries and `FTS5` search run concurrently with the Single-Writer
/// OS thread without ever colliding on `links = "sqlite3"` or holding a `Mutex` across `.await`.
#[derive(Clone)]
pub struct SqliteReadOnlyPool {
    semaphore: Arc<Semaphore>,
    connections: Arc<Mutex<Vec<Connection>>>,
    pool_size: usize,
}

impl fmt::Debug for SqliteReadOnlyPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteReadOnlyPool")
            .field("pool_size", &self.pool_size)
            .field("available_permits", &self.semaphore.available_permits())
            .finish_non_exhaustive()
    }
}

impl SqliteReadOnlyPool {
    /// Opens `pool_size` read-only connections through `factory`.
    pub fn open(factory: &DbConnectionFactory, pool_size: usize) -> Result<Self, StorageError> {
        let count = pool_size.max(1);
        let mut conns = Vec::with_capacity(count);
        for _ in 0..count {
            conns.push(factory.open_reader()?);
        }
        Ok(Self {
            semaphore: Arc::new(Semaphore::new(count)),
            connections: Arc::new(Mutex::new(conns)),
            pool_size: count,
        })
    }

    /// Returns the fixed number of read-only connections managed by this pool.
    #[must_use]
    pub const fn pool_size(&self) -> usize {
        self.pool_size
    }

    /// Closes the pool and immediately drops all idle `SQLite` read-only file handles (prevents
    /// Windows `ERROR_SHARING_VIOLATION` during local DB wipe / encryption reopen).
    pub fn close(&self) {
        self.semaphore.close();
        match self.connections.lock() {
            Ok(mut guard) => guard.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
    }

    /// Runs a synchronous read closure on a pooled read-only connection via `spawn_blocking`.
    pub async fn execute<T, F>(&self, op: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, StorageError> + Send + 'static,
    {
        let sem = Arc::clone(&self.semaphore);
        let permit = Arc::clone(&self.semaphore)
            .acquire_owned()
            .await
            .map_err(|_| StorageError::Pool("read-only pool semaphore closed".to_owned()))?;
        let pool = Arc::clone(&self.connections);

        spawn_blocking(move || {
            let conn = {
                let mut guard = pool
                    .lock()
                    .map_err(|_| StorageError::Pool("read-only pool mutex poisoned".to_owned()))?;
                guard.pop().ok_or_else(|| {
                    StorageError::Pool("read-only pool exhausted despite permit".to_owned())
                })?
            };
            let pooled = PooledConnGuard {
                conn: Some(conn),
                pool,
                semaphore: sem,
                _permit: permit,
            };
            op(pooled.conn()?)
        })
        .await
        .map_err(|err| StorageError::Pool(format!("blocking read task failed: {err}")))?
    }
}

#[cfg(test)]
mod tests;
