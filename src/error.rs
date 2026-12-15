use thiserror::Error;

pub use color_eyre::eyre::eyre;

use crate::protocol::{response::ErrPayload, response::ErrPayloadBytes};

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Invalid usage: {0}")]
    InvalidUsage(String),
    #[error("Invalid options: {0}")]
    InvalidOpts(String),
    #[error("Encode error: {0}")]
    Encode(String),
    #[error("Decode error: {0}")]
    Decode(String),
    #[error("Server error: {0}")]
    Server(#[from] ErrPayload),
    #[error("Network error: {0}")]
    Network(#[from] std::io::Error),
    #[error("Authentication failed on the client side: {0}")]
    ClientSideAuth(String),
    #[error("Incompatible server: {0}")]
    IncompatibleServer(String),
    #[error("Unsupported: {0}")]
    Unsupported(String),
    #[error("Protocol bug: {0}")]
    ProtocolBug(#[from] color_eyre::Report),
    #[error("Connection is broken")]
    ConnectionBroken,
}

impl<'buf> From<ErrPayloadBytes<'buf>> for Error {
    fn from(value: ErrPayloadBytes) -> Self {
        match ErrPayload::try_from(value) {
            Ok(err_payload) => Error::Server(err_payload),
            Err(err) => err,
        }
    }
}

impl From<core::convert::Infallible> for Error {
    fn from(err: core::convert::Infallible) -> Self {
        match err {}
    }
}

impl Error {
    pub fn from_debug(err: impl std::fmt::Debug) -> Self {
        Self::ProtocolBug(color_eyre::eyre::eyre!(format!("{:#?}", err)))
    }

    /// Returns true if the error indicates the connection is broken and cannot be reused.
    ///
    /// This is conservative - returns true (broken) when in doubt.
    pub fn is_conn_broken(&self) -> bool {
        match self {
            Error::Server(err_payload) => {
                match err_payload.sql_state.as_str() {
                    // Integrity errors - connection still usable
                    "23000" => false,
                    // Data errors - connection still usable
                    "22001" | "22003" | "22007" | "22012" => false,
                    // Programming errors - connection still usable
                    "42000" | "42S02" | "42S22" => false,
                    // Not supported - connection still usable
                    "0A000" => false,
                    // Everything else - assume broken
                    _ => true,
                }
            }
            Error::InvalidUsage(_) | Error::Encode(_) | Error::Decode(_) => false,
            Error::InvalidOpts(_)
            | Error::Network(_)
            | Error::ClientSideAuth(_)
            | Error::IncompatibleServer(_)
            | Error::Unsupported(_)
            | Error::ProtocolBug(_)
            | Error::ConnectionBroken => true,
        }
    }
}

impl<Src, Dst: ?Sized> From<zerocopy::CastError<Src, Dst>> for Error {
    fn from(err: zerocopy::CastError<Src, Dst>) -> Self {
        Self::ProtocolBug(color_eyre::eyre::eyre!("{:#?}", err))
    }
}
