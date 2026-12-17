use std::sync::Arc;

use crate::test_macros::{check, check_eq, check_err};
use crate::{Opts, TlsMode};

#[test]
fn default_opts() -> crate::error::Result<()> {
    let opts = Opts::default();
    check!(opts.tcp_nodelay);
    check!(!opts.compress);
    check!(opts.db.is_none());
    check!(opts.host.is_empty());
    check_eq!(opts.port, 3306);
    check!(opts.socket.is_none());
    check!(opts.user.is_empty());
    check!(opts.password.is_empty());
    check_eq!(opts.tls_mode, TlsMode::Insecure);
    check!(opts.init_command.is_none());
    check!(opts.pool_reset_conn);
    check_eq!(opts.pool_max_idle_conn, 100);
    check!(opts.pool_max_concurrency.is_none());
    Ok(())
}

#[test]
fn parse_basic_url() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://localhost")?;
    check_eq!(opts.host, "localhost");
    check_eq!(opts.port, 3306);
    check!(opts.user.is_empty());
    check!(opts.password.is_empty());
    check!(opts.db.is_none());
    Ok(())
}

#[test]
fn parse_url_with_port() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://localhost:3307")?;
    check_eq!(opts.host, "localhost");
    check_eq!(opts.port, 3307);
    Ok(())
}

#[test]
fn parse_url_with_credentials() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://root:password@localhost")?;
    check_eq!(opts.host, "localhost");
    check_eq!(opts.user, "root");
    check_eq!(opts.password.as_str(), "password");
    Ok(())
}

#[test]
fn parse_url_with_database() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://localhost/mydb")?;
    check_eq!(opts.host, "localhost");
    check_eq!(opts.db.as_deref(), Some("mydb"));
    Ok(())
}

#[test]
fn parse_url_with_empty_database() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://localhost/")?;
    check!(opts.db.is_none());
    Ok(())
}

#[test]
fn parse_full_url() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://admin:secret@db.example.com:3308/production")?;
    check_eq!(opts.host, "db.example.com");
    check_eq!(opts.port, 3308);
    check_eq!(opts.user, "admin");
    check_eq!(opts.password.as_str(), "secret");
    check_eq!(opts.db.as_deref(), Some("production"));
    Ok(())
}

#[test]
fn parse_socket_param() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://localhost?socket=/var/run/mysqld/mysqld.sock")?;
    check_eq!(opts.socket.as_deref(), Some("/var/run/mysqld/mysqld.sock"));
    Ok(())
}

#[test]
fn parse_tls_mode_param() -> crate::error::Result<()> {
    for (value, expected) in [
        ("insecure", TlsMode::Insecure),
        ("pki", TlsMode::Pki),
        ("mariadb-channel-binding", TlsMode::MariaDbChannelBinding),
        ("mariadbchannelbinding", TlsMode::MariaDbChannelBinding),
        ("mariadb-hardened", TlsMode::MariaDbHardened),
        ("mariadbhardened", TlsMode::MariaDbHardened),
        ("PKI", TlsMode::Pki),
        ("MariaDbChannelBinding", TlsMode::MariaDbChannelBinding),
        ("MariaDbHardened", TlsMode::MariaDbHardened),
    ] {
        let opts = Opts::try_from(format!("mysql://localhost?tls_mode={value}").as_str())?;
        check_eq!(opts.tls_mode, expected);
    }
    Ok(())
}

#[test]
fn parse_invalid_tls_mode_param() -> crate::error::Result<()> {
    for value in [
        "true",
        "disable",
        "prefer",
        "require",
        "channel-binding",
        "hardened",
    ] {
        let err = check_err!(Opts::try_from(
            format!("mysql://localhost?tls_mode={value}").as_str()
        ));
        check!(
            err.to_string().contains("Invalid tls_mode"),
            "{value}: {err}"
        );
    }
    Ok(())
}

#[test]
fn parse_compress_param() -> crate::error::Result<()> {
    let opts1 = Opts::try_from("mysql://localhost?compress=true")?;
    check!(opts1.compress);

    let opts2 = Opts::try_from("mysql://localhost?compress=false")?;
    check!(!opts2.compress);
    Ok(())
}

#[test]
fn parse_tcp_nodelay_param() -> crate::error::Result<()> {
    let opts1 = Opts::try_from("mysql://localhost?tcp_nodelay=false")?;
    check!(!opts1.tcp_nodelay);

    let opts2 = Opts::try_from("mysql://localhost?tcp_nodelay=true")?;
    check!(opts2.tcp_nodelay);
    Ok(())
}

#[test]
fn parse_init_command_param() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://localhost?init_command=SET%20NAMES%20utf8mb4")?;
    check_eq!(opts.init_command.as_deref(), Some("SET NAMES utf8mb4"));
    Ok(())
}

#[test]
fn parse_pool_reset_conn_param() -> crate::error::Result<()> {
    let opts1 = Opts::try_from("mysql://localhost?pool_reset_conn=false")?;
    check!(!opts1.pool_reset_conn);

    let opts2 = Opts::try_from("mysql://localhost?pool_reset_conn=true")?;
    check!(opts2.pool_reset_conn);
    Ok(())
}

#[test]
fn parse_pool_max_idle_conn_param() -> crate::error::Result<()> {
    let opts1 = Opts::try_from("mysql://localhost?pool_max_idle_conn=50")?;
    check_eq!(opts1.pool_max_idle_conn, 50);

    let opts2 = Opts::try_from("mysql://localhost?pool_max_idle_conn=0")?;
    check_eq!(opts2.pool_max_idle_conn, 0);
    Ok(())
}

