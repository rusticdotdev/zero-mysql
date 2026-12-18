use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Instant;

use crate::backoff::{full_jitter, is_permanent};
use crate::error::{Error, Result};
use crate::opts::Opts;
use crate::protocol::command::utility::restore_opts_sql;

use super::Conn;
use super::semaphore::{Permit, Semaphore};

const MAX_PINGED_IDLE_CONNS: usize = 2;

pub struct Pool {
    opts: Opts,
    conns: Mutex<Vec<Conn>>,
    max_idle: usize,
    semaphore: Option<Arc<Semaphore>>,
}

impl Pool {
    pub fn new(opts: Opts) -> Result<Self> {
        opts.check_pool_max_concurrency()?;
        let semaphore = opts
            .pool_max_concurrency
            .map(|n| Arc::new(Semaphore::new(n)));
        Ok(Self {
            conns: Mutex::new(Vec::new()),
            max_idle: opts.pool_max_idle_conn,
            opts,
            semaphore,
        })
    }

    pub fn get(self: &Arc<Self>) -> Result<PooledConn> {
        let started = Instant::now();
        let permit = self.semaphore.as_ref().map(Semaphore::acquire);
        let conn = 'conn: {
            for _ in 0..MAX_PINGED_IDLE_CONNS {
                let Some(mut conn) = self.pop_idle() else {
                    break;
                };
                if conn.ping().is_ok() {
                    break 'conn conn;
                }
            }
            let mut attempt = 0;
            loop {
                match Conn::new(self.opts.clone()) {
                    Ok(conn) => break 'conn conn,
                    Err(error) if is_permanent(&error) => return Err(error),
                    Err(_) => {}
                }
                let pool_get = self.opts.client_timeout.pool_get;
                if pool_get.is_some_and(|pool_get| started.elapsed() >= pool_get) {
                    return Err(Error::Timeout);
                }
                thread::sleep(full_jitter(attempt));
                attempt = attempt.saturating_add(1);
            }
        };
        Ok(PooledConn {
            conn: ManuallyDrop::new(conn),
            pool: Arc::clone(self),
            permit,
        })
    }

    fn pop_idle(&self) -> Option<Conn> {
        self.conns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
    }

    fn check_in(&self, mut conn: Conn) {
        if conn.is_broken() {
            return;
        }
        if self.opts.pool_reset_conn && reset_to_opts(&mut conn, &self.opts).is_err() {
            return;
        }
        self.push_idle(conn);
    }

    fn push_idle(&self, conn: Conn) {
        let mut conns = self.conns.lock().unwrap_or_else(PoisonError::into_inner);
        if conns.len() < self.max_idle {
            conns.push(conn);
        }
    }
}

fn reset_to_opts(conn: &mut Conn, opts: &Opts) -> Result<()> {
    let restore_sql = restore_opts_sql(opts, &conn.state);
    conn.reset()?;
    match restore_sql {
        Some(sql) => conn.query_drop_opts_sql(&sql),
        None => Ok(()),
    }
}

pub struct PooledConn {
    pool: Arc<Pool>,
    conn: ManuallyDrop<Conn>,
    permit: Option<Permit>,
}

impl Deref for PooledConn {
    type Target = Conn;
    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl DerefMut for PooledConn {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.conn
    }
}

impl Drop for PooledConn {
    fn drop(&mut self) {
        // SAFETY: conn is never accessed after this
        let conn = unsafe { ManuallyDrop::take(&mut self.conn) };
        self.pool.check_in(conn);
        // Release after check-in so the next permit holder reuses this connection.
        drop(self.permit.take());
    }
}
