use std::borrow::Cow;

use crate::nightly::cold_path;
use zerocopy::byteorder::little_endian::{U16 as U16LE, U32 as U32LE};
use zerocopy::{FromBytes, Immutable, KnownLayout};

use crate::buffer::BufferSet;
use crate::constant::{
    CAPABILITIES_ALWAYS_ENABLED, CAPABILITIES_CONFIGURABLE, CapabilityFlags,
    MARIADB_CAPABILITIES_ENABLED, MAX_ALLOWED_PACKET, MariadbCapabilityFlags, UTF8MB4_GENERAL_CI,
};
use crate::error::{Error, Result, eyre};
use crate::opts::Opts;
use crate::protocol::primitive::*;
use crate::protocol::response::{ErrPayloadBytes, OkPayload, OkPayloadBytes};

#[derive(Debug, Clone, Copy, FromBytes, KnownLayout, Immutable)]
#[repr(C, packed)]
struct HandshakeFixedFields {
    connection_id: U32LE,
    auth_data_part1: [u8; 8],
    _filler1: u8,
    capability_flags_lower: U16LE,
    charset: u8,
    status_flags: U16LE,
    capability_flags_upper: U16LE,
    auth_data_len: u8,
    _filler2: [u8; 6],
    mariadb_capabilities: U32LE,
}

#[derive(Debug, Clone)]
pub struct InitialHandshake {
    pub protocol_version: u8,
    pub server_version: std::ops::Range<usize>,
    pub connection_id: u32,
    pub auth_plugin_data: Vec<u8>,
    pub capability_flags: CapabilityFlags,
    pub mariadb_capabilities: MariadbCapabilityFlags,
    pub charset: u8,
    pub status_flags: crate::constant::ServerStatusFlags,
    pub auth_plugin_name: std::ops::Range<usize>,
}

/// Read initial handshake packet from server
pub fn read_initial_handshake(payload: &[u8]) -> Result<InitialHandshake> {
    let (protocol_version, data) = read_int_1(payload)?;

    if protocol_version == 0xFF {
        cold_path();
        Err(ErrPayloadBytes(payload))?
    }

    let server_version_start = payload.len() - data.len();
    let (server_version_bytes, data) = read_string_null(data)?;
    let server_version = server_version_start..server_version_start + server_version_bytes.len();

    let (fixed, data) = HandshakeFixedFields::ref_from_prefix(data)?;

    let connection_id = fixed.connection_id.get();
    let charset = fixed.charset;
    let status_flags = fixed.status_flags.get();
    let capability_flags = CapabilityFlags::from_bits(
        ((fixed.capability_flags_upper.get() as u32) << 16)
            | (fixed.capability_flags_lower.get() as u32),
    )
    .ok_or_else(|| Error::ProtocolBug(eyre!("invalid capability flags from server")))?;
    // Drop extension bits added by newer MariaDB servers so they are never echoed back.
    let mariadb_capabilities =
        MariadbCapabilityFlags::from_bits_truncate(fixed.mariadb_capabilities.get());
    let auth_data_len = fixed.auth_data_len;

    let auth_data_2_len = (auth_data_len as usize).saturating_sub(9).max(12);
    let (auth_data_2, data) = read_string_fix(data, auth_data_2_len)?;
    let (_reserved, data) = read_int_1(data)?;

    let mut auth_plugin_data = Vec::new();
    auth_plugin_data.extend_from_slice(&fixed.auth_data_part1);
    auth_plugin_data.extend_from_slice(auth_data_2);

    let auth_plugin_name_start = payload.len() - data.len();
    let (auth_plugin_name_bytes, rest) = read_string_null(data)?;
    let auth_plugin_name =
        auth_plugin_name_start..auth_plugin_name_start + auth_plugin_name_bytes.len();

    if !rest.is_empty() {
        return Err(Error::ProtocolBug(eyre!(
            "unexpected trailing data in handshake packet: {} bytes",
            rest.len()
        )));
    }

    Ok(InitialHandshake {
        protocol_version,
        server_version,
        connection_id,
        auth_plugin_data,
        capability_flags,
        mariadb_capabilities,
        charset,
        status_flags: crate::constant::ServerStatusFlags::from_bits_truncate(status_flags),
        auth_plugin_name,
    })
}

/// Auth switch request from server
#[derive(Debug, Clone)]
pub struct AuthSwitchRequest<'buf> {
    pub plugin_name: &'buf [u8],
    pub plugin_data: &'buf [u8],
}

/// Read auth switch request (0xFE with length >= 9)
pub fn read_auth_switch_request(payload: &[u8]) -> Result<AuthSwitchRequest<'_>> {
    let (header, data) = read_int_1(payload)?;
    if header != 0xFE {
        return Err(Error::ProtocolBug(eyre!(
            "expected auth switch header 0xFE, got 0x{:02X}",
            header
        )));
    }

    let (plugin_name, plugin_data) = read_string_null(data)?;
    let plugin_data = match plugin_name {
        b"mysql_native_password" | b"caching_sha2_password" => {
            plugin_data.strip_suffix(&[0]).ok_or_else(|| {
                Error::ProtocolBug(eyre!("auth switch request plugin data not null-terminated"))
            })?
        }
        _ => plugin_data,
    };

    Ok(AuthSwitchRequest {
        plugin_name,
        plugin_data,
    })
}

/// Write auth switch response
///
/// Client sends the authentication data computed using the requested plugin.
pub fn write_auth_switch_response(out: &mut Vec<u8>, auth_data: &[u8]) {
    out.extend_from_slice(auth_data);
}

// ============================================================================
// Authentication Plugins
// ============================================================================

/// mysql_native_password authentication
///
/// This is the traditional MySQL authentication method using SHA1.
/// Formula: SHA1(password) XOR SHA1(challenge + SHA1(SHA1(password)))
///
/// # Arguments
/// * `password` - Plain text password
/// * `challenge` - 20-byte challenge from server (auth_plugin_data)
///
/// # Returns
/// 20-byte authentication response, or empty for an empty password
pub fn auth_mysql_native_password(password: &str, challenge: &[u8]) -> Vec<u8> {
    use sha1::{Digest, Sha1};

    if password.is_empty() {
        return Vec::new();
    }

    // stage1_hash = SHA1(password)
    let stage1_hash = Sha1::digest(password.as_bytes());

    // stage2_hash = SHA1(stage1_hash)
    let stage2_hash = Sha1::digest(stage1_hash);

    // token_hash = SHA1(challenge + stage2_hash)
    let mut hasher = Sha1::new();
    hasher.update(challenge);
    hasher.update(stage2_hash);
    let token_hash = hasher.finalize();

    // result = stage1_hash XOR token_hash
    stage1_hash
        .iter()
        .zip(token_hash.iter())
        .map(|(a, b)| a ^ b)
        .collect()
}

fn certificate_digest(password: &str, scramble: &[u8], fingerprint: &[u8; 32]) -> String {
    use sha1::Sha1;
    use sha2::{Digest, Sha256};

    let password_hash = Sha1::digest(Sha1::digest(password.as_bytes()));
    let mut hasher = Sha256::new();
    hasher.update(password_hash);
    hasher.update(scramble);
    hasher.update(fingerprint);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect()
}

