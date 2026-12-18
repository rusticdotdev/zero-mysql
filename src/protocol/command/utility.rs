use crate::conn_state::ConnState;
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

pub(crate) fn restore_opts_sql(opts: &Opts, state: &ConnState) -> Option<String> {
    let mut statements = Vec::new();
    if opts
        .capabilities
        .contains(CapabilityFlags::CLIENT_IGNORE_SPACE)
    {
        statements.push("SET sql_mode = CONCAT(@@sql_mode, ',IGNORE_SPACE')".to_string());
    }
    if let Some(db) = &opts.db
        && opts.db != state.db
    {
        statements.push(format!("USE `{}`", db.replace('`', "``")));
    }
    statements.extend(opts.init_command.clone());
    Some(statements.join("; ")).filter(|sql| !sql.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_db(db: &str) -> ConnState {
        ConnState {
            db: Some(db.to_string()),
            ..ConnState::default()
        }
    }

    #[test]
    fn restore_opts_sql_without_opts() {
        assert_eq!(
            restore_opts_sql(&Opts::default(), &ConnState::default()),
            None
        );
    }

    #[test]
    fn restore_opts_sql_with_all_opts() {
        let opts = Opts {
            db: Some("a`b".to_string()),
            capabilities: CapabilityFlags::CLIENT_IGNORE_SPACE,
            init_command: Some("SET @a = 1".to_string()),
            ..Opts::default()
        };
        assert_eq!(
            restore_opts_sql(&opts, &state_with_db("other")).as_deref(),
            Some("SET sql_mode = CONCAT(@@sql_mode, ',IGNORE_SPACE'); USE `a``b`; SET @a = 1")
        );
    }

    #[test]
    fn restore_opts_sql_skips_use_if_db_is_unchanged() {
        let opts = Opts {
            db: Some("test".to_string()),
            ..Opts::default()
        };
        assert_eq!(restore_opts_sql(&opts, &state_with_db("test")), None);
    }
}
