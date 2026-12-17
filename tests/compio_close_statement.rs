use std::env;
use zero_mysql::compio::Conn;
use zero_mysql::error::Error;

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/check_err.rs");

async fn get_conn() -> Result<Conn, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Conn::new(url.as_str()).await
}

async fn count_closed_statements(conn: &mut Conn) -> Result<String, Error> {
    let mut stmt = conn
        .prepare("SHOW SESSION STATUS LIKE 'Com_stmt_close'")
        .await?;
    let row: Option<(String, String)> = conn.exec_first(&mut stmt, ()).await?;
    Ok(row.map(|(_, count)| count).unwrap_or_default())
}

#[compio::test]
async fn close_statement_closes_it_on_the_server() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    let mut stmt = conn.prepare("SELECT ? + 10").await?;
    let mut other_stmt = conn.prepare("SELECT ? + 20").await?;
    check_eq!(conn.exec_first(&mut stmt, (1_i64,)).await?, Some((11_i64,)));
    check_eq!(count_closed_statements(&mut conn).await?, "0");

    conn.close_statement(stmt).await?;

    check_eq!(count_closed_statements(&mut conn).await?, "1");
    check_eq!(
        conn.exec_first(&mut other_stmt, (1_i64,)).await?,
        Some((21_i64,))
    );
    Ok(())
}

#[compio::test]
async fn close_statement_rejects_statement_from_another_connection() -> Result<(), Error> {
    let mut conn_a = get_conn().await?;
    let mut conn_b = get_conn().await?;
    let stmt_a = conn_a.prepare("SELECT ? + 10").await?;
    let mut stmt_b = conn_b.prepare("SELECT ? + 20").await?;

    let error = check_err!(conn_b.close_statement(stmt_a).await);
    check!(matches!(error, Error::InvalidUsage(_)), "{error:?}");
    check!(!conn_b.is_broken());
    check_eq!(
        conn_b.exec_first(&mut stmt_b, (1_i64,)).await?,
        Some((21_i64,))
    );
    Ok(())
}
