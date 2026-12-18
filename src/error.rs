use thiserror::Error;

pub use color_eyre::eyre::eyre;

use crate::protocol::{response::ErrPayload, response::ErrPayloadBytes};

pub type Result<T> = core::result::Result<T, Error>;

const ER_CLIENT_INTERACTION_TIMEOUT: u16 = 4031;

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
    #[error("Timed out")]
    Timeout,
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
    pub fn is_connection_broken(&self) -> bool {
        match self {
            Error::Server(err) => {
                err.sql_state.starts_with("08") || err.error_code == ER_CLIENT_INTERACTION_TIMEOUT
            }
            Error::InvalidUsage(_) | Error::Encode(_) | Error::Decode(_) => false,
            Error::InvalidOpts(_)
            | Error::Network(_)
            | Error::Timeout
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_error_is_connection_broken() {
        for (error_code, sql_state, broken) in [
            (1053, "08S01", true),
            (1153, "08S01", true),
            (4031, "HY000", true),
            (1050, "42S01", false),
            (1205, "HY000", false),
            (1213, "40001", false),
        ] {
            let error = Error::Server(ErrPayload {
                error_code,
                sql_state: sql_state.to_string(),
                message: String::new(),
            });
            assert_eq!(error.is_connection_broken(), broken, "{error}");
        }
    }
}
