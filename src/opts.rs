use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use url::Url;

use crate::buffer_pool::{BufferPool, GLOBAL_BUFFER_POOL};
use crate::constant::CapabilityFlags;
use crate::error::Error;

/// TLS connection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TlsMode {
    /// accept any auth method provided by the server
    #[default]
    Insecure,
    /// verifies the server cert and the trust chain
    Pki,
    /// reject all auth methods except mysql_native_password (MariaDB 11.4+)
    MariaDbChannelBinding,
    /// pki + channel binding
    MariaDbHardened,
}

impl TlsMode {
    pub(crate) fn requires_tls(self) -> bool {
        self != Self::Insecure
    }

    #[cfg(any(feature = "sync-tls", feature = "tokio-tls", feature = "compio-tls"))]
    pub(crate) fn requires_certificate_verification(self) -> bool {
        matches!(self, Self::Pki | Self::MariaDbHardened)
    }

    pub(crate) fn requires_channel_binding(self) -> bool {
        matches!(self, Self::MariaDbChannelBinding | Self::MariaDbHardened)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientTimeout {
    pub connect: Option<Duration>,
    pub query: Option<Duration>,
    pub tcp_keepalive_idle_secs: u32,
    pub tcp_keepalive_interval_secs: u32,
    pub tcp_keepalive_count: u32,
    pub pool_get: Option<Duration>,
}

impl Default for ClientTimeout {
    fn default() -> Self {
        Self {
            connect: Some(Duration::from_secs(5)),
            query: Some(Duration::from_secs(5)),
            tcp_keepalive_idle_secs: 1,
            tcp_keepalive_interval_secs: 1,
            tcp_keepalive_count: 5,
            pool_get: Some(Duration::from_secs(30)),
        }
    }
}

/// A configuration for connection
///
/// ```rs
/// let mut opts1 = Opts::default();
/// opts1.port = 5000;
///
/// let mut opts2 = Opts::try_from("mysql://root:password@localhost:3306?compress=true&tcp_nodelay=false");
/// opts2.compress = true;
/// ```
#[derive(derive_more::Debug, Clone)]
pub struct Opts {
    /// Enable TCP_NODELAY socket option to disable Nagle's algorithm.
    /// Unix socket is not affected.
    ///
    /// Default: `true`
    pub tcp_nodelay: bool,

    /// The client capabilities are `CAPABILITIES_ALWAYS_ENABLED | (opts.capabilities & CAPABILITIES_CONFIGURABLE)`.
    /// The final negotiated capabilities are `SERVER_CAPABILITIES & CLIENT_CAPABILITIES`.
    ///
    /// Default: `CapabilityFlags::empty()`
    pub capabilities: CapabilityFlags,

    /// Enable compression for the connection.
    ///
    /// Default: `false`
    pub compress: bool,

    /// Database name to use.
    ///
    /// Default: `None`
    pub db: Option<String>,

    /// Hostname or IP address.
    ///
    /// Default: `""`
    pub host: String,

    /// Port number for the MySQL server.
    ///
    /// Default: `3306`
    pub port: u16,

    /// Unix socket path. Only supported on Unix platforms.
    ///
    /// Default: `None`
    pub socket: Option<String>,

    /// Username for authentication (can be empty for anonymous connections).
    ///
    /// Default: `""`
    pub user: String,

    /// Password for authentication.
    ///
    /// Default: `""`
    #[debug("{}", if password.is_empty() { r#""""# } else { "***" })]
    pub password: String,

    #[debug("{}", if password_fn.is_some() { "Some(..)" } else { "None" })]
    pub password_fn: Option<Arc<dyn Fn() -> Result<String, Error> + Send + Sync>>,

    /// TLS connection mode.
    ///
    /// Default: `TlsMode::Insecure`
    pub tls_mode: TlsMode,

    /// rustls client config for TLS connections.
    ///
    /// Set this to trust a private CA or to present a client certificate.
    /// Build the config with [`crate::rustls`] so that the rustls versions match,
    /// and with the aws-lc-rs provider, which this crate uses:
    ///
    /// ```no_run
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// use std::sync::Arc;
    /// use zero_mysql::rustls::pki_types::{pem::PemObject, CertificateDer};
    /// use zero_mysql::rustls::{crypto::aws_lc_rs, ClientConfig, RootCertStore};
    ///
    /// let mut roots = RootCertStore::empty();
    /// for cert in CertificateDer::pem_file_iter("/etc/myapp/db-ca.pem")? {
    ///     roots.add(cert?)?;
    /// }
    /// let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
    ///     .with_safe_default_protocol_versions()?
    ///     .with_root_certificates(roots)
    ///     .with_no_client_auth();
    ///
    /// let mut opts = zero_mysql::Opts::default();
    /// opts.tls_config = Some(Arc::new(config));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// `None` uses the platform certificate verifier, built once and shared by
    /// all connections.
    ///
    /// Default: `None`
    #[cfg(any(feature = "sync-tls", feature = "tokio-tls", feature = "compio-tls"))]
    pub tls_config: Option<Arc<rustls::ClientConfig>>,

    /// SQL command to execute after connection is established.
    ///
    /// Default: `None`
    pub init_command: Option<String>,

    /// Reset connection state when returning to pool.
    ///
    /// Default: `true`
    pub pool_reset_conn: bool,

    /// Maximum number of idle connections in the pool.
    ///
    /// Default: `100`
    pub pool_max_idle_conn: usize,

    /// Maximum number of concurrent connections (active + idle).
    /// `None` means unlimited.
    ///
    /// Default: `None`
    pub pool_max_concurrency: Option<usize>,

    pub stmt_cache_size: usize,

    pub client_timeout: ClientTimeout,

    /// `BufferPool` to reuse byte buffers (`Vec<u8>`).
    ///
    /// Default: `GLOBAL_BUFFER_POOL`
    pub buffer_pool: Arc<BufferPool>,
}

impl Opts {
    pub(crate) fn get_password(&self) -> Result<Cow<'_, str>, Error> {
        match &self.password_fn {
            Some(password_fn) => password_fn().map(Cow::Owned),
            None => Ok(Cow::Borrowed(&self.password)),
        }
    }

    pub(crate) fn check_pool_max_concurrency(&self) -> Result<(), Error> {
        if self.pool_max_concurrency == Some(0) {
            return Err(Error::InvalidOpts(
                "pool_max_concurrency must be at least 1".to_string(),
            ));
        }
        Ok(())
    }

    pub(crate) fn set_tcp_keepalive<S>(&self, socket: &S) -> Result<(), Error>
    where
        for<'a> socket2::SockRef<'a>: From<&'a S>,
    {
        if self.client_timeout.tcp_keepalive_idle_secs == 0
            || self.client_timeout.tcp_keepalive_interval_secs == 0
            || self.client_timeout.tcp_keepalive_count == 0
        {
            return Err(Error::InvalidOpts(format!(
                "tcp_keepalive_idle_secs, tcp_keepalive_interval_secs and tcp_keepalive_count must be at least 1, got {}, {}, {}",
                self.client_timeout.tcp_keepalive_idle_secs,
                self.client_timeout.tcp_keepalive_interval_secs,
                self.client_timeout.tcp_keepalive_count
            )));
        }
        let keepalive = socket2::TcpKeepalive::new().with_time(Duration::from_secs(u64::from(
            self.client_timeout.tcp_keepalive_idle_secs,
        )));
        #[cfg(any(
            target_os = "android",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "illumos",
            target_os = "ios",
            target_os = "linux",
            target_os = "macos",
            target_os = "netbsd",
            target_os = "windows",
        ))]
        let keepalive = keepalive
            .with_interval(Duration::from_secs(u64::from(
                self.client_timeout.tcp_keepalive_interval_secs,
            )))
            .with_retries(self.client_timeout.tcp_keepalive_count);
        socket2::SockRef::from(socket).set_tcp_keepalive(&keepalive)?;
        Ok(())
    }
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            tcp_nodelay: true,
            capabilities: CapabilityFlags::empty(),
            compress: false,
            db: None,
            host: String::new(),
            port: 3306,
            socket: None,
            user: String::new(),
            password: String::new(),
            password_fn: None,
            tls_mode: TlsMode::Insecure,
            #[cfg(any(feature = "sync-tls", feature = "tokio-tls", feature = "compio-tls"))]
            tls_config: None,
            init_command: None,
            pool_reset_conn: true,
            pool_max_idle_conn: 100,
            pool_max_concurrency: None,
            stmt_cache_size: 100,
            client_timeout: ClientTimeout::default(),
            buffer_pool: Arc::clone(&GLOBAL_BUFFER_POOL),
        }
    }
}

