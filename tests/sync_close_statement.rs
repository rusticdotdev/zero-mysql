use std::env;
use zero_mysql::error::Error;
use zero_mysql::sync::Conn;

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/check_err.rs");

fn get_conn() -> Result<Conn, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Conn::new(url.as_str())
}

fn count_closed_statements(conn: &mut Conn) -> Result<String, Error> {
    let mut stmt = conn.prepare("SHOW SESSION STATUS LIKE 'Com_stmt_close'")?;
    let row: Option<(String, String)> = conn.exec_first(&mut stmt, ())?;
    Ok(row.map(|(_, count)| count).unwrap_or_default())
}

#[test]
fn close_statement_closes_it_on_the_server() -> Result<(), Error> {
    let mut conn = get_conn()?;
    let mut stmt = conn.prepare("SELECT ? + 10")?;
    let mut other_stmt = conn.prepare("SELECT ? + 20")?;
    check_eq!(conn.exec_first(&mut stmt, (1_i64,))?, Some((11_i64,)));
    check_eq!(count_closed_statements(&mut conn)?, "0");

    conn.close_statement(stmt)?;

    check_eq!(count_closed_statements(&mut conn)?, "1");
    check_eq!(conn.exec_first(&mut other_stmt, (1_i64,))?, Some((21_i64,)));
    Ok(())
}

#[test]
fn close_statement_rejects_statement_from_another_connection() -> Result<(), Error> {
    let mut conn_a = get_conn()?;
    let mut conn_b = get_conn()?;
    let stmt_a = conn_a.prepare("SELECT ? + 10")?;
    let mut stmt_b = conn_b.prepare("SELECT ? + 20")?;

    let error = check_err!(conn_b.close_statement(stmt_a));
    check!(matches!(error, Error::InvalidUsage(_)), "{error:?}");
    check!(!conn_b.is_broken());
    check_eq!(conn_b.exec_first(&mut stmt_b, (1_i64,))?, Some((21_i64,)));
    Ok(())
}
