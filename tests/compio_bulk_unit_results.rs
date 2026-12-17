use std::env;
use zero_mysql::compio::Conn;
use zero_mysql::error::Error;
use zero_mysql::protocol::BinaryRowPayload;
use zero_mysql::protocol::command::ColumnDefinition;
use zero_mysql::protocol::command::bulk_exec::BulkFlags;
use zero_mysql::protocol::response::OkPayloadBytes;
use zero_mysql::protocol::r#trait::BinaryResultSetHandler;

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/result_set_recorder.rs");

async fn get_conn() -> Result<Conn, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Conn::new(url.as_str()).await
}

#[compio::test]
async fn bulk_returning_with_unit_results_reads_both_result_sets() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    if !supports_unit_results(conn.is_mariadb(), conn.server_version()) {
        return Ok(());
    }
    conn.query_drop(
        "CREATE TEMPORARY TABLE unit_results (id INT AUTO_INCREMENT PRIMARY KEY, v INT)",
    )
    .await?;
    let mut insert = conn
        .prepare("INSERT INTO unit_results (v) VALUES (?) RETURNING v")
        .await?;
    let mut select = conn.prepare("SELECT 'fresh'").await?;

    for _ in 0..2 {
        let mut recorder = ResultSetRecorder::default();
        conn.exec_bulk_insert_or_update(
            &mut insert,
            &[(10_i32,), (20,)][..],
            BulkFlags::SEND_TYPES_TO_SERVER | BulkFlags::SEND_UNIT_RESULTS,
            &mut recorder,
        )
        .await?;
        check_eq!(
            recorder.result_sets,
            vec![
                (vec!["v".to_string()], 2),
                (vec!["id".to_string(), "affected_rows".to_string()], 2),
            ]
        );

        let row: Option<(String,)> = conn.exec_first(&mut select, ()).await?;
        check_eq!(row, Some(("fresh".to_string(),)));
    }
    check!(!conn.is_broken());
    Ok(())
}
