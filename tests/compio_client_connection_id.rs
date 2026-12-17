use std::env;
use zero_mysql::Opts;
use zero_mysql::PreparedStatement;
use zero_mysql::compio::Conn;
use zero_mysql::error::Error;
use zero_mysql::protocol::command::bulk_exec::BulkFlags;
use zero_mysql::protocol::command::utility::DropHandler;

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/check_err.rs");

async fn get_conn() -> Result<Conn, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Conn::new(url.as_str()).await
}

async fn check_rejected(conn: &mut Conn, stmt: &mut PreparedStatement) -> Result<(), Error> {
    let error = check_err!(conn.exec_first::<(i64,), _>(&mut *stmt, (1_i64,)).await);
    check!(matches!(error, Error::InvalidUsage(_)), "{error:?}");

    for params in [&[(1_i64,)][..], &[]] {
        let bulk_error = check_err!(
            conn.exec_bulk_insert_or_update(
                &mut *stmt,
                params,
                BulkFlags::SEND_TYPES_TO_SERVER,
                &mut DropHandler::default(),
            )
            .await
        );
        check!(
            matches!(bulk_error, Error::InvalidUsage(_)),
            "{bulk_error:?}"
        );
    }
    check!(!conn.is_broken());
    Ok(())
}

#[compio::test]
async fn statement_from_another_connection_is_rejected() -> Result<(), Error> {
    let mut conn_a = get_conn().await?;
    let mut conn_b = get_conn().await?;
    let mut stmt_a = conn_a.prepare("SELECT ? + 10").await?;
    let mut stmt_b = conn_b.prepare("SELECT ? + 20").await?;

    check_rejected(&mut conn_b, &mut stmt_a).await?;
    check_rejected(&mut conn_a, &mut stmt_b).await?;

    check_eq!(
        conn_a.exec_first(&mut stmt_a, (1_i64,)).await?,
        Some((11_i64,))
    );
    check_eq!(
        conn_b.exec_first(&mut stmt_b, (1_i64,)).await?,
        Some((21_i64,))
    );
    Ok(())
}

#[compio::test]
async fn statement_from_before_reset_is_rejected() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    let mut stmt = conn.prepare("SELECT ? + 10").await?;
    conn.reset(&Opts {
        db: Some("test".to_string()),
        ..Opts::default()
    })
    .await?;

    check_rejected(&mut conn, &mut stmt).await?;

    let mut new_stmt = conn.prepare("SELECT ? + 20").await?;
    check_eq!(
        conn.exec_first(&mut new_stmt, (1_i64,)).await?,
        Some((21_i64,))
    );
    Ok(())
}