#[test]
fn parse_pool_max_concurrency_param() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://localhost?pool_max_concurrency=10")?;
    check_eq!(opts.pool_max_concurrency, Some(10));
    Ok(())
}

#[test]
fn parse_multiple_params() -> crate::error::Result<()> {
    let opts = Opts::try_from(
        "mysql://root:pass@localhost:3307/mydb?tls_mode=pki&compress=true&pool_max_idle_conn=50",
    )?;
    check_eq!(opts.host, "localhost");
    check_eq!(opts.port, 3307);
    check_eq!(opts.user, "root");
    check_eq!(opts.password.as_str(), "pass");
    check_eq!(opts.db.as_deref(), Some("mydb"));
    check_eq!(opts.tls_mode, TlsMode::Pki);
    check!(opts.compress);
    check_eq!(opts.pool_max_idle_conn, 50);
    Ok(())
}

#[test]
fn error_invalid_scheme() -> crate::error::Result<()> {
    let result = Opts::try_from("postgres://localhost");
    let err = check_err!(result);
    check!(err.to_string().contains("Invalid URL scheme"));
    Ok(())
}

#[test]
fn error_invalid_url() -> crate::error::Result<()> {
    let result = Opts::try_from("not a valid url");
    let err = check_err!(result);
    check!(err.to_string().contains("Failed to parse MySQL URL"));
    Ok(())
}

#[test]
fn error_unknown_param() -> crate::error::Result<()> {
    let result = Opts::try_from("mysql://localhost?unknown_param=value");
    let err = check_err!(result);
    check!(err.to_string().contains("Unknown query parameter"));
    Ok(())
}

#[test]
fn error_invalid_bool_value() -> crate::error::Result<()> {
    let result = Opts::try_from("mysql://localhost?compress=yes");
    let err = check_err!(result);
    check!(err.to_string().contains("Invalid boolean value"));
    Ok(())
}

#[test]
fn error_invalid_usize_value() -> crate::error::Result<()> {
    let result = Opts::try_from("mysql://localhost?pool_max_idle_conn=abc");
    let err = check_err!(result);
    check!(err.to_string().contains("Invalid unsigned integer value"));
    Ok(())
}

#[test]
fn error_negative_usize_value() -> crate::error::Result<()> {
    let result = Opts::try_from("mysql://localhost?pool_max_idle_conn=-1");
    check_err!(result);
    Ok(())
}

#[test]
fn parse_ip_address() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://127.0.0.1:3306")?;
    check_eq!(opts.host, "127.0.0.1");
    check_eq!(opts.port, 3306);
    Ok(())
}

#[test]
fn parse_ipv6_address() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://[::1]:3306")?;
    check_eq!(opts.host, "::1");
    check_eq!(opts.port, 3306);
    Ok(())
}

#[test]
fn parse_url_encoded_password() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://root:p%40ssw%2Frd@localhost")?;
    check_eq!(opts.password.as_str(), "p@ssw/rd");
    Ok(())
}

#[test]
fn parse_url_encoded_user_and_db() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://al%40ice:pass@localhost/my%20db")?;
    check_eq!(opts.user, "al@ice");
    check_eq!(opts.db.as_deref(), Some("my db"));
    Ok(())
}

#[test]
fn parse_raw_at_sign_in_password() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://root:p@ss@localhost")?;
    check_eq!(opts.password.as_str(), "p@ss");
    check_eq!(opts.host, "localhost");
    Ok(())
}

#[test]
fn parse_invalid_utf8_in_password() -> crate::error::Result<()> {
    let err = check_err!(Opts::try_from("mysql://root:%FF@localhost"));
    check!(err.to_string().contains("Invalid UTF-8 in URL"));
    Ok(())
}

#[test]
fn parse_empty_password() -> crate::error::Result<()> {
    // Empty password in URL is treated as None
    let opts = Opts::try_from("mysql://root:@localhost")?;
    check_eq!(opts.user, "root");
    check!(opts.password.is_empty());
    Ok(())
}

#[test]
fn parse_no_password() -> crate::error::Result<()> {
    let opts = Opts::try_from("mysql://root@localhost")?;
    check_eq!(opts.user, "root");
    check!(opts.password.is_empty());
    Ok(())
}

#[test]
fn password_debug_shows_presence_only() -> crate::error::Result<()> {
    let without_password = format!("{:?}", Opts::default());
    check!(
        without_password.contains(r#"password: """#),
        "{without_password}"
    );

    let opts = Opts {
        password: "secret".to_string(),
        ..Opts::default()
    };
    let with_password = format!("{opts:?}");
    check!(with_password.contains("password: ***"), "{with_password}");
    check!(!with_password.contains("secret"), "{with_password}");
    Ok(())
}

#[test]
fn password_fn_debug_shows_presence_only() -> crate::error::Result<()> {
    let without_fn = format!("{:?}", Opts::default());
    check!(without_fn.contains("password_fn: None"), "{without_fn}");

    let opts = Opts {
        password_fn: Some(Arc::new(|| Ok("secret".to_string()))),
        ..Opts::default()
    };
    let with_fn = format!("{opts:?}");
    check!(with_fn.contains("password_fn: Some(..)"), "{with_fn}");
    check!(!with_fn.contains("secret"), "{with_fn}");
    Ok(())
}

#[test]
fn stmt_cache_size() -> crate::error::Result<()> {
    check_eq!(Opts::try_from("mysql://localhost")?.stmt_cache_size, 100);
    check_eq!(
        Opts::try_from("mysql://localhost?stmt_cache_size=0")?.stmt_cache_size,
        0
    );
    check!(Opts::try_from("mysql://localhost?stmt_cache_size=x").is_err());
    Ok(())
}
