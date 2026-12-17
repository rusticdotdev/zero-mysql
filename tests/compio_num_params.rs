use std::env;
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

#[compio::test]
async fn exec_rejects_wrong_number_of_params() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    let mut stmt = conn
        .prepare("SELECT CAST(? AS SIGNED) + CAST(? AS SIGNED)")
        .await?;

    for params in [vec![], vec![1_i64], vec![1, 2, 3]] {
        let error = check_err!(conn.exec_drop(&mut stmt, params).await);
        check!(matches!(error, Error::InvalidUsage(_)), "{error:?}");
    }

    check!(!conn.is_broken());
    check_eq!(
        conn.exec_first(&mut stmt, (1_i64, 2_i64)).await?,
        Some((3_i64,))
    );
    Ok(())
}

#[compio::test]
async fn bulk_rejects_wrong_number_of_params() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    conn.query_drop("CREATE TEMPORARY TABLE num_params (a INT, b INT)")
        .await?;
    let mut stmt = conn.prepare("INSERT INTO num_params VALUES (?, ?)").await?;

    let error = check_err!(
        conn.exec_bulk_insert_or_update(
            &mut stmt,
            &[(1_i32,), (2,)][..],
            BulkFlags::SEND_TYPES_TO_SERVER,
            &mut DropHandler::default(),
        )
        .await
    );
    check!(matches!(error, Error::InvalidUsage(_)), "{error:?}");

    check!(!conn.is_broken());
    conn.exec_bulk_insert_or_update(
        &mut stmt,
        &[(1_i32, 2_i32), (3, 4)][..],
        BulkFlags::SEND_TYPES_TO_SERVER,
        &mut DropHandler::default(),
    )
    .await?;
    let mut select = conn
        .prepare("SELECT a, b FROM num_params ORDER BY a")
        .await?;
    let rows: Vec<(i32, i32)> = conn.exec_collect(&mut select, ()).await?;
    check_eq!(rows, vec![(1, 2), (3, 4)]);
    Ok(())
}
