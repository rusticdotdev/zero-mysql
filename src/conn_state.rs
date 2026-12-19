use crate::constant::ServerStatusFlags;
use crate::error::{Error, Result, eyre};
use crate::protocol::primitive::{read_int_1, read_string_lenenc};
use crate::protocol::response::OkPayload;

pub(crate) const TRACK_CONN_STATE: &str = "session_track_schema = ON, session_track_system_variables = 'character_set_client,character_set_connection,character_set_results,session_track_schema,sql_mode'";

const SESSION_TRACK_SYSTEM_VARIABLES: u8 = 0;
const SESSION_TRACK_SCHEMA: u8 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnState {
    pub(crate) db: Option<String>,
    pub(crate) server_status: ServerStatusFlags,
    pub(crate) sql_mode_changed: bool,
}

impl ConnState {
    pub(crate) fn update(&mut self, ok_payload: &OkPayload<'_>) -> Result<()> {
        self.server_status = ok_payload.status_flags;
        let mut blocks = ok_payload.session_state;
        while !blocks.is_empty() {
            let (block_type, rest) = read_int_1(blocks)?;
            let (mut data, rest) = read_string_lenenc(rest)?;
            blocks = rest;
            match block_type {
                SESSION_TRACK_SYSTEM_VARIABLES => {
                    while !data.is_empty() {
                        let (name, rest_of_data) = read_string_lenenc(data)?;
                        let (value, rest_of_data) = read_string_lenenc(rest_of_data)?;
                        match to_str(name)? {
                            "sql_mode" => self.sql_mode_changed = true,
                            name => check_system_variable(name, to_str(value)?)?,
                        }
                        data = rest_of_data;
                    }
                }
                SESSION_TRACK_SCHEMA => {
                    let (db, _rest) = read_string_lenenc(data)?;
                    self.db = Some(to_str(db)?.to_string()).filter(|name| !name.is_empty());
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn check_system_variable(name: &str, value: &str) -> Result<()> {
    let required_value = match name {
        "character_set_client" | "character_set_connection" | "character_set_results" => "utf8mb4",
        "session_track_schema" => "ON",
        _ => return Ok(()),
    };
    if value == required_value {
        return Ok(());
    }
    Err(Error::Unsupported(format!("{name} = '{value}'")))
}

fn to_str(bytes: &[u8]) -> Result<&str> {
    simdutf8::basic::from_utf8(bytes)
        .map_err(|e| Error::ProtocolBug(eyre!("session state is not valid UTF-8: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::response::OkPayloadBytes;
    use crate::test_macros::{check, check_eq};

    fn update(conn_state: &mut ConnState, session_state: &[u8]) -> Result<()> {
        let mut payload = b"\x00\x00\x00\x02\x40\x00\x00\x00".to_vec();
        payload.push(session_state.len() as u8);
        payload.extend_from_slice(session_state);
        conn_state.update(&OkPayload::try_from(OkPayloadBytes(&payload))?)
    }

    #[test]
    fn db_follows_the_server() -> Result<()> {
        let mut conn_state = ConnState::default();
        update(&mut conn_state, b"\x01\x05\x04test")?;
        check_eq!(conn_state.db.as_deref(), Some("test"));
        update(
            &mut conn_state,
            b"\x00\x0f\x0aautocommit\x03OFF\x01\x03\x02a1",
        )?;
        check_eq!(conn_state.db.as_deref(), Some("a1"));
        conn_state.update(&OkPayload::try_from(OkPayloadBytes(
            b"\x00\x00\x00\x02\x00\x00\x00",
        ))?)?;
        check_eq!(conn_state.db.as_deref(), Some("a1"));
        update(&mut conn_state, b"\x01\x01\x00")?;
        check_eq!(conn_state.db, None);
        Ok(())
    }

    #[test]
    fn sql_mode_report_sets_sql_mode_changed() -> Result<()> {
        let mut conn_state = ConnState::default();
        update(&mut conn_state, b"\x00\x0f\x0aautocommit\x03OFF")?;
        check!(!conn_state.sql_mode_changed);
        update(&mut conn_state, b"\x00\x15\x08sql_mode\x0bANSI_QUOTES")?;
        check!(conn_state.sql_mode_changed);
        Ok(())
    }

    #[test]
    fn unsupported_values_are_rejected() -> Result<()> {
        let mut conn_state = ConnState::default();
        update(
            &mut conn_state,
            b"\x00\x1d\x14character_set_client\x07utf8mb4",
        )?;
        for session_state in [
            &b"\x00\x1c\x14character_set_client\x06latin1"[..],
            b"\x00\x17\x15character_set_results\x00",
            b"\x00\x19\x14session_track_schema\x03OFF",
        ] {
            let result = update(&mut conn_state, session_state);
            check!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
        }
        Ok(())
    }
}
