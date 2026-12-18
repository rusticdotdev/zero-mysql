#![cfg(all(feature = "tokio", feature = "compio"))]
#![allow(clippy::panic_in_result_fn)]

use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use zero_mysql::error::Error;
use zero_mysql::{ClientTimeout, Opts};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const TIMEOUT: Duration = Duration::from_millis(300);
const TIMEOUT_TOLERANCE: Duration = Duration::from_millis(20);
const UPPER_BOUND: Duration = Duration::from_secs(5);

fn test_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string())
}

// ─── Silent Server ────────────────────────────────────────────────────────────

struct SilentServer {
    port: u16,
    handle: JoinHandle<std::io::Result<()>>,
}

impl SilentServer {
    fn spawn() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept()?;
            drain(stream)
        });
        Ok(Self { port, handle })
    }

    fn opts(&self) -> Opts {
        Opts {
            host: "127.0.0.1".into(),
            port: self.port,
            user: "u".into(),
            ..Opts::default()
        }
    }

    async fn join_on_compio(self) -> TestResult {
        let started = Instant::now();
        while !self.handle.is_finished() {
            if started.elapsed() >= UPPER_BOUND {
                return Err("silent server did not see the client disconnect".into());
            }
            compio::time::sleep(Duration::from_millis(10)).await;
        }
        self.join()
    }

    fn join(self) -> TestResult {
        self.handle
            .join()
            .map_err(|_panic| "silent server thread panicked")??;
        Ok(())
    }
}

fn drain(mut stream: TcpStream) -> std::io::Result<()> {
    std::io::copy(&mut stream, &mut std::io::sink())?;
    Ok(())
}

// ─── Assertions ───────────────────────────────────────────────────────────────

fn assert_timed_out<T>(result: Result<T, Error>, elapsed: Duration, timeout: Duration) {
    let error = result.err();
    assert!(
        matches!(&error, Some(Error::Timeout)),
        "expected Error::Timeout, got {error:?}"
    );
    assert!(
        elapsed >= timeout.saturating_sub(TIMEOUT_TOLERANCE),
        "timed out too early: {elapsed:?} < {timeout:?}"
    );
    assert!(
        elapsed < UPPER_BOUND,
        "timed out too late: {elapsed:?} >= {UPPER_BOUND:?}"
    );
}

// ─── Connect Timeout ──────────────────────────────────────────────────────────

#[tokio::test]
async fn tokio_connect_timeout_against_silent_server() -> TestResult {
    let server = SilentServer::spawn()?;
    let mut opts = server.opts();
    opts.client_timeout.connect = Some(TIMEOUT);
    let started = Instant::now();
    let result = zero_mysql::tokio::Conn::new(opts).await;
    assert_timed_out(result, started.elapsed(), TIMEOUT);
    server.join()
}

#[compio::test]
async fn compio_connect_timeout_against_silent_server() -> TestResult {
    let server = SilentServer::spawn()?;
    let mut opts = server.opts();
    opts.client_timeout.connect = Some(TIMEOUT);
    let started = Instant::now();
    let result = zero_mysql::compio::Conn::new(opts).await;
    assert_timed_out(result, started.elapsed(), TIMEOUT);
    server.join_on_compio().await
}

// ─── Query Timeout ────────────────────────────────────────────────────────────

const SLOW_QUERY: &str = "SELECT SLEEP(2)";
const SHORT_QUERY: &str = "SELECT SLEEP(0.15)";
const QUERY_COUNT: u32 = 4;

fn query_timeout_opts() -> Result<Opts, Error> {
    let mut opts = Opts::try_from(test_url().as_str())?;
    opts.client_timeout.query = Some(TIMEOUT);
    Ok(opts)
}

#[tokio::test]
async fn tokio_query_timeout_breaks_connection() -> TestResult {
    let mut conn = zero_mysql::tokio::Conn::new(query_timeout_opts()?).await?;

    let started = Instant::now();
    let result = conn.query_drop(SLOW_QUERY).await;
    assert_timed_out(result, started.elapsed(), TIMEOUT);
    assert!(conn.is_broken());

    let second = conn.query_drop("SELECT 1").await;
    assert!(matches!(second, Err(Error::ConnectionBroken)), "{second:?}");
    Ok(())
}

#[compio::test]
async fn compio_query_timeout_breaks_connection() -> TestResult {
    let mut conn = zero_mysql::compio::Conn::new(query_timeout_opts()?).await?;

    let started = Instant::now();
    let result = conn.query_drop(SLOW_QUERY).await;
    assert_timed_out(result, started.elapsed(), TIMEOUT);
    assert!(conn.is_broken());

    let second = conn.query_drop("SELECT 1").await;
    assert!(matches!(second, Err(Error::ConnectionBroken)), "{second:?}");
    Ok(())
}

