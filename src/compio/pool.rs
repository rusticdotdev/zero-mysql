//! Asynchronous connection pool for compio (single-threaded, Rc-based).

use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::{Error, Result};
use crate::opts::Opts;

use super::Conn;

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
        let permit = if let Some(sem) = &self.semaphore {
            Some(
                Arc::clone(sem)
                    .acquire_owned()
                    .await
                    .map_err(|_unhelpful_err| {
                        Error::ProtocolBug(color_eyre::eyre::eyre!("pool semaphore is closed"))
                    })?,
            )
        } else {
            None
        };
        let conn = loop {
            let candidate = self.conns.borrow_mut().pop();
            match candidate {
                Some(mut c) => {
                    if c.ping().await.is_ok() {
                        break c;
                    }
                }
                None => break Conn::new(self.opts.clone()).await?,
            }
        };
        Ok(PooledConn {
            conn: ManuallyDrop::new(conn),
            pool: Rc::clone(self),
            permit,
        })
    }

    fn check_in(self: &Rc<Self>, mut conn: Conn, permit: Option<OwnedSemaphorePermit>) {
        if conn.is_broken() {
            return;
        }
        if !self.opts.pool_reset_conn {
            self.push_idle(conn);
            return;
        }
        let pool = Rc::clone(self);
        let reset = async move {
            if conn.reset(&pool.opts).await.is_ok() {
                pool.push_idle(conn);
            }
            drop(permit);
        };
        // Without a runtime (e.g. during shutdown) the connection cannot be
        // reset, so it is dropped instead of returned to the pool.
        let _ = compio::runtime::Runtime::try_with_current(|rt| rt.spawn(reset).detach());
    }

    fn push_idle(&self, conn: Conn) {
        let mut conns = self.conns.borrow_mut();
        if conns.len() < self.max_idle {
            conns.push(conn);
        }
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
