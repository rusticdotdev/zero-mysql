fn test_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string())
}

fn aborted_clients(conn: &mut zero_mysql::sync::Conn) -> Result<String, Error> {
    let mut stmt = conn.prepare("SHOW GLOBAL STATUS LIKE 'Aborted_clients'")?;
    let row: Option<(String, String)> = conn.exec_first(&mut stmt, ())?;
    Ok(row.map(|(_, count)| count).unwrap_or_default())
}

fn is_connected(conn: &mut zero_mysql::sync::Conn, connection_id: u64) -> Result<bool, Error> {
    let mut stmt =
        conn.prepare("SELECT COUNT(*) FROM information_schema.processlist WHERE id = ?")?;
    let row: Option<(i64,)> = conn.exec_first(&mut stmt, (connection_id,))?;
    Ok(row != Some((0,)))
}