#[tokio::test]
async fn tokio_exec_timeout_breaks_connection() -> TestResult {
    let mut conn = zero_mysql::tokio::Conn::new(query_timeout_opts()?).await?;

    let started = Instant::now();
    let result = conn.exec_drop(SLOW_QUERY, ()).await;
    assert_timed_out(result, started.elapsed(), TIMEOUT);
    assert!(conn.is_broken());
    Ok(())
}

#[compio::test]
async fn compio_exec_timeout_breaks_connection() -> TestResult {
    let mut conn = zero_mysql::compio::Conn::new(query_timeout_opts()?).await?;

    let started = Instant::now();
    let result = conn.exec_drop(SLOW_QUERY, ()).await;
    assert_timed_out(result, started.elapsed(), TIMEOUT);
    assert!(conn.is_broken());
    Ok(())
}

#[tokio::test]
async fn tokio_query_timeout_is_per_request() -> TestResult {
    let mut conn = zero_mysql::tokio::Conn::new(query_timeout_opts()?).await?;
    let started = Instant::now();
    for _ in 0..QUERY_COUNT {
        conn.query_drop(SHORT_QUERY).await?;
    }
    assert!(started.elapsed() > TIMEOUT);
    assert!(!conn.is_broken());
    Ok(())
}

#[compio::test]
async fn compio_query_timeout_is_per_request() -> TestResult {
    let mut conn = zero_mysql::compio::Conn::new(query_timeout_opts()?).await?;
    let started = Instant::now();
    for _ in 0..QUERY_COUNT {
        conn.query_drop(SHORT_QUERY).await?;
    }
    assert!(started.elapsed() > TIMEOUT);
    assert!(!conn.is_broken());
    Ok(())
}

// ─── URL Parsing ──────────────────────────────────────────────────────────────

#[test]
fn url_parses_timeout_options() -> TestResult {
    let opts = Opts::try_from(
        "mysql://u@localhost/db?client_timeout.connect=2.5&client_timeout.query=0&client_timeout.tcp_keepalive_idle_secs=30&client_timeout.tcp_keepalive_interval_secs=5&client_timeout.tcp_keepalive_count=3&client_timeout.pool_get=0.5",
    )?;
    assert_eq!(
        opts.client_timeout.connect,
        Some(Duration::from_millis(2500))
    );
    assert_eq!(opts.client_timeout.query, None);
    assert_eq!(opts.client_timeout.tcp_keepalive_idle_secs, 30);
    assert_eq!(opts.client_timeout.tcp_keepalive_interval_secs, 5);
    assert_eq!(opts.client_timeout.tcp_keepalive_count, 3);
    assert_eq!(
        opts.client_timeout.pool_get,
        Some(Duration::from_millis(500))
    );
    Ok(())
}

fn assert_default_timeouts(client_timeout: ClientTimeout) {
    assert_eq!(client_timeout.connect, Some(Duration::from_secs(5)));
    assert_eq!(client_timeout.query, Some(Duration::from_secs(5)));
    assert_eq!(client_timeout.tcp_keepalive_idle_secs, 1);
    assert_eq!(client_timeout.tcp_keepalive_interval_secs, 1);
    assert_eq!(client_timeout.tcp_keepalive_count, 5);
    assert_eq!(client_timeout.pool_get, Some(Duration::from_secs(30)));
}

#[test]
fn default_timeout_options() -> TestResult {
    assert_default_timeouts(ClientTimeout::default());
    assert_default_timeouts(Opts::default().client_timeout);
    assert_default_timeouts(Opts::try_from("mysql://u@localhost/db")?.client_timeout);
    Ok(())
}

#[test]
fn url_last_timeout_option_wins() -> TestResult {
    let opts = Opts::try_from(
        "mysql://u@localhost/db?client_timeout.connect=1&client_timeout.connect=0&client_timeout.query=0&client_timeout.query=0.25",
    )?;
    assert_eq!(opts.client_timeout.connect, None);
    assert_eq!(opts.client_timeout.query, Some(Duration::from_millis(250)));
    Ok(())
}

#[test]
fn url_rejects_invalid_timeout_options() {
    for query in [
        "client_timeout.connect=abc",
        "client_timeout.connect=",
        "client_timeout.connect=-1",
        "client_timeout.query=NaN",
        "client_timeout.query=inf",
        "client_timeout.pool_get=-1",
        "client_timeout.tcp_keepalive_idle_secs=0",
        "client_timeout.tcp_keepalive_interval_secs=0",
        "client_timeout.tcp_keepalive_idle_secs=1.5",
        "client_timeout.tcp_keepalive_interval_secs=1.5",
        "client_timeout.tcp_keepalive_count=0",
        "client_timeout.tcp_keepalive_count=-1",
        "client_timeout.tcp_keepalive_count=4294967296",
        "client_timeout.tcp_keepalive_count=1.5",
    ] {
        let result = Opts::try_from(format!("mysql://u@localhost/db?{query}").as_str());
        assert!(
            matches!(result, Err(Error::InvalidOpts(_))),
            "{query} gave {result:?}"
        );
    }
}
