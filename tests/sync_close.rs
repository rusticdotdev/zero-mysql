use std::time::Duration;

use zero_mysql::Opts;
use zero_mysql::error::Error;
use zero_mysql::sync::{Conn, Pool};

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/server_status.rs");

fn wait_until_disconnected(
    monitor: &mut zero_mysql::sync::Conn,
    connection_id: u64,
) -> Result<(), Error> {
    for _ in 0..500 {
        if !is_connected(monitor, connection_id)? {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    check!(false, "connection {connection_id} is still open");
    Ok(())
}

#[test]
fn closed_connections_are_not_counted_as_aborted() -> Result<(), Error> {
    let mut monitor = zero_mysql::sync::Conn::new(test_url().as_str())?;
    let before = aborted_clients(&mut monitor)?;

    let conn = Conn::new(test_url().as_str())?;
    let connection_id = conn.connection_id();
    drop(conn);
    wait_until_disconnected(&mut monitor, connection_id)?;

    for pool_reset_conn in [true, false] {
        let mut opts = Opts::try_from(test_url().as_str())?;
        opts.pool_max_idle_conn = 0;
        opts.pool_reset_conn = pool_reset_conn;
        let pool = std::sync::Arc::new(Pool::new(opts)?);
        let pooled_conn = pool.get()?;
        let excess_connection_id = pooled_conn.connection_id();
        drop(pooled_conn);
        wait_until_disconnected(&mut monitor, excess_connection_id)?;
    }

    check_eq!(aborted_clients(&mut monitor)?, before);
    Ok(())
}
