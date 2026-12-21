//! Tests for diesel MySQL backend

#![cfg(feature = "diesel")]

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{Integer, Text};
use std::env;

include!("common/check.rs");
include!("common/check_eq.rs");

fn establish_connection() -> Result<zero_mysql::diesel::Connection, Box<dyn std::error::Error>> {
    let url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Ok(<zero_mysql::diesel::Connection as diesel::Connection>::establish(&url)?)
}

#[test]
fn simple_query() -> Result<(), Box<dyn std::error::Error>> {
    let mut conn = establish_connection()?;
    conn.batch_execute("DROP TABLE IF EXISTS diesel_test_simple")?;
    conn.batch_execute(
        "CREATE TABLE diesel_test_simple (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(255))",
    )?;

    conn.batch_execute("INSERT INTO diesel_test_simple (name) VALUES ('Alice'), ('Bob')")?;

    #[derive(QueryableByName, Debug, PartialEq)]
    struct Row {
        #[diesel(sql_type = Integer)]
        id: i32,
        #[diesel(sql_type = Text)]
        name: String,
    }

    let results: Vec<Row> =
        sql_query("SELECT id, name FROM diesel_test_simple ORDER BY id").load(&mut conn)?;

    check_eq!(results.len(), 2);
    check_eq!(results[0].name, "Alice");
    check_eq!(results[1].name, "Bob");

    conn.batch_execute("DROP TABLE diesel_test_simple")?;

    Ok(())
}

#[test]
fn execute_returning_count() -> Result<(), Box<dyn std::error::Error>> {
    let mut conn = establish_connection()?;
    conn.batch_execute("DROP TABLE IF EXISTS diesel_test_count")?;
    conn.batch_execute(
        "CREATE TABLE diesel_test_count (id INT AUTO_INCREMENT PRIMARY KEY, value INT)",
    )?;

    conn.batch_execute("INSERT INTO diesel_test_count (value) VALUES (1), (2), (3)")?;

    #[derive(QueryableByName, Debug)]
    struct CountRow {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        cnt: i64,
    }

    let results: Vec<CountRow> =
        sql_query("SELECT COUNT(*) as cnt FROM diesel_test_count").load(&mut conn)?;
    check_eq!(results[0].cnt, 3);

    conn.batch_execute("DROP TABLE diesel_test_count")?;

    Ok(())
}

#[test]
fn transaction() -> Result<(), Box<dyn std::error::Error>> {
    let mut conn = establish_connection()?;
    conn.batch_execute("DROP TABLE IF EXISTS diesel_test_tx")?;
    conn.batch_execute(
        "CREATE TABLE diesel_test_tx (id INT AUTO_INCREMENT PRIMARY KEY, value INT)",
    )?;

    // Successful transaction
    conn.transaction(|conn| {
        conn.batch_execute("INSERT INTO diesel_test_tx (value) VALUES (42)")?;
        Ok::<_, diesel::result::Error>(())
    })?;

    #[derive(QueryableByName, Debug)]
    struct CountRow {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        cnt: i64,
    }

    let results: Vec<CountRow> =
        sql_query("SELECT COUNT(*) as cnt FROM diesel_test_tx").load(&mut conn)?;
    check_eq!(results[0].cnt, 1);

    // Failed transaction (should rollback)
    let result = conn.transaction(|conn| {
        conn.batch_execute("INSERT INTO diesel_test_tx (value) VALUES (99)")?;
        Err::<(), _>(diesel::result::Error::RollbackTransaction)
    });
    check!(result.is_err());

    let results2: Vec<CountRow> =
        sql_query("SELECT COUNT(*) as cnt FROM diesel_test_tx").load(&mut conn)?;
    check_eq!(results2[0].cnt, 1);

    conn.batch_execute("DROP TABLE diesel_test_tx")?;

    Ok(())
}

#[test]
fn load_does_not_accumulate_statements() -> Result<(), Box<dyn std::error::Error>> {
    #[derive(QueryableByName)]
    struct Status {
        #[diesel(sql_type = Text, column_name = "Value")]
        value: String,
    }

    fn count(conn: &mut zero_mysql::diesel::Connection, name: &str) -> QueryResult<i64> {
        let rows: Vec<Status> =
            sql_query(format!("SHOW SESSION STATUS LIKE '{name}'")).load(conn)?;
        Ok(rows
            .first()
            .and_then(|row| row.value.parse().ok())
            .unwrap_or_default())
    }

    #[derive(QueryableByName)]
    struct One {
        #[diesel(sql_type = Integer)]
        one: i32,
    }

    let mut conn = establish_connection()?;
    for _ in 0..500 {
        let rows: Vec<One> = sql_query("SELECT CAST(1 AS SIGNED) AS one").load(&mut conn)?;
        check_eq!(rows.len(), 1);
        check_eq!(rows[0].one, 1);
    }
    check_eq!(count(&mut conn, "Com_stmt_prepare")?, 2);
    Ok(())
}

diesel::table! {
    diesel_test_binds (id) {
        id -> Integer,
        name -> Text,
        score -> Nullable<BigInt>,
    }
}

