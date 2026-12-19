use std::env;
use zero_mysql::Opts;
use zero_mysql::error::Error;
use zero_mysql::handler::DropHandler;
use zero_mysql::protocol::command::bulk_exec::BulkFlags;
use zero_mysql::tokio::Conn;

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/check_err.rs");

async fn get_conn(stmt_cache_size: usize) -> Result<Conn, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    let mut opts = Opts::try_from(url.as_str())?;
    opts.stmt_cache_size = stmt_cache_size;
    Conn::new(opts).await
}

#[derive(Debug, PartialEq)]
struct StatementCounts {
    prepared: u64,
    closed: u64,
}

async fn count_statements(conn: &mut Conn) -> Result<StatementCounts, Error> {
    let mut counts = [0; 2];
    for (total, name) in counts
        .iter_mut()
        .zip(["Com_stmt_prepare", "Com_stmt_close"])
    {
        let mut stmt = conn
            .prepare(&format!("SHOW SESSION STATUS LIKE '{name}'"))
            .await?;
        let row: Option<(String, String)> = conn.exec_first(&mut stmt, ()).await?;
        *total = row
            .and_then(|(_, count)| count.parse().ok())
            .unwrap_or_default();
    }
    Ok(StatementCounts {
        prepared: counts[0],
        closed: counts[1],
    })
}

#[tokio::test]
async fn exec_methods_accept_sql_and_prepared_statement() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    let sql = String::from("SELECT ? + 10");
    let mut stmt = conn.prepare(&sql).await?;

    check_eq!(conn.exec_first(&mut stmt, (1_i64,)).await?, Some((11_i64,)));
    check_eq!(
        conn.exec_first("SELECT ? + 10", (2_i64,)).await?,
        Some((12_i64,))
    );
    check_eq!(conn.exec_first(&sql, (3_i64,)).await?, Some((13_i64,)));
    let collected: Vec<(i64,)> = conn.exec_collect(sql.as_str(), (4_i64,)).await?;
    check_eq!(collected, vec![(14_i64,)]);
    conn.exec_drop(sql.clone(), (5_i64,)).await?;
    let mut rows = Vec::new();
    conn.exec_foreach(sql, (6_i64,), |row: (i64,)| {
        rows.push(row);
        Ok(())
    })
    .await?;
    check_eq!(rows, vec![(16_i64,)]);
    Ok(())
}

#[tokio::test]
async fn sql_is_prepared_once() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    let before = count_statements(&mut conn).await?;
    for i in 0..5_i64 {
        check_eq!(
            conn.exec_first("SELECT ? + 10", (i,)).await?,
            Some((i + 10,))
        );
    }
    let after = count_statements(&mut conn).await?;
    // count_statements itself prepares 2 statements
    check_eq!(after.prepared - before.prepared, 2 + 1);
    check_eq!(after.closed, before.closed);
    Ok(())
}

#[tokio::test]
async fn evicted_statements_are_closed() -> Result<(), Error> {
    for stmt_cache_size in [0, 1, 3] {
        let mut conn = get_conn(stmt_cache_size).await?;
        let before = count_statements(&mut conn).await?;
        for i in 0..20_i64 {
            let sql = format!("SELECT ? + {i}");
            check_eq!(conn.exec_first(sql, (1_i64,)).await?, Some((i + 1,)));
        }
        let after = count_statements(&mut conn).await?;
        let open = (after.prepared - before.prepared - 2) - (after.closed - before.closed);
        check_eq!(open, stmt_cache_size as u64);
    }
    Ok(())
}

#[tokio::test]
async fn cached_sql_follows_the_current_database() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    let sql = "SELECT DATABASE()";
    for (use_db, db) in [
        ("USE test", "test"),
        (
            "/* comment */ use `information_schema` -- comment",
            "information_schema",
        ),
        ("SELECT 1; USE test; SELECT 2", "test"),
        ("USE information_schema", "information_schema"),
    ] {
        conn.query_drop(use_db).await?;
        check_eq!(conn.exec_first(sql, ()).await?, Some((db.to_string(),)));
    }
    if conn.is_mariadb() {
        conn.exec_drop("USE test", ()).await?;
        check_eq!(conn.exec_first(sql, ()).await?, Some(("test".to_string(),)));
    }
    Ok(())
}

#[tokio::test]
async fn statements_stay_cached_per_database() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    let before = count_statements(&mut conn).await?;
    for _ in 0..3 {
        for db in ["test", "information_schema"] {
            conn.query_drop(&format!("USE {db}")).await?;
            check_eq!(
                conn.exec_first("SELECT DATABASE()", ()).await?,
                Some((db.to_string(),))
            );
        }
    }
    let after = count_statements(&mut conn).await?;
    check_eq!(after.prepared - before.prepared, 2 + 2);
    check_eq!(after.closed, before.closed);
    Ok(())
}

