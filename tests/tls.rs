use std::env;
use zero_mysql::error::Error;
use zero_mysql::{Opts, TlsMode};

include!("common/check.rs");
include!("common/check_err.rs");

fn opts(tls_mode: TlsMode) -> Result<Opts, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    let mut opts = Opts::try_from(url.as_str())?;
    opts.tls_mode = tls_mode;
    Ok(opts)
}

fn sends_certificate_digest() -> Result<bool, Error> {
    let conn = zero_mysql::sync::Conn::new(opts(TlsMode::Insecure)?)?;
    let server_version = String::from_utf8_lossy(conn.server_version());
    let mut numbers = server_version
        .trim_start_matches("5.5.5-")
        .split('.')
        .map_while(|number| number.parse::<u32>().ok());
    let version = (
        numbers.next().unwrap_or_default(),
        numbers.next().unwrap_or_default(),
    );
    Ok(conn.is_mariadb() && version >= (11, 4))
}

fn check_channel_binding<T>(result: Result<T, Error>) -> Result<(), Error> {
    if sends_certificate_digest()? {
        result?;
    } else {
        let error = check_err!(result);
        check!(matches!(error, Error::IncompatibleServer(_)), "{error:?}");
    }
    Ok(())
}

#[test]
fn sync_channel_binding() -> Result<(), Error> {
    check_channel_binding(zero_mysql::sync::Conn::new(opts(
        TlsMode::MariaDbChannelBinding,
    )?))
}

#[tokio::test]
async fn tokio_channel_binding() -> Result<(), Error> {
    check_channel_binding(zero_mysql::tokio::Conn::new(opts(TlsMode::MariaDbChannelBinding)?).await)
}

#[compio::test]
async fn compio_channel_binding() -> Result<(), Error> {
    check_channel_binding(
        zero_mysql::compio::Conn::new(opts(TlsMode::MariaDbChannelBinding)?).await,
    )
}

#[test]
fn pki_rejects_self_signed_certificate() -> Result<(), Error> {
    zero_mysql::sync::Conn::new(opts(TlsMode::Insecure)?)?;
    check_err!(zero_mysql::sync::Conn::new(opts(TlsMode::Pki)?));
    Ok(())
}