/// caching_sha2_password authentication - initial response
///
/// This is the default authentication method in MySQL 8.0+.
/// Uses SHA256 hashing instead of SHA1.
/// Formula: XOR(SHA256(password), SHA256(SHA256(SHA256(password)), challenge))
///
/// # Arguments
/// * `password` - Plain text password
/// * `challenge` - 20-byte challenge from server (auth_plugin_data)
///
/// # Returns
/// 32-byte authentication response, or empty for an empty password
pub fn auth_caching_sha2_password(password: &str, challenge: &[u8]) -> Vec<u8> {
    use sha2::{Digest, Sha256};

    if password.is_empty() {
        return Vec::new();
    }

    // stage1 = SHA256(password)
    let stage1 = Sha256::digest(password.as_bytes());

    // stage2 = SHA256(stage1)
    let stage2 = Sha256::digest(stage1);

    // scramble = SHA256(stage2 + challenge)
    let mut hasher = Sha256::new();
    hasher.update(stage2);
    hasher.update(challenge);
    let scramble = hasher.finalize();

    // result = stage1 XOR scramble
    stage1
        .iter()
        .zip(scramble.iter())
        .map(|(a, b)| a ^ b)
        .collect()
}

fn compute_auth_response(plugin_name: &[u8], password: &str, challenge: &[u8]) -> Result<Vec<u8>> {
    match plugin_name {
        b"mysql_native_password" => Ok(auth_mysql_native_password(password, challenge)),
        b"caching_sha2_password" => Ok(auth_caching_sha2_password(password, challenge)),
        plugin => Err(Error::Unsupported(
            String::from_utf8_lossy(plugin).to_string(),
        )),
    }
}

/// caching_sha2_password fast auth result
///
/// After sending the initial auth response, server may respond with:
/// - 0x03 (fast auth success) - cached authentication succeeded
/// - 0x04 (full auth required) - need to send password via RSA or cleartext
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachingSha2PasswordFastAuthResult {
    Success,
    FullAuthRequired,
}

/// Read caching_sha2_password fast auth result
pub fn read_caching_sha2_password_fast_auth_result(
    payload: &[u8],
) -> Result<CachingSha2PasswordFastAuthResult> {
    if payload.is_empty() {
        return Err(Error::ProtocolBug(eyre!(
            "empty payload for caching_sha2_password fast auth result"
        )));
    }

    match payload[0] {
        0x03 => Ok(CachingSha2PasswordFastAuthResult::Success),
        0x04 => Ok(CachingSha2PasswordFastAuthResult::FullAuthRequired),
        _ => Err(Error::ProtocolBug(eyre!(
            "unexpected caching_sha2_password fast auth result: 0x{:02X}",
            payload[0]
        ))),
    }
}

fn reject_nul_byte_in_opts(value: &str, field: &str) -> Result<()> {
    if value.as_bytes().contains(&0) {
        return Err(Error::InvalidOpts(format!("NUL byte in {field}")));
    }
    Ok(())
}

/// Encrypt password for caching_sha2_password full auth via RSA.
///
/// XORs the null-terminated password with the scramble (cyclically),
/// then RSA-OAEP-SHA1 encrypts with the server's public key.
fn rsa_encrypt_password(password: &str, scramble: &[u8], pem_str: &str) -> Result<Vec<u8>> {
    use aws_lc_rs::rsa::{OAEP_SHA1_MGF1SHA1, OaepPublicEncryptingKey, PublicEncryptingKey};

    reject_nul_byte_in_opts(password, "password")?;

    let pem_data = pem::parse(pem_str)
        .map_err(|e| Error::ProtocolBug(eyre!("failed to parse RSA public key PEM: {}", e)))?;

    let public_key = PublicEncryptingKey::from_der(pem_data.contents())
        .map_err(|e| Error::ProtocolBug(eyre!("failed to parse RSA public key DER: {}", e)))?;

    let oaep_key = OaepPublicEncryptingKey::new(public_key)
        .map_err(|e| Error::ProtocolBug(eyre!("failed to create OAEP key: {}", e)))?;

    if scramble.is_empty() {
        return Err(Error::ProtocolBug(eyre!(
            "empty scramble in rsa_encrypt_password"
        )));
    }

    // XOR (password + '\0') with scramble repeated cyclically
    let mut buf = Vec::with_capacity(password.len() + 1);
    buf.extend_from_slice(password.as_bytes());
    buf.push(0);

    for (byte, key) in buf.iter_mut().zip(scramble.iter().cycle()) {
        *byte ^= key;
    }

    let mut ciphertext = vec![0u8; oaep_key.ciphertext_size()];
    let encrypted = oaep_key
        .encrypt(&OAEP_SHA1_MGF1SHA1, &buf, &mut ciphertext, None)
        .map_err(|e| Error::ClientSideAuth(format!("RSA encryption failed: {}", e)))?;

    Ok(encrypted.to_vec())
}

// ============================================================================
// State Machine API for Handshake
// ============================================================================

/// Write SSL request packet (sent before HandshakeResponse when TLS is enabled)
fn write_ssl_request(
    out: &mut Vec<u8>,
    capability_flags: CapabilityFlags,
    mariadb_capabilities: MariadbCapabilityFlags,
) {
    // capability flags (4 bytes)
    write_int_4(out, capability_flags.bits());

    // max packet size (4 bytes)
    write_int_4(out, MAX_ALLOWED_PACKET);

    // charset (1 byte)
    write_int_1(out, UTF8MB4_GENERAL_CI);

    // reserved (23 bytes of 0x00)
    out.extend_from_slice(&[0_u8; 19]);

    if capability_flags.is_mariadb() {
        write_int_4(out, mariadb_capabilities.bits());
    } else {
        write_int_4(out, 0);
    }
}

/// Action returned by the Handshake state machine indicating what I/O operation is needed next
pub enum HandshakeAction<'buf> {
    /// Read a packet into the provided buffer
    ReadPacket(&'buf mut Vec<u8>),

    /// Write the prepared packet with given sequence_id, then read next response
    WritePacket { sequence_id: u8 },

    /// Write SSL request, then upgrade stream to TLS
    UpgradeTls { sequence_id: u8 },

    /// Handshake complete - call finish() to get results
    Finished,
}

/// Internal state of the handshake state machine
enum HandshakeState {
    /// Initial state - need to read initial handshake from server
    Start,
    /// Waiting for initial handshake packet to be read
    WaitingInitialHandshake,
    /// SSL request written, waiting for TLS upgrade to complete
    WaitingTlsUpgrade,
    /// Handshake response written, waiting for auth result
    AfterHandshakeResponse,
    /// After auth switch response. `caching_sha2` = whether we might receive AuthMoreData (0x01).
    AfterAuthSwitchResponse {
        caching_sha2: bool,
    },
    /// After caching_sha2 fast auth success (0x03) — waiting for the OK packet.
    AfterCachingSha2FastAuthSuccess,
    /// After requesting RSA public key (0x02) — waiting for AuthMoreData with PEM key.
    AfterRsaPublicKeyRequest,
    AfterCachingSha2FullAuthPassword,
    /// Connected (terminal state)
    Connected,
}

