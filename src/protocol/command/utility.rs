use crate::conn_state::{ConnState, TRACK_CONN_STATE};
use crate::constant::{CapabilityFlags, CommandByte};
use crate::opts::Opts;
use crate::protocol::primitive::*;

pub use crate::handler::{DropHandler, FirstHandler};

/// Write COM_QUIT command
pub fn write_quit(out: &mut Vec<u8>) {
    write_int_1(out, CommandByte::Quit as u8);
}

/// Write COM_PING command
pub fn write_ping(out: &mut Vec<u8>) {
    write_int_1(out, CommandByte::Ping as u8);
}

/// Write COM_INIT_DB command
pub fn write_init_db(out: &mut Vec<u8>, database: &str) {
    write_int_1(out, CommandByte::InitDb as u8);
    out.extend_from_slice(database.as_bytes());
}

/// Write COM_RESET_CONNECTION command
pub fn write_reset_connection(out: &mut Vec<u8>) {
    write_int_1(out, CommandByte::ResetConnection as u8);
}

pub(crate) fn restore_session_sql(opts: &Opts, state: &ConnState) -> String {
    let mut sql = format!("SET NAMES utf8mb4, {TRACK_CONN_STATE}");
    if opts
        .capabilities
        .contains(CapabilityFlags::CLIENT_IGNORE_SPACE)
    {
        sql.push_str(", sql_mode = CONCAT(@@sql_mode, ',IGNORE_SPACE')");
    }
    if let Some(db) = &opts.db
        && opts.db != state.db
    {
        sql.push_str("; USE `");
        sql.push_str(&db.replace('`', "``"));
        sql.push('`');
    }
    if let Some(init_command) = &opts.init_command {
        sql.push_str("; ");
        sql.push_str(init_command);
    }
    sql
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_session_sql_without_opts() {
        assert_eq!(
            restore_session_sql(&Opts::default(), &ConnState::default()),
            format!("SET NAMES utf8mb4, {TRACK_CONN_STATE}")
        );
    }

    #[test]
    fn restore_session_sql_with_all_opts() {
        let opts = Opts {
            db: Some("a`b".to_string()),
            capabilities: CapabilityFlags::CLIENT_IGNORE_SPACE,
            init_command: Some("SET @a = 1".to_string()),
            ..Opts::default()
        };
        assert_eq!(
            restore_session_sql(&opts, &ConnState::default()),
            format!(
                "SET NAMES utf8mb4, {TRACK_CONN_STATE}, sql_mode = CONCAT(@@sql_mode, ',IGNORE_SPACE'); USE `a``b`; SET @a = 1"
            )
        );
    }

    #[test]
    fn restore_session_sql_skips_use_if_db_is_unchanged() {
        let opts = Opts {
            db: Some("test".to_string()),
            ..Opts::default()
        };
        let unchanged = ConnState {
            db: opts.db.clone(),
        };
        let changed = ConnState {
            db: Some("other".to_string()),
        };
        assert!(!restore_session_sql(&opts, &unchanged).contains("USE"));
        assert!(restore_session_sql(&opts, &changed).ends_with("; USE `test`"));
    }
}