/// Parse a boolean value from a query parameter.
/// Accepts: "1", "0", "true", "false", "True", "False"
fn parse_bool(key: &str, value: &str) -> Result<bool, Error> {
    match value {
        "1" | "true" | "True" => Ok(true),
        "0" | "false" | "False" => Ok(false),
        _ => Err(Error::InvalidOpts(format!(
            "Invalid boolean value '{}' for parameter '{}', expected 1, 0, true, false, True, or False",
            value, key
        ))),
    }
}

/// Parse a usize value from a query parameter.
fn parse_usize(key: &str, value: &str) -> Result<usize, Error> {
    value.parse().map_err(|_unhelpful_err| {
        Error::InvalidOpts(format!(
            "Invalid unsigned integer value '{}' for parameter '{}'",
            value, key
        ))
    })
}

fn parse_seconds(key: &str, value: &str) -> Result<Option<Duration>, Error> {
    let duration = value
        .parse()
        .ok()
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .ok_or_else(|| Error::InvalidOpts(format!("Invalid {}: {}", key, value)))?;
    Ok((!duration.is_zero()).then_some(duration))
}

fn parse_positive(key: &str, value: &str) -> Result<u32, Error> {
    value
        .parse()
        .ok()
        .filter(|parsed| *parsed > 0)
        .ok_or_else(|| Error::InvalidOpts(format!("Invalid {}: {}", key, value)))
}

