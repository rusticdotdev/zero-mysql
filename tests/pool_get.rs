#![cfg(all(feature = "sync", feature = "tokio", feature = "compio"))]
#![allow(clippy::panic_in_result_fn)]

use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use zero_mysql::Opts;
use zero_mysql::error::Error;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const POOL_GET: Duration = Duration::from_millis(500);
const UPPER_BOUND: Duration = Duration::from_secs(5);

fn test_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string())
}

fn pool_opts() -> Result<Opts, Error> {
    let mut opts = Opts::try_from(test_url().as_str())?;
    opts.pool_reset_conn = false;
    opts.pool_max_idle_conn = 3;
    Ok(opts)
}

fn kill(connection_ids: &[u64]) -> TestResult {
    let mut admin = zero_mysql::sync::Conn::new(test_url().as_str())?;
    for id in connection_ids {
        admin.query_drop(&format!("KILL {id}"))?;
    }
    Ok(())
}

// ─── Closing Server ───────────────────────────────────────────────────────────

struct ClosingServer {
    port: u16,
    accepted: Arc<AtomicUsize>,
}

impl ClosingServer {
    fn spawn() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&accepted);
        thread::spawn(move || {
            for stream in listener.incoming() {
                if stream.is_err() {
                    return;
                }
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        Ok(Self { port, accepted })
    }

    fn opts(&self) -> Opts {
        let mut opts = Opts {
            host: "127.0.0.1".into(),
            port: self.port,
            user: "u".into(),
            ..Opts::default()
        };
        opts.client_timeout.pool_get = Some(POOL_GET);
        opts
    }

    fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}

// ─── Flaky Proxy ──────────────────────────────────────────────────────────────

const REJECTED_CONNECTIONS: usize = 3;

struct FlakyProxy {
    port: u16,
    accepted: Arc<AtomicUsize>,
}

impl FlakyProxy {
    fn spawn(upstream_host: String, upstream_port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&accepted);
        thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(client) = client else {
                    return;
                };
                if counter.fetch_add(1, Ordering::SeqCst) < REJECTED_CONNECTIONS {
                    continue;
                }
                let Ok(server) = TcpStream::connect((upstream_host.as_str(), upstream_port)) else {
                    return;
                };
                forward(client, server);
            }
        });
        Ok(Self { port, accepted })
    }

    fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}

fn forward(client: TcpStream, server: TcpStream) {
    let (Ok(mut client_reader), Ok(mut server_reader)) = (client.try_clone(), server.try_clone())
    else {
        return;
    };
    let (mut client_writer, mut server_writer) = (client, server);
    thread::spawn(move || {
        let _ = std::io::copy(&mut client_reader, &mut server_writer);
        let _ = server_writer.shutdown(Shutdown::Write);
    });
    thread::spawn(move || {
        let _ = std::io::copy(&mut server_reader, &mut client_writer);
        let _ = client_writer.shutdown(Shutdown::Write);
    });
}

fn assert_retried_until_deadline<T>(
    result: Result<T, Error>,
    elapsed: Duration,
    server: &ClosingServer,
) {
    assert_timed_out(result, elapsed);
    assert!(server.accepted() >= 2, "accepted {}", server.accepted());
}

fn assert_returned_immediately<T>(result: Result<T, Error>, elapsed: Duration) {
    let error = result.err();
    assert!(
        matches!(&error, Some(Error::InvalidOpts(_))),
        "expected Error::InvalidOpts, got {error:?}"
    );
    assert!(elapsed < Duration::from_millis(100), "{elapsed:?}");
}

fn assert_timed_out<T>(result: Result<T, Error>, elapsed: Duration) {
    let error = result.err();
    assert!(
        matches!(&error, Some(Error::Timeout)),
        "expected Error::Timeout, got {error:?}"
    );
    assert!(
        elapsed >= POOL_GET - Duration::from_millis(20),
        "{elapsed:?}"
    );
    assert!(elapsed < UPPER_BOUND, "{elapsed:?}");
}

// ─── Tokio ────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tokio_get_skips_dead_top_idle_conn() -> TestResult {
    let pool = Arc::new(zero_mysql::tokio::Pool::new(pool_opts()?)?);
    let below = pool.get().await?;
    let top = pool.get().await?;
    let (below_id, top_id) = (below.connection_id(), top.connection_id());
    drop(below);
    drop(top);
    kill(&[top_id])?;

    let mut conn = pool.get().await?;
    assert_eq!(conn.connection_id(), below_id);
    conn.query_drop("SELECT 1").await?;
    Ok(())
}

#[tokio::test]
async fn tokio_get_connects_when_idle_conns_are_dead() -> TestResult {
    let pool = Arc::new(zero_mysql::tokio::Pool::new(pool_opts()?)?);
    let conns = [pool.get().await?, pool.get().await?, pool.get().await?];
    let ids: Vec<u64> = conns.iter().map(|conn| conn.connection_id()).collect();
    drop(conns);
    kill(&ids)?;

    let mut conn = pool.get().await?;
    assert!(!ids.contains(&conn.connection_id()));
    conn.query_drop("SELECT 1").await?;
    Ok(())
}

#[tokio::test]
async fn tokio_get_retries_connect_until_deadline() -> TestResult {
    let server = ClosingServer::spawn()?;
    let pool = Arc::new(zero_mysql::tokio::Pool::new(server.opts())?);
    let started = Instant::now();
    let result = pool.get().await;
    assert_retried_until_deadline(result, started.elapsed(), &server);
    Ok(())
}

