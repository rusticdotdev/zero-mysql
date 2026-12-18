use crate::constant::ServerStatusFlags;
use crate::error::{Error, Result, eyre};
use crate::protocol::primitive::*;
use zerocopy::byteorder::little_endian::U16 as U16LE;
use zerocopy::{FromBytes, Immutable, KnownLayout};

/// The payload part of OK packet
#[derive(Debug, Clone, Copy)]
pub struct OkPayloadBytes<'a>(pub &'a [u8]);

impl<'a> OkPayloadBytes<'a> {
    pub fn assert_eof(&self) -> Result<()> {
        if self.0[0] == 0xFE {
            Ok(())
        } else {
            Err(Error::ProtocolBug(eyre!(
                "expected EOF packet header 0xFE, got 0x{:02X}",
                self.0[0]
            )))
        }
    }

    pub fn bytes(&self) -> &[u8] {
        self.0
    }

    pub(crate) fn info(&self) -> Result<&'a [u8]> {
        let (_header, data) = read_int_1(self.0)?;
        let (_affected_rows, data) = read_int_lenenc(data)?;
        let (_last_insert_id, data) = read_int_lenenc(data)?;
        let (_status_flags, data) = read_int_2(data)?;
        let (_warnings, data) = read_int_2(data)?;
        if data.is_empty() {
            return Ok(data);
        }
        let (info, _session_state) = read_string_lenenc(data)?;
        Ok(info)
    }

    pub(crate) fn session_state(&self) -> Result<&'a [u8]> {
        let (_header, data) = read_int_1(self.0)?;
        let (_affected_rows, data) = read_int_lenenc(data)?;
        let (_last_insert_id, data) = read_int_lenenc(data)?;
        let (status_flags, data) = read_int_2(data)?;
        if !ServerStatusFlags::from_bits_truncate(status_flags)
            .contains(ServerStatusFlags::SERVER_SESSION_STATE_CHANGED)
        {
            return Ok(&[]);
        }
        let (_warnings, data) = read_int_2(data)?;
        let (_info, data) = read_string_lenenc(data)?;
        let (session_state, _rest) = read_string_lenenc(data)?;
        Ok(session_state)
    }
}

/// The OK packet parsed from OkPayloadBytes
#[derive(Debug, Clone)]
pub struct OkPayload {
    pub affected_rows: u64,
    pub last_insert_id: u64,
    pub status_flags: ServerStatusFlags,
    pub warnings: u16,
    // pub info: String, // SERVER_SESSION_STATE_CHANGED
    // pub session_state_info: String, // SERVER_SESSION_STATE_CHANGED
}

impl TryFrom<OkPayloadBytes<'_>> for OkPayload {
    type Error = Error;

    fn try_from(bytes: OkPayloadBytes<'_>) -> Result<Self> {
        let (header, data) = read_int_1(bytes.bytes())?;
        if header != 0x00 && header != 0xFE {
            return Err(Error::ProtocolBug(eyre!(
                "expected OK/EOF packet header 0x00 or 0xFE, got 0x{:02X}",
                header
            )));
        }

        let (affected_rows, data) = read_int_lenenc(data)?;
        let (last_insert_id, data) = read_int_lenenc(data)?;
        let (status_flags, data) = read_int_2(data)?;
        let (warnings, _data) = read_int_2(data)?;

        // TODO: Supports SERVER_SESSION_STATE_CHANGED

        Ok(OkPayload {
            affected_rows,
            last_insert_id,
            status_flags: ServerStatusFlags::from_bits_truncate(status_flags),
            warnings,
        })
    }
}

#[derive(Debug)]
pub struct ErrPayloadBytes<'a>(pub &'a [u8]);

/// The ERR packet parsed from ErrPayloadBytes
#[derive(Debug, Clone, thiserror::Error)]
#[error("ERROR {} ({}): {}", self.error_code, self.sql_state, self.message)]
pub struct ErrPayload {
    pub error_code: u16,
    pub sql_state: String,
    pub message: String,
}

impl TryFrom<ErrPayloadBytes<'_>> for ErrPayload {
    type Error = Error;

    fn try_from(bytes: ErrPayloadBytes<'_>) -> Result<Self> {
        let (header, data) = read_int_1(bytes.0)?;
        debug_assert_eq!(header, 0xFF);

        let (error_code, data) = read_int_2(data)?;

        let (sql_state, data) = match data.strip_prefix(b"#") {
            Some(data) => read_string_fix(data, 5)?,
            None => (&b"HY000"[..], data),
        };

        Ok(ErrPayload {
            error_code,
            sql_state: String::from_utf8_lossy(sql_state).to_string(),
            message: String::from_utf8_lossy(data).to_string(), // string<EOF>
        })
    }
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy, FromBytes, KnownLayout, Immutable)]
pub struct EofPacket {
    warnings: U16LE,
    status_flags: U16LE,
}

impl EofPacket {
    pub fn warnings(&self) -> u16 {
        self.warnings.get()
    }
    /// Get status flags as ServerStatusFlags
    pub fn status_flags(&self) -> ServerStatusFlags {
        ServerStatusFlags::from_bits_truncate(self.status_flags.get())
    }
}

/// Read EOF packet (header byte 0xFE, length < 9) - zero-copy
pub fn read_eof_packet(payload: &[u8]) -> Result<&EofPacket> {
    let (header, data) = read_int_1(payload)?;
    if header != 0xFE {
        return Err(Error::ProtocolBug(eyre!(
            "expected EOF packet header 0xFE, got 0x{:02X}",
            header
        )));
    }

    // EofPacket is 4 bytes (2 + 2)
    if data.len() < 4 {
        return Err(Error::ProtocolBug(eyre!(
            "EOF packet data too short: {} < 4",
            data.len()
        )));
    }

    // Zero-copy cast using zerocopy
    Ok(EofPacket::ref_from_bytes(&data[..4])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_macros::check_eq;

    #[test]
    fn eof_packet_has_alignment_of_1() {
        assert_eq!(std::mem::align_of::<EofPacket>(), 1);
    }

    #[test]
    fn err_payload_with_sql_state() -> Result<()> {
        let err = ErrPayload::try_from(ErrPayloadBytes(b"\xFF\x48\x04#HY000No tables used"))?;
        check_eq!(err.error_code, 1096);
        check_eq!(err.sql_state, "HY000");
        check_eq!(err.message, "No tables used");
        check_eq!(err.to_string(), "ERROR 1096 (HY000): No tables used");
        Ok(())
    }

    #[test]
    fn err_payload_without_sql_state() -> Result<()> {
        let err = ErrPayload::try_from(ErrPayloadBytes(b"\xFF\x10\x04Too many connections"))?;
        check_eq!(err.error_code, 1040);
        check_eq!(err.sql_state, "HY000");
        check_eq!(err.message, "Too many connections");
        check_eq!(err.to_string(), "ERROR 1040 (HY000): Too many connections");
        Ok(())
    }
}
