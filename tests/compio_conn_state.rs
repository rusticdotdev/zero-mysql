use std::env;
use zero_mysql::Opts;
use zero_mysql::compio::Conn;
use zero_mysql::constant::ServerStatusFlags;
use zero_mysql::error::Error;

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/check_err.rs");

fn get_opts() -> Result<Opts, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Opts::try_from(url.as_str())
}

#[compio::test]
async fn unsupported_session_variables_are_rejected() -> Result<(), Error> {
    for sql in [
        "SET NAMES latin1",
        "SET NAMES utf8mb3",
        "SET NAMES latin1; SELECT 1",
        "SET character_set_client = latin1",
        "SET character_set_connection = latin1",
        "SET character_set_results = NULL",
        "SET session_track_schema = OFF",
    ] {
        let mut conn = Conn::new(get_opts()?).await?;
        let error = check_err!(conn.query_drop(sql).await);
        check!(matches!(error, Error::Unsupported(_)), "{sql}: {error:?}");
        check!(conn.is_broken(), "{sql}");
    }
    Ok(())
}

#[compio::test]
async fn supported_session_variables_are_accepted() -> Result<(), Error> {
    let mut conn = Conn::new(get_opts()?).await?;
    for sql in [
        "SET NAMES utf8mb4",
        "SET NAMES utf8mb4 COLLATE utf8mb4_bin",
        "SET time_zone = '+09:00', sql_mode = 'ANSI_QUOTES'",
        "SET autocommit = 0",
    ] {
        conn.query_drop(sql).await?;
    }
    check_eq!(conn.exec_first("SELECT 1", ()).await?, Some((1_i64,)));
    Ok(())
}

#[compio::test]
async fn init_command_cannot_change_charset() -> Result<(), Error> {
    let mut opts = get_opts()?;
    opts.init_command = Some("SET NAMES latin1".to_string());
    let error = check_err!(Conn::new(opts).await);
    check!(matches!(error, Error::Unsupported(_)), "{error:?}");
    Ok(())
}

#[compio::test]
async fn reset_keeps_the_current_database() -> Result<(), Error> {
    let mut conn = Conn::new(get_opts()?).await?;
    conn.query_drop("USE information_schema").await?;
    conn.reset().await?;
    let row: Option<(String, String)> = conn
        .exec_first("SELECT DATABASE(), @@character_set_client", ())
        .await?;
    check_eq!(
        row,
        Some(("information_schema".to_string(), "utf8mb4".to_string()))
    );
    check!(conn.query_drop("SET NAMES latin1").await.is_err());
    Ok(())
}

#[compio::test]
async fn reset_keeps_the_connection_collation() -> Result<(), Error> {
    let mut conn = Conn::new(get_opts()?).await?;
    let sql = "SELECT @@collation_connection";
    let before: Option<(String,)> = conn.exec_first(sql, ()).await?;
    conn.reset().await?;
    let after: Option<(String,)> = conn.exec_first(sql, ()).await?;
    check!(before.is_some());
    check_eq!(before, after);
    Ok(())
}

#[compio::test]
async fn init_command_can_set_sql_mode() -> Result<(), Error> {
    let mut opts = get_opts()?;
    opts.init_command = Some("SET sql_mode = 'ANSI_QUOTES'".to_string());
    let mut conn = Conn::new(opts).await?;
    let row: Option<(String,)> = conn.exec_first("SELECT @@sql_mode", ()).await?;
    check_eq!(row, Some(("ANSI_QUOTES".to_string(),)));
    Ok(())
}

#[compio::test]
async fn status_flags_follow_the_server() -> Result<(), Error> {
    let mut conn = Conn::new(get_opts()?).await?;
    let autocommit = ServerStatusFlags::SERVER_STATUS_AUTOCOMMIT;
    let in_transaction = ServerStatusFlags::SERVER_STATUS_IN_TRANS;
    check_eq!(
        conn.status_flags() & (autocommit | in_transaction),
        autocommit
    );
    conn.query_drop("BEGIN").await?;
    check!(conn.status_flags().contains(in_transaction));
    conn.exec_drop("ROLLBACK", ()).await?;
    check!(!conn.status_flags().contains(in_transaction));
    conn.query_drop("SET autocommit = 0").await?;
    check!(!conn.status_flags().contains(autocommit));
    conn.ping().await?;
    check!(!conn.status_flags().contains(autocommit));
    Ok(())
}