/// Decode a percent-encoded URL component such as the user or password.
fn percent_decode(s: &str) -> Result<String, Error> {
    percent_encoding::percent_decode_str(s)
        .decode_utf8()
        .map(|s| s.into_owned())
        .map_err(|e| Error::InvalidOpts(format!("Invalid UTF-8 in URL: {}", e)))
}

/// Parse connection options from a MySQL URL.
///
/// # URL Format
///
/// ```text
/// mysql://[user[:password]@]host[:port][/database][?parameters]
/// ```
///
/// # Query Parameters
///
/// - `socket`
/// - `tls_mode`: `insecure`, `pki`, `mariadb-channel-binding`, `mariadb-hardened`
/// - `compress`
/// - `tcp_nodelay`
/// - `init_command`
/// - `pool_reset_conn`
/// - `pool_max_idle_conn`
/// - `pool_max_concurrency`
/// - `client_timeout.connect`
/// - `client_timeout.query`
/// - `client_timeout.tcp_keepalive_idle_secs`
/// - `client_timeout.tcp_keepalive_interval_secs`
/// - `client_timeout.tcp_keepalive_count`
/// - `client_timeout.pool_get`
///
/// Boolean values accept: `1`, `0`, `true`, `false`, `True`, `False`
///
/// The user, password and database are percent-decoded, so characters such as
/// `/`, `#` and `?` can be written as `%2F`, `%23` and `%3F`. A literal `%`
/// followed by two hex digits must be written as `%25`.
///
/// # Examples
///
/// ```
/// use zero_mysql::Opts;
///
/// // Basic connection
/// let opts = Opts::try_from("mysql://localhost").unwrap();
///
/// // With credentials and database
/// let opts = Opts::try_from("mysql://root:password@localhost:3306/mydb").unwrap();
///
/// // With query parameters
/// let opts = Opts::try_from("mysql://localhost?tls_mode=pki&compress=true").unwrap();
///
/// // Unix socket (hostname is ignored)
/// let opts = Opts::try_from("mysql://localhost?socket=/var/run/mysqld/mysqld.sock").unwrap();
/// ```
impl TryFrom<&Url> for Opts {
    type Error = Error;