#[tokio::test]
async fn tokio_get_returns_invalid_opts_immediately() -> TestResult {
    let pool = Arc::new(zero_mysql::tokio::Pool::new(Opts::default())?);
    let started = Instant::now();
    let result = pool.get().await;
    assert_returned_immediately(result, started.elapsed());
    Ok(())
}

#[tokio::test]
async fn tokio_get_times_out_waiting_for_permit() -> TestResult {
    let mut opts = pool_opts()?;
    opts.pool_max_concurrency = Some(1);
    opts.client_timeout.pool_get = Some(POOL_GET);
    let pool = Arc::new(zero_mysql::tokio::Pool::new(opts)?);
    let _held = pool.get().await?;
    let started = Instant::now();
    let result = pool.get().await;
    assert_timed_out(result, started.elapsed());
    Ok(())
}

// ─── Compio ───────────────────────────────────────────────────────────────────

#[compio::test]
async fn compio_get_skips_dead_top_idle_conn() -> TestResult {
    let pool = zero_mysql::compio::Pool::new(pool_opts()?)?;
    let below = pool.get().await?;
    let top = pool.get().await?;
    let (below_id, top_id) = (below.connection_id(), top.connection_id());
    drop(below);
    drop(top);
    kill(&[top_id])?;

    let mut conn = pool.get().await?;
    assert_eq!(conn.connection_id(), below_id);
    conn.query_drop("SELECT 1").await?;
    Ok(())
}

#[compio::test]
async fn compio_get_connects_when_idle_conns_are_dead() -> TestResult {
    let pool = zero_mysql::compio::Pool::new(pool_opts()?)?;
    let conns = [pool.get().await?, pool.get().await?, pool.get().await?];
    let ids: Vec<u64> = conns.iter().map(|conn| conn.connection_id()).collect();
    drop(conns);
    kill(&ids)?;

    let mut conn = pool.get().await?;
    assert!(!ids.contains(&conn.connection_id()));
    conn.query_drop("SELECT 1").await?;
    Ok(())
}

#[compio::test]
async fn compio_get_retries_connect_until_deadline() -> TestResult {
    let server = ClosingServer::spawn()?;
    let pool = zero_mysql::compio::Pool::new(server.opts())?;
    let started = Instant::now();
    let result = pool.get().await;
    assert_retried_until_deadline(result, started.elapsed(), &server);
    Ok(())
}

#[compio::test]
async fn compio_get_returns_invalid_opts_immediately() -> TestResult {
    let pool = zero_mysql::compio::Pool::new(Opts::default())?;
    let started = Instant::now();
    let result = pool.get().await;
    assert_returned_immediately(result, started.elapsed());
    Ok(())
}

#[compio::test]
async fn compio_get_times_out_waiting_for_permit() -> TestResult {
    let mut opts = pool_opts()?;
    opts.pool_max_concurrency = Some(1);
    opts.client_timeout.pool_get = Some(POOL_GET);
    let pool = zero_mysql::compio::Pool::new(opts)?;
    let _held = pool.get().await?;
    let started = Instant::now();
    let result = pool.get().await;
    assert_timed_out(result, started.elapsed());
    Ok(())
}

// ─── Sync ─────────────────────────────────────────────────────────────────────

#[test]
fn sync_get_skips_dead_top_idle_conn() -> TestResult {
    let pool = Arc::new(zero_mysql::sync::Pool::new(pool_opts()?)?);
    let below = pool.get()?;
    let top = pool.get()?;
    let (below_id, top_id) = (below.connection_id(), top.connection_id());
    drop(below);
    drop(top);
    kill(&[top_id])?;

    let mut conn = pool.get()?;
    assert_eq!(conn.connection_id(), below_id);
    conn.query_drop("SELECT 1")?;
    Ok(())
}

#[test]
fn sync_get_connects_when_idle_conns_are_dead() -> TestResult {
    let pool = Arc::new(zero_mysql::sync::Pool::new(pool_opts()?)?);
    let conns = [pool.get()?, pool.get()?, pool.get()?];
    let ids: Vec<u64> = conns.iter().map(|conn| conn.connection_id()).collect();
    drop(conns);
    kill(&ids)?;

    let mut conn = pool.get()?;
    assert!(!ids.contains(&conn.connection_id()));
    conn.query_drop("SELECT 1")?;
    Ok(())
}

#[test]
fn sync_get_retries_connect_until_success() -> TestResult {
    let mut opts = pool_opts()?;
    let proxy = FlakyProxy::spawn(opts.host.clone(), opts.port)?;
    opts.host = "127.0.0.1".into();
    opts.port = proxy.port;
    let pool = Arc::new(zero_mysql::sync::Pool::new(opts)?);

    let mut conn = pool.get()?;
    conn.query_drop("SELECT 1")?;
    assert_eq!(proxy.accepted(), REJECTED_CONNECTIONS + 1);
    Ok(())
}

#[test]
fn sync_get_returns_invalid_opts_immediately() -> TestResult {
    let pool = Arc::new(zero_mysql::sync::Pool::new(Opts::default())?);
    let started = Instant::now();
    let result = pool.get();
    assert_returned_immediately(result, started.elapsed());
    Ok(())
}

#[test]
fn sync_get_retries_connect_until_deadline() -> TestResult {
    let server = ClosingServer::spawn()?;
    let pool = Arc::new(zero_mysql::sync::Pool::new(server.opts())?);
    let started = Instant::now();
    let result = pool.get();
    assert_retried_until_deadline(result, started.elapsed(), &server);
    Ok(())
}
