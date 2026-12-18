#![warn(
    clippy::expect_used,
    clippy::get_unwrap,
    clippy::unwrap_in_result,
    clippy::unwrap_used
)]

//! A high-performance MySQL client library.
//!
//! [User Guide](https://elbaro.github.io/zero-mysql/)

#[cfg(any(feature = "tokio", feature = "compio"))]
mod backoff;
mod buffer;
mod buffer_pool;
mod conn_state;
pub mod constant;
pub mod error;
pub mod handler;
mod nightly;
mod object_id;
mod opts;
mod prepared;
pub mod protocol;
pub mod raw;
pub mod ref_row;
mod statement;
mod statement_cache;
pub mod sync;
#[cfg(any(feature = "sync-tls", feature = "tokio-tls", feature = "compio-tls"))]
mod tls;
pub mod value;

pub use buffer::BufferSet;
pub use buffer_pool::BufferPool;
pub use conn_state::ConnState;
pub use opts::{ClientTimeout, Opts, TlsMode};
pub use prepared::PreparedStatement;
pub use statement::{IntoStatement, Statement};

/// The rustls version used for TLS, for building [`Opts::tls_config`].
#[cfg(any(feature = "sync-tls", feature = "tokio-tls", feature = "compio-tls"))]
pub use rustls;

#[cfg(feature = "tokio")]
pub mod tokio;

#[cfg(feature = "compio")]
pub mod compio;

#[cfg(all(feature = "diesel", feature = "sync"))]
pub mod diesel;

#[cfg(feature = "derive")]
pub use zero_mysql_derive as r#macro;

#[cfg(test)]
mod buffer_test;
#[cfg(test)]
mod constant_test;
#[cfg(all(test, feature = "with-jiff"))]
mod jiff_test;
#[cfg(test)]
mod opts_test;
#[cfg(test)]
mod test_macros;
#[cfg(test)]
mod value_test;