#[test]
fn binds() -> Result<(), Box<dyn std::error::Error>> {
    use diesel_test_binds::dsl::{diesel_test_binds as table, id, name, score};

    let mut conn = establish_connection()?;
    conn.batch_execute("DROP TABLE IF EXISTS diesel_test_binds")?;
    conn.batch_execute(
        "CREATE TABLE diesel_test_binds (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(255) NOT NULL, score BIGINT)",
    )?;

    let inserted = diesel::insert_into(table)
        .values(vec![
            (name.eq("Alice"), score.eq(Some(10_i64))),
            (name.eq("Bob"), score.eq(None::<i64>)),
        ])
        .execute(&mut conn)?;
    check_eq!(inserted, 2);

    let rows: Vec<(i32, String, Option<i64>)> = table.filter(name.eq("Bob")).load(&mut conn)?;
    check_eq!(rows, vec![(2, "Bob".to_string(), None)]);

    let updated = diesel::update(table.filter(id.eq(1)))
        .set(score.eq(Some(20_i64)))
        .execute(&mut conn)?;
    check_eq!(updated, 1);

    let scores: Vec<Option<i64>> = table
        .filter(score.gt(15_i64))
        .select(score)
        .load(&mut conn)?;
    check_eq!(scores, vec![Some(20)]);

    let deleted = diesel::delete(table.filter(id.eq(2))).execute(&mut conn)?;
    check_eq!(deleted, 1);

    let remaining: i64 = table.count().get_result(&mut conn)?;
    check_eq!(remaining, 1);

    conn.batch_execute("DROP TABLE diesel_test_binds")?;

    Ok(())
}

#[test]
fn bind_types() -> Result<(), Box<dyn std::error::Error>> {
    use diesel::mysql::data_types::{MysqlTime, MysqlTimestampType};
    use diesel::sql_types::{
        BigInt, Binary, Bool, Date, Datetime, Double, Float, Nullable, SmallInt, Time, Timestamp,
        TinyInt, Unsigned,
    };

    #[derive(QueryableByName)]
    struct Line {
        #[diesel(sql_type = Text)]
        line: String,
    }

    let mut conn = establish_connection()?;
    conn.batch_execute("DROP TABLE IF EXISTS diesel_test_bind_types")?;
    conn.batch_execute(
        "CREATE TABLE diesel_test_bind_types (
            tiny TINYINT, small SMALLINT, medium INT, big BIGINT, unsigned_big BIGINT UNSIGNED,
            flag BOOL, single FLOAT, wide DOUBLE, label VARCHAR(255), payload BLOB,
            day DATE, elapsed TIME(6), moment DATETIME(6), stamp TIMESTAMP(6) NULL, missing INT
        )",
    )?;

    let inserted = sql_query(
        "INSERT INTO diesel_test_bind_types VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind::<TinyInt, _>(-8_i8)
    .bind::<SmallInt, _>(-16_i16)
    .bind::<Integer, _>(-32_i32)
    .bind::<BigInt, _>(i64::MIN)
    .bind::<Unsigned<BigInt>, _>(u64::MAX)
    .bind::<Bool, _>(true)
    .bind::<Float, _>(1.5_f32)
    .bind::<Double, _>(-2.25_f64)
    .bind::<Text, _>("\u{d55c}\u{ae00} text")
    .bind::<Binary, _>(vec![0_u8, 255, 1])
    .bind::<Date, _>(MysqlTime::new(
        2026,
        12,
        22,
        0,
        0,
        0,
        0,
        false,
        MysqlTimestampType::MYSQL_TIMESTAMP_DATE,
        0,
    ))
    .bind::<Time, _>(MysqlTime::new(
        0,
        0,
        0,
        30,
        1,
        2,
        500_000,
        true,
        MysqlTimestampType::MYSQL_TIMESTAMP_TIME,
        0,
    ))
    .bind::<Datetime, _>(MysqlTime::new(
        2026,
        12,
        22,
        13,
        14,
        15,
        123_456,
        false,
        MysqlTimestampType::MYSQL_TIMESTAMP_DATETIME,
        0,
    ))
    .bind::<Timestamp, _>(MysqlTime::new(
        2026,
        12,
        22,
        13,
        14,
        15,
        0,
        false,
        MysqlTimestampType::MYSQL_TIMESTAMP_DATETIME,
        0,
    ))
    .bind::<Nullable<Integer>, _>(None::<i32>)
    .execute(&mut conn)?;
    check_eq!(inserted, 1);

    let lines: Vec<Line> = sql_query(
        "SELECT CONCAT_WS('|', tiny, small, medium, big, unsigned_big, flag, single, wide, label,
            HEX(payload), day, elapsed, moment, stamp, IFNULL(missing, 'NULL')) AS line
        FROM diesel_test_bind_types WHERE label = ?",
    )
    .bind::<Text, _>("\u{d55c}\u{ae00} text")
    .load(&mut conn)?;
    check_eq!(lines.len(), 1);
    check_eq!(
        lines[0].line,
        "-8|-16|-32|-9223372036854775808|18446744073709551615|1|1.5|-2.25|\u{d55c}\u{ae00} text|00FF01|\
         2026-12-22|-30:01:02.500000|2026-12-22 13:14:15.123456|2026-12-22 13:14:15.000000|NULL"
    );

    conn.batch_execute("DROP TABLE diesel_test_bind_types")?;

    Ok(())
}
