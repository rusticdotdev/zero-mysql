use std::env;
use zero_mysql::Opts;
use zero_mysql::compio::Conn;
use zero_mysql::error::Error;

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/check_err.rs");

const FIVE_ROWS: &str = "WITH RECURSIVE numbers(n) AS \
    (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 5) SELECT n FROM numbers";
const FAILS_ON_THIRD_ROW: &str = "WITH RECURSIVE numbers(n) AS \
    (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 5) \
    SELECT EXP(IF(n = 3, 710, 1)) FROM numbers";

async fn get_conn() -> Result<Conn, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Conn::new(url.as_str()).await
}

async fn check_usable(conn: &mut Conn) -> Result<(), Error> {
    check!(!conn.is_broken());
    let mut stmt = conn.prepare("SELECT 42").await?;
    let rows: Vec<(i64,)> = conn.exec_collect(&mut stmt, ()).await?;
    check_eq!(rows, vec![(42,)]);
    Ok(())
}

#[compio::test]
async fn decode_error_keeps_connection_usable() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    let mut stmt = conn.prepare(FIVE_ROWS).await?;

    let error = check_err!(conn.exec_collect::<(String,), _>(&mut stmt, ()).await);

    check!(matches!(error, Error::Decode(_)), "{error:?}");
    check_usable(&mut conn).await
}

#[compio::test]
async fn exec_first_decode_error_keeps_connection_usable() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    let mut stmt = conn.prepare(FIVE_ROWS).await?;

    let error = check_err!(conn.exec_first::<(String,), _>(&mut stmt, ()).await);

    check!(matches!(error, Error::Decode(_)), "{error:?}");
    check_usable(&mut conn).await
}

#[compio::test]
async fn closure_error_stops_calling_and_keeps_connection_usable() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    let mut stmt = conn.prepare(FIVE_ROWS).await?;
    let mut calls = 0;

    let error = check_err!(
        conn.exec_foreach(&mut stmt, (), |_row: (i64,)| {
            calls += 1;
            Err(Error::Network(std::io::Error::other("closure")))
        })
        .await
    );

    check!(
        matches!(&error, Error::Network(error) if error.to_string() == "closure"),
        "{error:?}"
    );
    check_eq!(calls, 1);
    check_usable(&mut conn).await
}

#[compio::test]
async fn server_error_keeps_connection_usable() -> Result<(), Error> {
    let mut conn = get_conn().await?;

    let query = check_err!(conn.query_drop("SIGNAL SQLSTATE '45000'").await);
    check!(matches!(query, Error::Server(_)), "{query:?}");
    check_usable(&mut conn).await?;

    let prepare = check_err!(
        conn.prepare("SELECT * FROM table_that_does_not_exist")
            .await
    );
    check!(matches!(prepare, Error::Server(_)), "{prepare:?}");
    check_usable(&mut conn).await
}

#[compio::test]
async fn server_error_between_rows_keeps_connection_usable() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    let mut stmt = conn.prepare(FAILS_ON_THIRD_ROW).await?;

    let error = check_err!(conn.exec_drop(&mut stmt, ()).await);

    check!(
        matches!(&error, Error::Server(server) if server.error_code == 1690),
        "{error:?}"
    );
    check_usable(&mut conn).await
}

#[compio::test]
async fn killed_connection_returns_connection_broken() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    let mut killer = get_conn().await?;
    let mut stmt = conn.prepare("SELECT 1").await?;
    killer
        .query_drop(&format!("KILL {}", conn.connection_id()))
        .await?;

    let error = check_err!(conn.query_drop("DO SLEEP(1)").await);

    check!(error.is_connection_broken(), "{error:?}");
    check!(conn.is_broken());
    let broken = [
        conn.query_drop("SELECT 1").await,
        conn.exec_drop(&mut stmt, ()).await,
        conn.prepare("SELECT 1").await.map(drop),
        conn.ping().await,
        conn.reset(&Opts {
            db: Some("test".to_string()),
            ..Opts::default()
        })
        .await,
    ];
    for result in broken {
        check!(matches!(result, Err(Error::ConnectionBroken)), "{result:?}");
    }
    Ok(())
}

#[compio::test]
async fn idle_timeout_marks_connection_broken() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    conn.query_drop("SET SESSION wait_timeout = 1").await?;
    std::thread::sleep(std::time::Duration::from_secs(3));

    let error = check_err!(conn.query_drop("DO 1").await);

    check!(error.is_connection_broken(), "{error:?}");
    check!(conn.is_broken());
    Ok(())
}

#[compio::test]
async fn idle_timeout_is_returned_by_ping() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    conn.query_drop("SET SESSION wait_timeout = 1").await?;
    std::thread::sleep(std::time::Duration::from_secs(3));

    let error = check_err!(conn.ping().await);

    check!(error.is_connection_broken(), "{error:?}");
    check!(conn.is_broken());
    Ok(())
}

#[compio::test]
async fn idle_timeout_is_returned_by_reset() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    conn.query_drop("SET SESSION wait_timeout = 1").await?;
    std::thread::sleep(std::time::Duration::from_secs(3));

    let error = check_err!(
        conn.reset(&Opts {
            db: Some("test".to_string()),
            ..Opts::default()
        })
        .await
    );

    check!(error.is_connection_broken(), "{error:?}");
    check!(conn.is_broken());
    Ok(())
}