/// State machine for MySQL handshake
///
/// Pure parsing and packet generation state machine without I/O dependencies.
pub struct Handshake<'a> {
    state: HandshakeState,
    opts: &'a Opts,
    password: Cow<'a, str>,
    initial_handshake: Option<InitialHandshake>,
    auth_switch_scramble: Option<Vec<u8>>,
    next_sequence_id: u8,
    capability_flags: Option<CapabilityFlags>,
    mariadb_capabilities: Option<MariadbCapabilityFlags>,
    /// Whether the driver can perform a TLS upgrade
    client_can_upgrade_tls: bool,
    is_secure_transport: bool,
    certificate_fingerprint: Option<[u8; 32]>,
}

impl<'a> Handshake<'a> {
    /// Create a new handshake state machine
    ///
    /// `client_can_upgrade_tls` tells whether the driver can handle [`HandshakeAction::UpgradeTls`].
    pub fn new(
        opts: &'a Opts,
        client_can_upgrade_tls: bool,
        is_secure_transport: bool,
    ) -> Result<Self> {
        Ok(Self {
            state: HandshakeState::Start,
            opts,
            password: opts.get_password()?,
            initial_handshake: None,
            auth_switch_scramble: None,
            next_sequence_id: 1,
            capability_flags: None,
            mariadb_capabilities: None,
            client_can_upgrade_tls,
            is_secure_transport,
            certificate_fingerprint: None,
        })
    }

    pub fn set_certificate_fingerprint(&mut self, certificate_fingerprint: [u8; 32]) {
        self.certificate_fingerprint = Some(certificate_fingerprint);
    }

