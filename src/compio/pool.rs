//! Asynchronous connection pool for compio (single-threaded, Rc-based).

use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::backoff::{full_jitter, is_permanent};
use crate::error::{Error, Result};
use crate::opts::Opts;
use crate::protocol::command::utility::restore_opts_sql;

use super::Conn;
use super::conn::timeout;

const MAX_PINGED_IDLE_CONNS: usize = 2;

pub struct Pool {
    opts: Opts,
    conns: RefCell<Vec<Conn>>,
    max_idle: usize,
    semaphore: Option<Arc<Semaphore>>,
}

impl Pool {
    pub fn new(opts: Opts) -> Result<Rc<Self>> {
        opts.check_pool_max_concurrency()?;
        let max_idle = opts.pool_max_idle_conn;
        let semaphore = opts
            .pool_max_concurrency
            .map(|n| Arc::new(Semaphore::new(n)));
        Ok(Rc::new(Self {
            opts,
            conns: RefCell::new(Vec::new()),
            max_idle,
            semaphore,
        }))
    }

    pub async fn get(self: &Rc<Self>) -> Result<PooledConn> {
        timeout(self.opts.client_timeout.pool_get, async {
            let permit = match &self.semaphore {
                Some(sem) => Some(Arc::clone(sem).acquire_owned().await.map_err(
                    |_unhelpful_err| {
                        Error::ProtocolBug(color_eyre::eyre::eyre!("pool semaphore is closed"))
                    },
                )?),
                None => None,
            };
            let conn = 'conn: {
                for _ in 0..MAX_PINGED_IDLE_CONNS {
                    let Some(mut conn) = self.conns.borrow_mut().pop() else {
                        break;
                    };
                    if conn.ping().await.is_ok() {
                        break 'conn conn;
                    }
                }
                let mut attempt = 0;
                loop {
                    match Conn::new(self.opts.clone()).await {
                        Ok(conn) => break 'conn conn,
                        Err(error) if is_permanent(&error) => return Err(error),
                        Err(_) => {}
                    }
                    compio::time::sleep(full_jitter(attempt)).await;
                    attempt = attempt.saturating_add(1);
                }
            };
            Ok(PooledConn {
                conn: ManuallyDrop::new(conn),
                pool: Rc::clone(self),
                permit,
            })
        })
        .await
    }

    fn check_in(self: &Rc<Self>, mut conn: Conn, permit: Option<OwnedSemaphorePermit>) {
        if conn.is_broken() {
            return;
        }
        if !self.opts.pool_reset_conn {
            match self.push_idle(conn) {
                Some(excess_conn) => conn = excess_conn,
                None => return,
            }
        }
        let pool = Rc::clone(self);
        let reset_or_close = async move {
            let unused = if pool.opts.pool_reset_conn
                && reset_to_opts(&mut conn, &pool.opts).await.is_ok()
            {
                pool.push_idle(conn)
            } else {
                Some(conn)
            };
            if let Some(unused_conn) = unused {
                let _ = unused_conn.close().await;
            }
            drop(permit);
        };
        // Without a runtime (e.g. during shutdown) the connection cannot be
        // reset, so it is dropped instead of returned to the pool.
        let _ = compio::runtime::Runtime::try_with_current(|rt| rt.spawn(reset_or_close).detach());
    }

    fn push_idle(&self, conn: Conn) -> Option<Conn> {
        let mut conns = self.conns.borrow_mut();
        if conns.len() < self.max_idle {
            conns.push(conn);
            None
        } else {
            Some(conn)
        }
    }
}

async fn reset_to_opts(conn: &mut Conn, opts: &Opts) -> Result<()> {
    let restore_sql = restore_opts_sql(opts, &conn.state);
    conn.reset().await?;
    match restore_sql {
        Some(sql) => conn.query_drop_opts_sql(&sql).await,
        None => Ok(()),
    }
}

pub struct PooledConn {
    pool: Rc<Pool>,
    conn: ManuallyDrop<Conn>,
    permit: Option<OwnedSemaphorePermit>,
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
        self.pool.check_in(conn, self.permit.take());
    }
}
