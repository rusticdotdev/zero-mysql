use std::env;
use zero_mysql::compio::Conn;
use zero_mysql::error::Error;
use zero_mysql::protocol::BinaryRowPayload;
use zero_mysql::protocol::command::ColumnDefinition;
use zero_mysql::protocol::command::bulk_exec::BulkFlags;
use zero_mysql::protocol::response::{OkPayload, OkPayloadBytes};
use zero_mysql::protocol::r#trait::BinaryResultSetHandler;

include!("common/check_eq.rs");
include!("common/affected_rows_recorder.rs");

async fn get_conn() -> Result<Conn, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Conn::new(url.as_str()).await
}

#[compio::test]
async fn bulk_insert_passes_results_to_the_handler() -> Result<(), Error> {
    let mut conn = get_conn().await?;
    conn.query_drop("CREATE TEMPORARY TABLE bulk_handler (v INT)")
        .await?;
    let mut insert = conn
        .prepare("INSERT INTO bulk_handler (v) VALUES (?)")
        .await?;

    let mut recorder = AffectedRowsRecorder::default();
    conn.exec_bulk_insert_or_update(
        &mut insert,
        &[(10_i32,), (20,)][..],
        BulkFlags::SEND_TYPES_TO_SERVER,
        &mut recorder,
    )
    .await?;
    check_eq!(recorder.affected_rows.iter().sum::<u64>(), 2);
    Ok(())
}
