//! Tests for the compio connection pool

#![cfg(feature = "compio")]

use std::cell::Cell;
use std::rc::Rc;

use zero_mysql::Opts;
use zero_mysql::compio::Pool;
use zero_mysql::constant::CapabilityFlags;

include!("common/check.rs");
include!("common/check_eq.rs");

fn test_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string())
}

#[compio::test]
async fn pool_max_concurrency() -> Result<(), Box<dyn std::error::Error>> {
    let mut opts = Opts::try_from(test_url().as_str())?;
    opts.pool_max_concurrency = Some(1);
    let pool = Pool::new(opts)?;

    let mut first = pool.get().await?;
    let acquired = Rc::new(Cell::new(false));
    let waiter = compio::runtime::spawn({
        let pool = Rc::clone(&pool);
        let acquired = Rc::clone(&acquired);
        async move {
            let conn = pool.get().await;
            acquired.set(true);
            conn.map(drop)
        }
    });

    // Give the waiter a chance to run while `first` is checked out.
    first.query_drop("DO SLEEP(0.1)").await?;
    check!(!acquired.get(), "second get() must wait for the permit");

    drop(first);
    waiter.await.map_err(|err| err.to_string())??;
    check!(acquired.get());
    Ok(())
}

#[compio::test]
async fn pool_no_reset_conn() -> Result<(), Box<dyn std::error::Error>> {
    let mut opts = Opts::try_from(test_url().as_str())?;
    opts.pool_reset_conn = false;
    let pool = Pool::new(opts)?;

    let mut first = pool.get().await?;
    let first_id = first.connection_id();
    first.query_drop("SET @pool_test = 'kept'").await?;
    drop(first);

    let mut second = pool.get().await?;
    check_eq!(second.connection_id(), first_id);
    let mut stmt = second.prepare("SELECT @pool_test").await?;
    let row: Option<(Option<String>,)> = second.exec_first(&mut stmt, ()).await?;
    check_eq!(row, Some((Some("kept".to_string()),)));
    Ok(())
}

#[test]
fn pool_drop_outside_runtime() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = compio::runtime::Runtime::new()?;
    let pool = Pool::new(Opts::try_from(test_url().as_str())?)?;
    let conn = runtime.block_on(pool.get())?;
    // Must not panic even though no runtime is current here.
    drop(conn);
    Ok(())
}

#[test]
fn pool_rejects_zero_max_concurrency() {
    let opts = Opts {
        pool_max_concurrency: Some(0),
        ..Opts::default()
    };
    assert!(matches!(
        Pool::new(opts),
        Err(zero_mysql::error::Error::InvalidOpts(_))
    ));
}

#[compio::test]
async fn pool_zero_max_idle_conn_keeps_no_connection() -> Result<(), Box<dyn std::error::Error>> {
    for pool_reset_conn in [true, false] {
        let mut opts = Opts::try_from(test_url().as_str())?;
        opts.pool_max_idle_conn = 0;
        opts.pool_max_concurrency = Some(1);
        opts.pool_reset_conn = pool_reset_conn;
        let pool = Pool::new(opts)?;

        let first = pool.get().await?;
        let first_id = first.connection_id();
        drop(first);

        let second = pool.get().await?;
        check!(second.connection_id() != first_id);
    }
    Ok(())
}

#[compio::test]
async fn pool_reset_conn_restores_session() -> Result<(), Box<dyn std::error::Error>> {
    let mut opts = Opts::try_from(test_url().as_str())?;
    opts.pool_max_idle_conn = 1;
    opts.pool_max_concurrency = Some(1);
    opts.pool_reset_conn = true;
    opts.db = Some("test".to_string());
    opts.capabilities = CapabilityFlags::CLIENT_IGNORE_SPACE;
    opts.init_command = Some("SET @init_test = 'init'".to_string());
    let pool = Pool::new(opts)?;

    let mut first = pool.get().await?;
    let first_id = first.connection_id();
    first
        .query_drop("SET sql_mode = '', @init_test = 'changed'; USE information_schema")
        .await?;
    drop(first);

    let mut second = pool.get().await?;
    check_eq!(second.connection_id(), first_id);
    let mut stmt = second
        .prepare(
            "SELECT COUNT (*), DATABASE(), @init_test, @@character_set_client, @@character_set_connection, @@character_set_results",
        ).await?;
    let row: Option<(i64, String, String, String, String, String)> =
        second.exec_first(&mut stmt, ()).await?;
    check_eq!(
        row,
        Some((
            1,
            "test".to_string(),
            "init".to_string(),
            "utf8mb4".to_string(),
            "utf8mb4".to_string(),
            "utf8mb4".to_string(),
        ))
    );
    Ok(())
}

#[compio::test]
async fn pool_discards_connection_if_db_cannot_be_restored()
-> Result<(), Box<dyn std::error::Error>> {
    let mut opts = Opts::try_from(test_url().as_str())?;
    opts.pool_max_concurrency = Some(1);
    opts.pool_reset_conn = true;
    opts.db = None;
    let pool = Pool::new(opts)?;

    let first = pool.get().await?;
    let first_id = first.connection_id();
    drop(first);

    let mut second = pool.get().await?;
    check_eq!(second.connection_id(), first_id);
    second.query_drop("USE information_schema").await?;
    drop(second);

    let mut third = pool.get().await?;
    check!(third.connection_id() != first_id);
    let db: Option<(Option<String>,)> = third.exec_first("SELECT DATABASE()", ()).await?;
    check_eq!(db, Some((None,)));
    Ok(())
}
