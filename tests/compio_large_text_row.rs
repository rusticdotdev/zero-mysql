use std::env;
use zero_mysql::compio::Conn;
use zero_mysql::error::Error;
use zero_mysql::protocol::TextRowPayload;
use zero_mysql::protocol::command::ColumnDefinition;
use zero_mysql::protocol::response::OkPayloadBytes;
use zero_mysql::protocol::r#trait::TextResultSetHandler;

include!("common/check.rs");
include!("common/check_eq.rs");

#[derive(Default)]
struct RowPayloadLengths(Vec<usize>);

impl TextResultSetHandler for RowPayloadLengths {
    fn no_result_set(&mut self, _: OkPayloadBytes) -> Result<(), Error> {
        Ok(())
    }
    fn resultset_start(&mut self, _: &[ColumnDefinition<'_>]) -> Result<(), Error> {
        Ok(())
    }
    fn row(&mut self, _: &[ColumnDefinition<'_>], row: TextRowPayload<'_>) -> Result<(), Error> {
        self.0.push(row.0.len());
        Ok(())
    }
    fn resultset_end(&mut self, _: OkPayloadBytes) -> Result<(), Error> {
        Ok(())
    }
}

async fn get_conn() -> Result<Conn, Error> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Conn::new(url.as_str()).await
}

async fn check_row_payload_lengths(
    first_column_length: usize,
    expected: usize,
) -> Result<(), Error> {
    let mut conn = get_conn().await?;

    let mut large = RowPayloadLengths::default();
    let sql = format!("SELECT REPEAT('a', {first_column_length}) UNION ALL SELECT 'second'");
    conn.query(&sql, &mut large).await?;
    check_eq!(large.0, vec![expected, 1 + "second".len()]);

    let mut next = RowPayloadLengths::default();
    conn.query("SELECT 'next'", &mut next).await?;
    check_eq!(next.0, vec![1 + "next".len()]);
    check!(!conn.is_broken());
    Ok(())
}

#[compio::test]
async fn query_reads_row_with_0xfd_length_prefix() -> Result<(), Error> {
    let length = (1 << 24) - 1;
    check_row_payload_lengths(length, 4 + length).await
}

#[compio::test]
async fn query_reads_row_with_0xfe_length_prefix() -> Result<(), Error> {
    let length = 1 << 24;
    check_row_payload_lengths(length, 9 + length).await
}