    /// Drive the state machine forward
    ///
    /// Returns an action indicating what I/O operation the caller should perform.
    pub fn step<'buf>(&mut self, buffer_set: &'buf mut BufferSet) -> Result<HandshakeAction<'buf>> {
        match &mut self.state {
            HandshakeState::Start => {
                self.state = HandshakeState::WaitingInitialHandshake;
                Ok(HandshakeAction::ReadPacket(
                    &mut buffer_set.initial_handshake,
                ))
            }

            HandshakeState::WaitingInitialHandshake => {
                let handshake = read_initial_handshake(&buffer_set.initial_handshake)?;

                let mut client_caps = CAPABILITIES_ALWAYS_ENABLED
                    | (self.opts.capabilities & CAPABILITIES_CONFIGURABLE);
                if self.opts.db.is_some() {
                    client_caps |= CapabilityFlags::CLIENT_CONNECT_WITH_DB;
                }
                let requires_tls = self.opts.tls_mode.requires_tls();
                if requires_tls && !self.client_can_upgrade_tls {
                    return Err(Error::InvalidOpts(
                        "TLS requested but the TLS feature is not enabled or the connection is not TCP"
                            .to_string(),
                    ));
                }
                if self.client_can_upgrade_tls {
                    client_caps |= CapabilityFlags::CLIENT_SSL;
                }

                let negotiated_caps = client_caps & handshake.capability_flags;
                if requires_tls && !negotiated_caps.contains(CapabilityFlags::CLIENT_SSL) {
                    return Err(Error::IncompatibleServer(
                        "TLS requested but not supported by server".to_string(),
                    ));
                }
                if !negotiated_caps.contains(CapabilityFlags::CLIENT_SESSION_TRACK) {
                    return Err(Error::IncompatibleServer(
                        "server does not support CLIENT_SESSION_TRACK".to_string(),
                    ));
                }
                if self.opts.tls_mode.requires_channel_binding() {
                    if !negotiated_caps.is_mariadb() {
                        return Err(Error::IncompatibleServer(
                            "channel binding requires MariaDB 11.4 or later".to_string(),
                        ));
                    }
                    if self.password.is_empty() {
                        return Err(Error::InvalidOpts(
                            "channel binding requires a password".to_string(),
                        ));
                    }
                }
                if self.opts.db.is_some()
                    && !negotiated_caps.contains(CapabilityFlags::CLIENT_CONNECT_WITH_DB)
                {
                    return Err(Error::IncompatibleServer(
                        "database name requested but server does not support CLIENT_CONNECT_WITH_DB"
                            .to_string(),
                    ));
                }
                let mariadb_caps = if negotiated_caps.is_mariadb() {
                    if !handshake
                        .mariadb_capabilities
                        .contains(MARIADB_CAPABILITIES_ENABLED)
                    {
                        return Err(Error::IncompatibleServer(format!(
                            "MariaDB server does not support the required capabilities. Server: {:?} Required: {:?}",
                            handshake.mariadb_capabilities, MARIADB_CAPABILITIES_ENABLED
                        )));
                    }
                    MARIADB_CAPABILITIES_ENABLED
                } else {
                    MariadbCapabilityFlags::empty()
                };

                // Store capabilities and initial handshake
                self.capability_flags = Some(negotiated_caps);
                self.mariadb_capabilities = Some(mariadb_caps);
                self.initial_handshake = Some(handshake);

                // TLS: SSLRequest + HandshakeResponse
                if negotiated_caps.contains(CapabilityFlags::CLIENT_SSL) {
                    write_ssl_request(buffer_set.new_write_buffer(), negotiated_caps, mariadb_caps);

                    let seq = self.next_sequence_id;
                    self.next_sequence_id = self.next_sequence_id.wrapping_add(1);
                    self.state = HandshakeState::WaitingTlsUpgrade;

                    Ok(HandshakeAction::UpgradeTls { sequence_id: seq })
                } else {
                    // No TLS: HandshakeResponse
                    self.write_handshake_response(buffer_set)?;
                    let seq = self.next_sequence_id;
                    self.next_sequence_id = self.next_sequence_id.wrapping_add(2);
                    self.state = HandshakeState::AfterHandshakeResponse;

                    Ok(HandshakeAction::WritePacket { sequence_id: seq })
                }
            }

            HandshakeState::WaitingTlsUpgrade => {
                // TLS upgrade completed, now send handshake response
                self.is_secure_transport = true;
                self.write_handshake_response(buffer_set)?;

                let seq = self.next_sequence_id;
                self.next_sequence_id = self.next_sequence_id.wrapping_add(2);
                self.state = HandshakeState::AfterHandshakeResponse;

                Ok(HandshakeAction::WritePacket { sequence_id: seq })
            }

            HandshakeState::AfterHandshakeResponse => {
                let payload = &buffer_set.read_buffer[..];
                if payload.is_empty() {
                    return Err(Error::ProtocolBug(eyre!(
                        "empty payload after handshake response"
                    )));
                }

                // Get initial plugin name from stored handshake
                let initial_handshake = self.initial_handshake.as_ref().ok_or_else(|| {
                    Error::ProtocolBug(eyre!("initial_handshake not set in AfterHandshakeResponse"))
                })?;
                let initial_plugin =
                    &buffer_set.initial_handshake[initial_handshake.auth_plugin_name.clone()];

                match payload[0] {
                    0x00 => self.handle_auth_ok(payload),
                    0xFF => {
                        // ERR packet - authentication failed
                        Err(ErrPayloadBytes(payload).into())
                    }
                    0x01 => {
                        // AuthMoreData — caching_sha2_password fast auth result
                        if initial_plugin == b"caching_sha2_password" {
                            self.handle_auth_more_data(buffer_set)
                        } else {
                            Err(Error::ProtocolBug(eyre!(
                                "unexpected AuthMoreData (0x01) for plugin {:?}",
                                String::from_utf8_lossy(initial_plugin)
                            )))
                        }
                    }
                    0xFE => self.handle_auth_switch_request(buffer_set),
                    header => Err(Error::ProtocolBug(eyre!(
                        "unexpected packet header 0x{:02X} after handshake response",
                        header
                    ))),
                }
            }

            HandshakeState::AfterAuthSwitchResponse { caching_sha2 } => {
                let payload = &buffer_set.read_buffer[..];
                if payload.is_empty() {
                    return Err(Error::ProtocolBug(eyre!(
                        "empty payload after auth switch response"
                    )));
                }

                match payload[0] {
                    0x00 => self.handle_auth_ok(payload),
                    0xFF => {
                        // ERR packet - authentication failed
                        Err(ErrPayloadBytes(payload).into())
                    }
                    0x01 if *caching_sha2 => self.handle_auth_more_data(buffer_set),
                    0xFE => self.handle_auth_switch_request(buffer_set),
                    header => Err(Error::ProtocolBug(eyre!(
                        "unexpected packet header 0x{:02X} after auth switch response",
                        header
                    ))),
                }
            }

            HandshakeState::AfterCachingSha2FullAuthPassword => {
                let payload = &buffer_set.read_buffer[..];
                if payload.is_empty() {
                    return Err(Error::ProtocolBug(eyre!(
                        "empty payload after caching_sha2 full auth password"
                    )));
                }

                match payload[0] {
                    0x00 => self.handle_auth_ok(payload),
                    0xFF => {
                        // ERR packet - authentication failed
                        Err(ErrPayloadBytes(payload).into())
                    }
                    0xFE => self.handle_auth_switch_request(buffer_set),
                    header => Err(Error::ProtocolBug(eyre!(
                        "unexpected packet header 0x{:02X} after caching_sha2 full auth password",
                        header
                    ))),
                }
            }

            HandshakeState::AfterCachingSha2FastAuthSuccess => {
                let payload = &buffer_set.read_buffer[..];
                if payload.is_empty() {
                    return Err(Error::ProtocolBug(eyre!(
                        "empty payload while waiting for caching_sha2 OK"
                    )));
                }

                match payload[0] {
                    0x00 => self.handle_auth_ok(payload),
                    0xFF => Err(ErrPayloadBytes(payload).into()),
                    header => Err(Error::ProtocolBug(eyre!(
                        "unexpected packet header 0x{:02X} while waiting for caching_sha2 OK",
                        header
                    ))),
                }
            }

            HandshakeState::AfterRsaPublicKeyRequest => {
                let payload = &buffer_set.read_buffer[..];
                if payload.is_empty() {
                    return Err(Error::ProtocolBug(eyre!(
                        "empty payload while waiting for RSA public key"
                    )));
                }

                match payload[0] {
                    0xFF => return Err(ErrPayloadBytes(payload).into()),
                    0x01 if payload.len() >= 2 => {}
                    header => {
                        return Err(Error::ProtocolBug(eyre!(
                            "expected AuthMoreData (0x01) with RSA public key, got 0x{:02X}",
                            header
                        )));
                    }
                }

                let pem = std::str::from_utf8(&payload[1..]).map_err(|e| {
                    Error::ProtocolBug(eyre!("RSA public key is not valid UTF-8: {}", e))
                })?;

                let handshake = self
                    .initial_handshake
                    .as_ref()
                    .ok_or_else(|| Error::ProtocolBug(eyre!("initial_handshake not set")))?;

                let scramble = self
                    .auth_switch_scramble
                    .as_deref()
                    .unwrap_or(&handshake.auth_plugin_data);
                let encrypted = rsa_encrypt_password(&self.password, scramble, pem)?;

                let out = buffer_set.new_write_buffer();
                out.extend_from_slice(&encrypted);

                let seq = self.next_sequence_id;
                self.next_sequence_id = self.next_sequence_id.wrapping_add(2);
                self.state = HandshakeState::AfterCachingSha2FullAuthPassword;

                Ok(HandshakeAction::WritePacket { sequence_id: seq })
            }

            HandshakeState::Connected => Err(Error::ProtocolBug(eyre!(
                "step() called after handshake completed"
            ))),
        }
    }

    /// Consume the state machine and return the connection info
    ///
    /// Returns an error if called before handshake is complete (before Finished action)
    pub fn finish(self) -> Result<(InitialHandshake, CapabilityFlags, MariadbCapabilityFlags)> {
        if !matches!(self.state, HandshakeState::Connected) {
            return Err(Error::ProtocolBug(eyre!(
                "finish() called before handshake completed"
            )));
        }

        let initial_handshake = self.initial_handshake.ok_or_else(|| {
            Error::ProtocolBug(eyre!("initial_handshake not set in Connected state"))
        })?;
        let capability_flags = self.capability_flags.ok_or_else(|| {
            Error::ProtocolBug(eyre!("capability_flags not set in Connected state"))
        })?;
        let mariadb_capabilities = self.mariadb_capabilities.ok_or_else(|| {
            Error::ProtocolBug(eyre!("mariadb_capabilities not set in Connected state"))
        })?;

        Ok((initial_handshake, capability_flags, mariadb_capabilities))
    }

    /// Write handshake response packet (HandshakeResponse41)
    fn write_handshake_response(&self, buffer_set: &mut BufferSet) -> Result<()> {
        buffer_set.new_write_buffer();

        reject_nul_byte_in_opts(&self.opts.user, "user")?;
        if let Some(db) = &self.opts.db {
            reject_nul_byte_in_opts(db, "db")?;
        }

        let handshake = self.initial_handshake.as_ref().ok_or_else(|| {
            Error::ProtocolBug(eyre!(
                "initial_handshake not set in write_handshake_response"
            ))
        })?;
        let capability_flags = self.capability_flags.ok_or_else(|| {
            Error::ProtocolBug(eyre!(
                "capability_flags not set in write_handshake_response"
            ))
        })?;
        let mariadb_capabilities = self.mariadb_capabilities.ok_or_else(|| {
            Error::ProtocolBug(eyre!(
                "mariadb_capabilities not set in write_handshake_response"
            ))
        })?;

        // Compute auth response based on plugin name
        let auth_plugin_name = &buffer_set.initial_handshake[handshake.auth_plugin_name.clone()];
        self.check_channel_binding_plugin(auth_plugin_name)?;
        let auth_response = compute_auth_response(
            auth_plugin_name,
            &self.password,
            &handshake.auth_plugin_data,
        )?;

        let out = &mut buffer_set.write_buffer;
        // capability flags (4 bytes)
        write_int_4(out, capability_flags.bits());
        // max packet size (4 bytes)
        write_int_4(out, MAX_ALLOWED_PACKET);
        // charset (1 byte)
        write_int_1(out, UTF8MB4_GENERAL_CI);
        // reserved (19 bytes) + MariaDB capabilities (4 bytes) = 23 bytes
        out.extend_from_slice(&[0_u8; 19]);
        write_int_4(out, mariadb_capabilities.bits());
        // username (null-terminated)
        write_string_null(out, self.opts.user.as_bytes());
        // auth response (length-encoded)
        if capability_flags.contains(CapabilityFlags::CLIENT_PLUGIN_AUTH_LENENC_CLIENT_DATA) {
            write_bytes_lenenc(out, &auth_response);
        } else {
            write_int_1(out, auth_response.len() as u8);
            out.extend_from_slice(&auth_response);
        }
        // database name (null-terminated, if CLIENT_CONNECT_WITH_DB)
        if capability_flags.contains(CapabilityFlags::CLIENT_CONNECT_WITH_DB)
            && let Some(db) = &self.opts.db
        {
            write_string_null(out, db.as_bytes());
        }

        // auth plugin name (null-terminated, if CLIENT_PLUGIN_AUTH)
        if capability_flags.contains(CapabilityFlags::CLIENT_PLUGIN_AUTH) {
            write_string_null(out, auth_plugin_name);
        }

        Ok(())
    }

    fn check_channel_binding_plugin(&self, plugin_name: &[u8]) -> Result<()> {
        if self.opts.tls_mode.requires_channel_binding() && plugin_name != b"mysql_native_password"
        {
            return Err(Error::IncompatibleServer(format!(
                "channel binding requires mysql_native_password but the server requested {}",
                String::from_utf8_lossy(plugin_name)
            )));
        }
        Ok(())
    }

    fn handle_auth_ok<'buf>(&mut self, payload: &[u8]) -> Result<HandshakeAction<'buf>> {
        if self.opts.tls_mode.requires_channel_binding() {
            self.verify_certificate_digest(payload)?;
        }
        self.state = HandshakeState::Connected;
        Ok(HandshakeAction::Finished)
    }

    fn verify_certificate_digest(&self, payload: &[u8]) -> Result<()> {
        let handshake = self
            .initial_handshake
            .as_ref()
            .ok_or_else(|| Error::ProtocolBug(eyre!("initial_handshake not set")))?;
        let fingerprint = self
            .certificate_fingerprint
            .as_ref()
            .ok_or_else(|| Error::ProtocolBug(eyre!("certificate_fingerprint not set")))?;

        let ok_payload = OkPayload::try_from(OkPayloadBytes(payload))?;
        let Some(digest) = ok_payload.info.strip_prefix(&[0x01]) else {
            return Err(Error::IncompatibleServer(
                "the server did not send a certificate digest; channel binding requires MariaDB 11.4 or later"
                    .to_string(),
            ));
        };
        let expected = certificate_digest(&self.password, &handshake.auth_plugin_data, fingerprint);
        if digest != expected.as_bytes() {
            return Err(Error::ClientSideAuth(
                "server certificate digest mismatch".to_string(),
            ));
        }
        Ok(())
    }

    fn handle_auth_switch_request<'buf>(
        &mut self,
        buffer_set: &'buf mut BufferSet,
    ) -> Result<HandshakeAction<'buf>> {
        // Auth switch request
        let auth_switch = read_auth_switch_request(&buffer_set.read_buffer)?;
        self.check_channel_binding_plugin(auth_switch.plugin_name)?;

        // Compute auth response for new plugin
        let auth_response = compute_auth_response(
            auth_switch.plugin_name,
            &self.password,
            auth_switch.plugin_data,
        )?;
        let is_caching_sha2 = auth_switch.plugin_name == b"caching_sha2_password";

        self.auth_switch_scramble = Some(auth_switch.plugin_data.to_vec());
        write_auth_switch_response(buffer_set.new_write_buffer(), &auth_response);

        let seq = self.next_sequence_id;
        self.next_sequence_id = self.next_sequence_id.wrapping_add(2);
        self.state = HandshakeState::AfterAuthSwitchResponse {
            caching_sha2: is_caching_sha2,
        };

        Ok(HandshakeAction::WritePacket { sequence_id: seq })
    }

    /// Handle AuthMoreData (0x01) packet for caching_sha2_password.
    ///
    /// Called from both `AfterHandshakeResponse` and `AfterAuthSwitchResponse { caching_sha2: true }`.
    fn handle_auth_more_data<'buf>(
        &mut self,
        buffer_set: &'buf mut BufferSet,
    ) -> Result<HandshakeAction<'buf>> {
        let payload = &buffer_set.read_buffer[..];
        if payload.len() < 2 {
            return Err(Error::ProtocolBug(eyre!(
                "AuthMoreData packet too short: {} bytes",
                payload.len()
            )));
        }

        let result = read_caching_sha2_password_fast_auth_result(&payload[1..])?;

        match result {
            CachingSha2PasswordFastAuthResult::Success => {
                // Fast auth succeeded — server will send OK next
                self.state = HandshakeState::AfterCachingSha2FastAuthSuccess;
                Ok(HandshakeAction::ReadPacket(&mut buffer_set.read_buffer))
            }
            CachingSha2PasswordFastAuthResult::FullAuthRequired => {
                if self.is_secure_transport {
                    reject_nul_byte_in_opts(&self.password, "password")?;
                    let out = buffer_set.new_write_buffer();
                    out.extend_from_slice(self.password.as_bytes());
                    out.push(0);

                    let seq = self.next_sequence_id;
                    self.next_sequence_id = self.next_sequence_id.wrapping_add(2);
                    self.state = HandshakeState::AfterCachingSha2FullAuthPassword;

                    Ok(HandshakeAction::WritePacket { sequence_id: seq })
                } else {
                    let out = buffer_set.new_write_buffer();
                    out.push(0x02);

                    let seq = self.next_sequence_id;
                    self.next_sequence_id = self.next_sequence_id.wrapping_add(2);
                    self.state = HandshakeState::AfterRsaPublicKeyRequest;

                    Ok(HandshakeAction::WritePacket { sequence_id: seq })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::buffer::BufferSet;
    use crate::opts::TlsMode;
    use crate::test_macros::{check, check_eq, check_err};

    #[test]
    fn handshake_fixed_fields_has_alignment_of_1() {
        assert_eq!(std::mem::align_of::<HandshakeFixedFields>(), 1);
    }

    #[test]
    #[expect(clippy::unwrap_used)]
    fn rsa_encrypt_password_xors_and_encrypts() {
        use aws_lc_rs::encoding::AsDer;
        use aws_lc_rs::rsa::{
            KeySize, OAEP_SHA1_MGF1SHA1, OaepPrivateDecryptingKey, PrivateDecryptingKey,
        };
        use aws_lc_rs::signature::KeyPair;

        let key_pair = aws_lc_rs::rsa::KeyPair::generate(KeySize::Rsa2048).unwrap();
        let private_key_pkcs8 = key_pair.as_der().unwrap();
        let public_key_der = key_pair.public_key().as_der().unwrap();

        let pem_data = pem::Pem::new("PUBLIC KEY", public_key_der.as_ref().to_vec());
        let pem_string = pem::encode(&pem_data);

        let password = "test_password";
        let scramble = b"01234567890123456789";

        let encrypted = super::rsa_encrypt_password(password, scramble, &pem_string).unwrap();

        // Decrypt and verify
        let private_key = PrivateDecryptingKey::from_pkcs8(private_key_pkcs8.as_ref()).unwrap();
        let oaep_key = OaepPrivateDecryptingKey::new(private_key).unwrap();
        let mut plaintext = vec![0u8; encrypted.len()];
        let decrypted = oaep_key
            .decrypt(&OAEP_SHA1_MGF1SHA1, &encrypted, &mut plaintext, None)
            .unwrap();

        // Decrypted should be XOR(password + '\0', scramble)
        let mut expected = password.as_bytes().to_vec();
        expected.push(0);
        for (byte, key) in expected.iter_mut().zip(scramble.iter().cycle()) {
            *byte ^= key;
        }
        assert_eq!(decrypted, expected);
    }

    #[test]
    fn rsa_full_auth_after_auth_switch_uses_new_scramble() -> crate::error::Result<()> {
        use aws_lc_rs::encoding::AsDer;
        use aws_lc_rs::rsa::{
            KeySize, OAEP_SHA1_MGF1SHA1, OaepPrivateDecryptingKey, PrivateDecryptingKey,
        };
        use aws_lc_rs::signature::KeyPair;

        fn crypto_error(e: impl std::fmt::Display) -> Error {
            Error::ProtocolBug(eyre!("{e}"))
        }

        let key_pair = aws_lc_rs::rsa::KeyPair::generate(KeySize::Rsa2048).map_err(crypto_error)?;
        let private_key_pkcs8 = key_pair.as_der().map_err(crypto_error)?;
        let public_key_der = key_pair.public_key().as_der().map_err(crypto_error)?;
        let pem_string = pem::encode(&pem::Pem::new(
            "PUBLIC KEY",
            public_key_der.as_ref().to_vec(),
        ));

        let opts = Opts {
            password: "pw".to_string(),
            ..Opts::default()
        };
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, false, false)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        handshake.step(&mut buffer_set)?;

        let new_scramble = b"ABCDEFGHIJKLMNOPQRST";
        buffer_set.read_buffer =
            [&b"\xFEcaching_sha2_password\0"[..], new_scramble, b"\0"].concat();
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = vec![0x01, 0x04];
        handshake.step(&mut buffer_set)?;
        check_eq!(buffer_set.write_buffer_mut()[4..], [0x02]);

        buffer_set.read_buffer = [&[0x01][..], pem_string.as_bytes()].concat();
        handshake.step(&mut buffer_set)?;
        let encrypted = buffer_set.write_buffer_mut()[4..].to_vec();

        let private_key =
            PrivateDecryptingKey::from_pkcs8(private_key_pkcs8.as_ref()).map_err(crypto_error)?;
        let oaep_key = OaepPrivateDecryptingKey::new(private_key).map_err(crypto_error)?;
        let mut plaintext = vec![0u8; encrypted.len()];
        let decrypted = oaep_key
            .decrypt(&OAEP_SHA1_MGF1SHA1, &encrypted, &mut plaintext, None)
            .map_err(crypto_error)?;
        let expected: Vec<u8> = b"pw\0"
            .iter()
            .zip(new_scramble.iter())
            .map(|(a, b)| a ^ b)
            .collect();
        check_eq!(decrypted, expected.as_slice());
        Ok(())
    }

    #[test]
    fn fast_auth_result_parsing() -> crate::error::Result<()> {
        check_eq!(
            read_caching_sha2_password_fast_auth_result(&[0x03])?,
            CachingSha2PasswordFastAuthResult::Success,
        );
        check_eq!(
            read_caching_sha2_password_fast_auth_result(&[0x04])?,
            CachingSha2PasswordFastAuthResult::FullAuthRequired,
        );
        check_err!(read_caching_sha2_password_fast_auth_result(&[0x05]));
        check_err!(read_caching_sha2_password_fast_auth_result(&[]));
        Ok(())
    }

    const SERVER_CAPABILITIES: CapabilityFlags = CAPABILITIES_ALWAYS_ENABLED
        .union(CapabilityFlags::CLIENT_SSL)
        .union(CapabilityFlags::CLIENT_CONNECT_WITH_DB);

    fn initial_handshake_packet(
        capabilities: CapabilityFlags,
        mariadb_capabilities: u32,
    ) -> Vec<u8> {
        let caps = capabilities.bits();
        let mut packet = vec![10];
        packet.extend_from_slice(b"8.4.0\0");
        packet.extend_from_slice(&1_u32.to_le_bytes()); // connection_id
        packet.extend_from_slice(b"abcdefgh"); // auth_data_part1
        packet.push(0); // filler
        packet.extend_from_slice(&(caps as u16).to_le_bytes());
        packet.push(UTF8MB4_GENERAL_CI);
        packet.extend_from_slice(&0_u16.to_le_bytes()); // status_flags
        packet.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
        packet.push(21); // auth_data_len
        packet.extend_from_slice(&[0; 6]); // filler
        packet.extend_from_slice(&mariadb_capabilities.to_le_bytes());
        packet.extend_from_slice(b"ijklmnopqrst"); // auth_data_part2
        packet.push(0); // reserved
        packet.extend_from_slice(b"mysql_native_password\0");
        packet
    }

    fn step_initial_handshake<'buf>(
        tls_mode: TlsMode,
        client_can_upgrade_tls: bool,
        buffer_set: &'buf mut BufferSet,
    ) -> Result<HandshakeAction<'buf>> {
        let opts = Opts {
            tls_mode,
            ..Opts::default()
        };
        let mut handshake = Handshake::new(&opts, client_can_upgrade_tls, false)?;
        handshake.step(buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        handshake.step(buffer_set)
    }

    #[test]
    fn empty_password_sends_empty_auth_response() -> crate::error::Result<()> {
        let opts = Opts {
            user: "root".to_string(),
            ..Opts::default()
        };
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, false, false)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        handshake.step(&mut buffer_set)?;
        check_eq!(
            buffer_set.write_buffer_mut()[4 + 32..],
            *b"root\0\0mysql_native_password\0"
        );

        buffer_set.read_buffer = [
            &b"\xFEcaching_sha2_password\0"[..],
            b"01234567890123456789\0",
        ]
        .concat();
        handshake.step(&mut buffer_set)?;
        check_eq!(buffer_set.write_buffer_mut()[4..], *b"");

        buffer_set.read_buffer = vec![0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00];
        check!(matches!(
            handshake.step(&mut buffer_set)?,
            HandshakeAction::Finished
        ));
        Ok(())
    }

    #[test]
    fn full_auth_on_secure_transport_sends_cleartext_password() -> crate::error::Result<()> {
        let opts = Opts {
            password: "pw".to_string(),
            ..Opts::default()
        };
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, false, true)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = [
            &b"\xFEcaching_sha2_password\0"[..],
            b"01234567890123456789\0",
        ]
        .concat();
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = vec![0x01, 0x04];
        handshake.step(&mut buffer_set)?;
        check_eq!(buffer_set.write_buffer_mut()[4..], *b"pw\0");
        Ok(())
    }

    #[test]
    fn second_auth_switch_request_is_answered() -> crate::error::Result<()> {
        let opts = Opts {
            password: "pw".to_string(),
            ..Opts::default()
        };
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, false, false)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = [
            &b"\xFEcaching_sha2_password\0"[..],
            b"01234567890123456789\0",
        ]
        .concat();
        handshake.step(&mut buffer_set)?;
        check_eq!(
            buffer_set.write_buffer_mut()[4..],
            auth_caching_sha2_password("pw", b"01234567890123456789")
        );

        buffer_set.read_buffer = [
            &b"\xFEmysql_native_password\0"[..],
            b"ABCDEFGHIJKLMNOPQRST\0",
        ]
        .concat();
        check!(matches!(
            handshake.step(&mut buffer_set)?,
            HandshakeAction::WritePacket { sequence_id: 5 }
        ));
        check_eq!(
            buffer_set.write_buffer_mut()[4..],
            auth_mysql_native_password("pw", b"ABCDEFGHIJKLMNOPQRST")
        );

        buffer_set.read_buffer = vec![0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00];
        check!(matches!(
            handshake.step(&mut buffer_set)?,
            HandshakeAction::Finished
        ));
        Ok(())
    }

    #[test]
    fn auth_switch_request_after_full_auth_is_answered() -> crate::error::Result<()> {
        let opts = Opts {
            password: "pw".to_string(),
            ..Opts::default()
        };
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, false, true)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = [
            &b"\xFEcaching_sha2_password\0"[..],
            b"01234567890123456789\0",
        ]
        .concat();
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = vec![0x01, 0x04];
        handshake.step(&mut buffer_set)?;
        check_eq!(buffer_set.write_buffer_mut()[4..], *b"pw\0");

        buffer_set.read_buffer = [
            &b"\xFEmysql_native_password\0"[..],
            b"ABCDEFGHIJKLMNOPQRST\0",
        ]
        .concat();
        handshake.step(&mut buffer_set)?;
        check_eq!(
            buffer_set.write_buffer_mut()[4..],
            auth_mysql_native_password("pw", b"ABCDEFGHIJKLMNOPQRST")
        );
        Ok(())
    }

    #[test]
    fn auth_switch_to_unsupported_plugin_without_terminator_is_unsupported()
    -> crate::error::Result<()> {
        let opts = Opts::default();
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, false, false)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = [&b"\xFEclient_ed25519\0"[..], &[0x41; 32]].concat();
        check!(matches!(
            handshake.step(&mut buffer_set),
            Err(Error::Unsupported(plugin)) if plugin == "client_ed25519"
        ));
        Ok(())
    }

    #[test]
    fn auth_switch_scramble_without_terminator_is_rejected() -> crate::error::Result<()> {
        check!(matches!(
            read_auth_switch_request(b"\xFEmysql_native_password\0ABCDEFGHIJKLMNOPQRST"),
            Err(Error::ProtocolBug(_))
        ));
        Ok(())
    }

    #[test]
    fn full_auth_after_tls_upgrade_sends_cleartext_password() -> crate::error::Result<()> {
        let opts = Opts {
            password: "pw".to_string(),
            ..Opts::default()
        };
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, true, false)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        check!(matches!(
            handshake.step(&mut buffer_set)?,
            HandshakeAction::UpgradeTls { .. }
        ));
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = [
            &b"\xFEcaching_sha2_password\0"[..],
            b"01234567890123456789\0",
        ]
        .concat();
        handshake.step(&mut buffer_set)?;

        buffer_set.read_buffer = vec![0x01, 0x04];
        handshake.step(&mut buffer_set)?;
        check_eq!(buffer_set.write_buffer_mut()[4..], *b"pw\0");
        Ok(())
    }

    #[test]
    fn db_fails_when_server_lacks_connect_with_db() -> crate::error::Result<()> {
        let opts = Opts {
            db: Some("app".to_string()),
            ..Opts::default()
        };
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, false, false)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(
            SERVER_CAPABILITIES.difference(CapabilityFlags::CLIENT_CONNECT_WITH_DB),
            0,
        );
        check_err!(handshake.step(&mut buffer_set));
        Ok(())
    }

    #[test]
    fn handshake_response_rejects_nul_byte() -> crate::error::Result<()> {
        for (opts, field) in [
            (
                Opts {
                    user: "al\0ice".to_string(),
                    ..Opts::default()
                },
                "user",
            ),
            (
                Opts {
                    db: Some("ap\0p".to_string()),
                    ..Opts::default()
                },
                "db",
            ),
        ] {
            let mut buffer_set = BufferSet::new();
            let mut handshake = Handshake::new(&opts, false, false)?;
            handshake.step(&mut buffer_set)?;
            buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
            let error = check_err!(handshake.step(&mut buffer_set));
            check_nul_byte_error(&error, field)?;
        }
        Ok(())
    }

    #[test]
    fn full_auth_over_tls_rejects_nul_byte_in_password() -> crate::error::Result<()> {
        let opts = Opts {
            password: "se\0cret".to_string(),
            ..Opts::default()
        };
        let mut handshake = Handshake::new(&opts, true, false)?;
        handshake.is_secure_transport = true;
        handshake.state = HandshakeState::AfterAuthSwitchResponse { caching_sha2: true };
        let mut buffer_set = BufferSet::new();
        buffer_set.read_buffer = vec![0x01, 0x04];
        let error = check_err!(handshake.step(&mut buffer_set));
        check_nul_byte_error(&error, "password")
    }

    #[test]
    fn rsa_encrypt_password_rejects_nul_byte() -> crate::error::Result<()> {
        let error = check_err!(rsa_encrypt_password("se\0cret", b"0123456789", ""));
        check_nul_byte_error(&error, "password")
    }

    fn check_nul_byte_error(error: &Error, field: &str) -> crate::error::Result<()> {
        check!(
            matches!(error, Error::InvalidOpts(message) if *message == format!("NUL byte in {field}")),
            "{error:?}"
        );
        Ok(())
    }

    #[test]
    fn password_fn_takes_precedence_and_is_called_once_per_handshake() -> crate::error::Result<()> {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let opts = Opts {
            password: "static".to_string(),
            password_fn: Some(Arc::new(move || {
                let call = counter.fetch_add(1, Ordering::SeqCst);
                Ok(format!("dynamic{call}"))
            })),
            ..Opts::default()
        };
        let mut buffer_set = BufferSet::new();
        let mut handshake = Handshake::new(&opts, true, false)?;
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        handshake.step(&mut buffer_set)?;
        handshake.step(&mut buffer_set)?;

        let challenge = b"01234567890123456789";
        buffer_set.read_buffer = [&b"\xFEcaching_sha2_password\0"[..], challenge, b"\0"].concat();
        handshake.step(&mut buffer_set)?;
        check_eq!(
            buffer_set.write_buffer_mut()[4..],
            auth_caching_sha2_password("dynamic0", challenge)
        );

        buffer_set.read_buffer = vec![0x01, 0x04];
        handshake.step(&mut buffer_set)?;
        check_eq!(buffer_set.write_buffer_mut()[4..], *b"dynamic0\0");
        check_eq!(calls.load(Ordering::SeqCst), 1);
        Ok(())
    }

    #[test]
    fn password_fn_error_propagates() -> crate::error::Result<()> {
        let opts = Opts {
            password: "static".to_string(),
            password_fn: Some(Arc::new(|| {
                Err(Error::ClientSideAuth("vault unavailable".to_string()))
            })),
            ..Opts::default()
        };
        let error = check_err!(Handshake::new(&opts, false, false));
        check!(
            matches!(&error, Error::ClientSideAuth(message) if message == "vault unavailable"),
            "{error:?}"
        );
        Ok(())
    }

    #[test]
    fn unknown_mariadb_capability_bits_are_dropped() -> crate::error::Result<()> {
        let known = MARIADB_CAPABILITIES_ENABLED.bits();
        let packet = initial_handshake_packet(SERVER_CAPABILITIES, known | (1 << 31));
        let handshake = read_initial_handshake(&packet)?;
        check_eq!(handshake.mariadb_capabilities.bits(), known);
        Ok(())
    }

    #[test]
    fn insecure_upgrades_tls_when_tls_supported() -> crate::error::Result<()> {
        let mut buffer_set = BufferSet::new();
        let action = step_initial_handshake(TlsMode::Insecure, true, &mut buffer_set)?;
        check!(matches!(action, HandshakeAction::UpgradeTls { .. }));
        Ok(())
    }

    #[test]
    fn insecure_skips_tls_when_tls_unsupported() -> crate::error::Result<()> {
        let mut buffer_set = BufferSet::new();
        let action = step_initial_handshake(TlsMode::Insecure, false, &mut buffer_set)?;
        check!(matches!(action, HandshakeAction::WritePacket { .. }));
        Ok(())
    }

    #[test]
    fn pki_upgrades_tls_when_tls_supported() -> crate::error::Result<()> {
        let mut buffer_set = BufferSet::new();
        let action = step_initial_handshake(TlsMode::Pki, true, &mut buffer_set)?;
        check!(matches!(action, HandshakeAction::UpgradeTls { .. }));
        Ok(())
    }

    #[test]
    fn tls_is_required_except_in_insecure_mode() -> crate::error::Result<()> {
        for tls_mode in [
            TlsMode::Pki,
            TlsMode::MariaDbChannelBinding,
            TlsMode::MariaDbHardened,
        ] {
            let mut buffer_set = BufferSet::new();
            let error = check_err!(step_initial_handshake(tls_mode, false, &mut buffer_set));
            check!(matches!(error, Error::InvalidOpts(_)), "{error:?}");
        }
        Ok(())
    }

    const CERTIFICATE_FINGERPRINT: [u8; 32] = [7; 32];
    const CERTIFICATE_DIGEST: &[u8; 64] =
        b"7CB61B0C6FE4DAFF5EE86F26FA0CAC449861CDF238FCC4270D6A036A67FA3ECB";

    fn channel_binding_opts(password: &str) -> Opts {
        Opts {
            password: password.to_string(),
            tls_mode: TlsMode::MariaDbChannelBinding,
            ..Opts::default()
        }
    }

    fn step_mariadb_login(handshake: &mut Handshake<'_>, response: Vec<u8>) -> Result<()> {
        let mut buffer_set = BufferSet::new();
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(
            SERVER_CAPABILITIES.difference(CapabilityFlags::CLIENT_LONG_PASSWORD),
            MARIADB_CAPABILITIES_ENABLED.bits(),
        );
        handshake.step(&mut buffer_set)?;
        handshake.set_certificate_fingerprint(CERTIFICATE_FINGERPRINT);
        handshake.step(&mut buffer_set)?;
        buffer_set.read_buffer = response;
        let action = handshake.step(&mut buffer_set)?;
        check!(matches!(action, HandshakeAction::Finished));
        Ok(())
    }

    fn ok_packet_with_digest(digest: &[u8]) -> Vec<u8> {
        [&[0x00, 0, 0, 2, 0, 0, 0, 65, 0x01][..], digest].concat()
    }

    #[test]
    fn channel_binding_accepts_matching_certificate_digest() -> crate::error::Result<()> {
        let opts = channel_binding_opts("1234");
        let mut handshake = Handshake::new(&opts, true, false)?;
        step_mariadb_login(&mut handshake, ok_packet_with_digest(CERTIFICATE_DIGEST))
    }

    #[test]
    fn channel_binding_rejects_mismatched_certificate_digest() -> crate::error::Result<()> {
        let opts = channel_binding_opts("1234");
        let mut handshake = Handshake::new(&opts, true, false)?;
        let error = check_err!(step_mariadb_login(
            &mut handshake,
            ok_packet_with_digest(&[b'0'; 64])
        ));
        check!(matches!(error, Error::ClientSideAuth(_)), "{error:?}");
        check_err!(handshake.finish());
        Ok(())
    }

    #[test]
    fn channel_binding_rejects_missing_certificate_digest() -> crate::error::Result<()> {
        let opts = channel_binding_opts("1234");
        let mut handshake = Handshake::new(&opts, true, false)?;
        let error = check_err!(step_mariadb_login(
            &mut handshake,
            vec![0x00, 0, 0, 2, 0, 0, 0]
        ));
        check!(matches!(error, Error::IncompatibleServer(_)), "{error:?}");
        Ok(())
    }

    #[test]
    fn channel_binding_rejects_caching_sha2_password() -> crate::error::Result<()> {
        let opts = channel_binding_opts("1234");
        let mut handshake = Handshake::new(&opts, true, false)?;
        let error = check_err!(step_mariadb_login(
            &mut handshake,
            [
                &b"\xFEcaching_sha2_password\0"[..],
                b"01234567890123456789\0"
            ]
            .concat()
        ));
        check!(matches!(error, Error::IncompatibleServer(_)), "{error:?}");
        Ok(())
    }

    #[test]
    fn channel_binding_rejects_empty_password() -> crate::error::Result<()> {
        let opts = channel_binding_opts("");
        let mut handshake = Handshake::new(&opts, true, false)?;
        let error = check_err!(step_mariadb_login(&mut handshake, Vec::new()));
        check!(matches!(error, Error::InvalidOpts(_)), "{error:?}");
        Ok(())
    }

    #[test]
    fn channel_binding_rejects_mysql() -> crate::error::Result<()> {
        let opts = channel_binding_opts("1234");
        let mut handshake = Handshake::new(&opts, true, false)?;
        let mut buffer_set = BufferSet::new();
        handshake.step(&mut buffer_set)?;
        buffer_set.initial_handshake = initial_handshake_packet(SERVER_CAPABILITIES, 0);
        let error = check_err!(handshake.step(&mut buffer_set));
        check!(matches!(error, Error::IncompatibleServer(_)), "{error:?}");
        Ok(())
    }
}