    fn try_from(url: &Url) -> Result<Self, Self::Error> {
        if url.scheme() != "mysql" {
            return Err(Error::InvalidOpts(format!(
                "Invalid URL scheme '{}', expected 'mysql'",
                url.scheme()
            )));
        }

        let host = url
            .host_str()
            .unwrap_or_default()
            .trim_matches(['[', ']'])
            .to_string();
        let port = url.port().unwrap_or(3306);
        let user = percent_decode(url.username())?;
        let password = percent_decode(url.password().unwrap_or_default())?;
        let db = url
            .path()
            .strip_prefix('/')
            .filter(|db| !db.is_empty())
            .map(percent_decode)
            .transpose()?;

        let mut opts = Self {
            host,
            port,
            user,
            password,
            db,
            ..Default::default()
        };

        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "socket" => opts.socket = Some(value.into_owned()),
                "tls_mode" => {
                    opts.tls_mode = match value.to_ascii_lowercase().as_str() {
                        "insecure" => TlsMode::Insecure,
                        "pki" => TlsMode::Pki,
                        "mariadb-channel-binding" | "mariadbchannelbinding" => {
                            TlsMode::MariaDbChannelBinding
                        }
                        "mariadb-hardened" | "mariadbhardened" => TlsMode::MariaDbHardened,
                        _ => {
                            return Err(Error::InvalidOpts(format!(
                                "Invalid tls_mode: expected one of ['insecure', 'pki', 'mariadb-channel-binding', 'mariadb-hardened'], got {}",
                                value
                            )));
                        }
                    };
                }
                "compress" => opts.compress = parse_bool(&key, &value)?,
                "tcp_nodelay" => opts.tcp_nodelay = parse_bool(&key, &value)?,
                "init_command" => opts.init_command = Some(value.into_owned()),
                "pool_reset_conn" => opts.pool_reset_conn = parse_bool(&key, &value)?,
                "pool_max_idle_conn" => opts.pool_max_idle_conn = parse_usize(&key, &value)?,
                "stmt_cache_size" => opts.stmt_cache_size = parse_usize(&key, &value)?,
                "pool_max_concurrency" => {
                    opts.pool_max_concurrency = Some(parse_usize(&key, &value)?)
                }
                "client_timeout.connect" => {
                    opts.client_timeout.connect = parse_seconds(&key, &value)?;
                }
                "client_timeout.query" => {
                    opts.client_timeout.query = parse_seconds(&key, &value)?;
                }
                "client_timeout.tcp_keepalive_idle_secs" => {
                    opts.client_timeout.tcp_keepalive_idle_secs = parse_positive(&key, &value)?;
                }
                "client_timeout.tcp_keepalive_interval_secs" => {
                    opts.client_timeout.tcp_keepalive_interval_secs = parse_positive(&key, &value)?;
                }
                "client_timeout.tcp_keepalive_count" => {
                    opts.client_timeout.tcp_keepalive_count = parse_positive(&key, &value)?;
                }
                "client_timeout.pool_get" => {
                    opts.client_timeout.pool_get = parse_seconds(&key, &value)?;
                }
                _ => {
                    return Err(Error::InvalidOpts(format!(
                        "Unknown query parameter '{}'",
                        key
                    )));
                }
            }
        }

        Ok(opts)
    }
}

impl TryFrom<&str> for Opts {
    type Error = Error;

    fn try_from(url: &str) -> Result<Self, Self::Error> {
        let parsed = Url::parse(url)
            .map_err(|e| Error::InvalidOpts(format!("Failed to parse MySQL URL: {}", e)))?;
        Self::try_from(&parsed)
    }
}