#[tokio::test]
async fn cached_sql_follows_the_current_sql_mode() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    let sql = "SELECT CAST(1 || 0 AS CHAR)";
    for (sql_mode, result) in [("", "1"), ("PIPES_AS_CONCAT", "10"), ("", "1")] {
        conn.query_drop(&format!("SET sql_mode = '{sql_mode}'"))
            .await?;
        check_eq!(conn.exec_first(sql, ()).await?, Some((result.to_string(),)));
    }
    Ok(())
}

#[tokio::test]
async fn sql_mode_change_closes_cached_statements() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    conn.exec_drop("SELECT 1", ()).await?;
    conn.exec_drop("SELECT 2", ()).await?;
    let before = count_statements(&mut conn).await?;
    conn.query_drop("SET sql_mode = ''").await?;
    conn.exec_drop("SELECT 1", ()).await?;
    let after = count_statements(&mut conn).await?;
    check_eq!(after.prepared - before.prepared, 1 + 2);
    check_eq!(after.closed - before.closed, 2);
    Ok(())
}

#[tokio::test]
async fn cache_is_cleared_by_reset() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    check_eq!(
        conn.exec_first("SELECT ? + 10", (1_i64,)).await?,
        Some((11_i64,))
    );
    conn.reset().await?;
    check_eq!(
        conn.exec_first("SELECT ? + 20", (1_i64,)).await?,
        Some((21_i64,))
    );
    check_eq!(
        conn.exec_first("SELECT ? + 10", (1_i64,)).await?,
        Some((11_i64,))
    );
    Ok(())
}

#[tokio::test]
async fn failed_execution_keeps_the_statement_cached() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    let before = count_statements(&mut conn).await?;
    let error = check_err!(conn.exec_drop("SELECT ? + 10", ()).await);
    check!(matches!(error, Error::InvalidUsage(_)), "{error:?}");
    check_eq!(
        conn.exec_first("SELECT ? + 10", (1_i64,)).await?,
        Some((11_i64,))
    );
    check_eq!(
        count_statements(&mut conn).await?.prepared - before.prepared,
        2 + 1
    );
    Ok(())
}

#[tokio::test]
async fn bulk_execution_prepares_sql_once() -> Result<(), Error> {
    let mut conn = get_conn(100).await?;
    conn.query_drop("CREATE TEMPORARY TABLE tokio_statement_cache (a INT, b INT)")
        .await?;
    let before = count_statements(&mut conn).await?;
    for rows in [[(1_i32, 2_i32), (3, 4)], [(5, 6), (7, 8)]] {
        conn.exec_bulk_insert_or_update(
            "INSERT INTO tokio_statement_cache VALUES (?, ?)",
            rows.as_slice(),
            BulkFlags::SEND_TYPES_TO_SERVER,
            &mut DropHandler::default(),
        )
        .await?;
    }
    check_eq!(
        count_statements(&mut conn).await?.prepared - before.prepared,
        2 + 1
    );
    let rows: Vec<(i32, i32)> = conn
        .exec_collect("SELECT a, b FROM tokio_statement_cache ORDER BY a", ())
        .await?;
    check_eq!(rows, vec![(1, 2), (3, 4), (5, 6), (7, 8)]);
    Ok(())
}

#[tokio::test]
async fn exec_futures_are_send() -> Result<(), Box<dyn std::error::Error>> {
    let mut conn = get_conn(100).await?;
    let task = tokio::spawn(async move {
        let mut stmt = conn.prepare("SELECT ? + 10").await?;
        let from_stmt: Option<(i64,)> = conn.exec_first(&mut stmt, (1_i64,)).await?;
        let from_sql: Option<(i64,)> = conn.exec_first("SELECT ? + 10", (1_i64,)).await?;
        conn.query_drop("CREATE TEMPORARY TABLE tokio_exec_futures (a INT)")
            .await?;
        conn.exec_bulk_insert_or_update(
            "INSERT INTO tokio_exec_futures VALUES (?)",
            [(1_i32,)].as_slice(),
            BulkFlags::SEND_TYPES_TO_SERVER,
            &mut DropHandler::default(),
        )
        .await?;
        Ok::<_, Error>((from_stmt, from_sql))
    });
    check_eq!(task.await??, (Some((11,)), Some((11,))));
    Ok(())
}
