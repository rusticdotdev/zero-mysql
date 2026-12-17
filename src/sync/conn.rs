use crate::PreparedStatement;
use crate::buffer::BufferSet;
use crate::buffer_pool::PooledBufferSet;
use crate::conn_state::{ConnState, TRACK_CONN_STATE};
use crate::constant::CapabilityFlags;
use crate::error::{Error, Result};
use crate::nightly::unlikely;
use crate::object_id::next_object_id;
use crate::protocol::command::Action;
use crate::protocol::command::StateMachine;
use crate::protocol::command::bulk_exec::{BulkExec, BulkFlags, BulkParamsSet, write_bulk_execute};
use crate::protocol::command::merge_handler_error;
use crate::protocol::command::prepared::write_close_statement;
use crate::protocol::command::prepared::write_execute;
use crate::protocol::command::prepared::{CloseStatement, Exec};
use crate::protocol::command::prepared::{read_prepare_ok, write_prepare};
use crate::protocol::command::query::Query;
use crate::protocol::command::query::write_query;
use crate::protocol::command::utility::DropHandler;
use crate::protocol::command::utility::FirstHandler;
use crate::protocol::command::utility::write_ping;
use crate::protocol::command::utility::{write_quit, write_reset_connection};
use crate::protocol::connection::{Handshake, HandshakeAction, InitialHandshake};
use crate::protocol::packet::PacketHeader;
use crate::protocol::response::ErrPayloadBytes;
use crate::protocol::r#trait::{BinaryResultSetHandler, TextResultSetHandler, param::Params};
use crate::statement::{IntoStatement, Statement};
use crate::statement_cache::{StatementCache, StatementKey};
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use zerocopy::FromZeros;
use zerocopy::{FromBytes, IntoBytes};

use super::stream::Stream;

pub struct Conn {
    stream: Stream,
    buffer_set: PooledBufferSet,
    initial_handshake: InitialHandshake,
    capability_flags: CapabilityFlags,
    mariadb_capabilities: crate::constant::MariadbCapabilityFlags,
    in_transaction: bool,
    is_broken: bool,
    client_connection_id: u64,
    stmt_cache: StatementCache,
    pub(super) state: ConnState,
}

impl Drop for Conn {
    fn drop(&mut self) {
        if self.is_broken {
            return;
        }
        // SO_LINGER is off by default, so closing the socket returns immediately
        // and the OS sends the buffered COM_QUIT and the FIN afterwards.
        write_quit(self.buffer_set.new_write_buffer());
        let _ = self.write_payload();
    }
}

impl Conn {
    pub(crate) fn set_in_transaction(&mut self, value: bool) {
        self.in_transaction = value;
    }

    /// Returns true if the connection is currently in a transaction
    pub fn in_transaction(&self) -> bool {
        self.in_transaction
    }

    /// Create a new MySQL connection from connection options
    pub fn new<O: TryInto<crate::opts::Opts>>(opts: O) -> Result<Self>
    where
        Error: From<O::Error>,
    {
        let opts: crate::opts::Opts = opts.try_into()?;

        #[cfg(unix)]
        let stream = if let Some(socket_path) = &opts.socket {
            let stream = UnixStream::connect(socket_path)?;
            Stream::unix(stream)
        } else {
            if opts.host.is_empty() {
                return Err(Error::InvalidOpts(
                    "Missing host in connection options".to_string(),
                ));
            }
            let addr = format!("{}:{}", opts.host, opts.port);
            let stream = TcpStream::connect(&addr)?;
            stream.set_nodelay(opts.tcp_nodelay)?;
            Stream::tcp(stream)
        };

        #[cfg(not(unix))]
        let stream = {
            if opts.socket.is_some() {
                return Err(Error::InvalidOpts(
                    "Unix sockets are not supported on this platform".to_string(),
                ));
            }
            if opts.host.is_empty() {
                return Err(Error::InvalidOpts(
                    "Missing host in connection options".to_string(),
                ));
            }
            let addr = format!("{}:{}", opts.host, opts.port);
            let stream = TcpStream::connect(&addr)?;
            stream.set_nodelay(opts.tcp_nodelay)?;
            Stream::tcp(stream)
        };

        Self::new_with_stream(stream, &opts)
    }

    /// Create a new MySQL connection with an existing stream
    pub fn new_with_stream(stream: Stream, opts: &crate::opts::Opts) -> Result<Self> {
        let mut conn_stream = stream;
        let mut buffer_set = opts.buffer_pool.get_buffer_set();

        #[cfg(feature = "sync-tls")]
        let host = opts.host.clone();

        let mut handshake = Handshake::new(
            opts,
            cfg!(feature = "sync-tls") && matches!(conn_stream, Stream::Tcp(_)),
        )?;

        loop {
            match handshake.step(&mut buffer_set)? {
                HandshakeAction::ReadPacket(buffer) => {
                    buffer.clear();
                    read_payload(&mut conn_stream, buffer)?;
                }
                HandshakeAction::WritePacket { sequence_id } => {
                    write_handshake_payload(&mut conn_stream, &mut buffer_set, sequence_id)?;
                    buffer_set.read_buffer.clear();
                    read_payload(&mut conn_stream, &mut buffer_set.read_buffer)?;
                }
                #[cfg(feature = "sync-tls")]
                HandshakeAction::UpgradeTls { sequence_id } => {
                    write_handshake_payload(&mut conn_stream, &mut buffer_set, sequence_id)?;
                    let config = crate::tls::client_config(opts)?;
                    conn_stream = conn_stream.upgrade_to_tls(&host, config)?;
                    if let Some(certificate_fingerprint) = conn_stream.certificate_fingerprint() {
                        handshake.set_certificate_fingerprint(certificate_fingerprint);
                    }
                }
                #[cfg(not(feature = "sync-tls"))]
                HandshakeAction::UpgradeTls { .. } => {
                    return Err(Error::InvalidOpts(
                        "TLS requested but sync-tls feature is not enabled".to_string(),
                    ));
                }
                HandshakeAction::Finished => break,
            }
        }

        let (initial_handshake, capability_flags, mariadb_capabilities) = handshake.finish()?;

        let mut conn = Self {
            stream: conn_stream,
            buffer_set,
            initial_handshake,
            capability_flags,
            mariadb_capabilities,
            in_transaction: false,
            is_broken: false,
            client_connection_id: next_object_id(),
            stmt_cache: StatementCache::new(opts.stmt_cache_size),
            state: ConnState {
                db: opts.db.clone(),
            },
        };

        let mut init_sql = format!("SET {TRACK_CONN_STATE}");
        // Execute init command if specified
        if let Some(init_command) = &opts.init_command {
            init_sql.push_str("; ");
            init_sql.push_str(init_command);
        }
        conn.query_drop(&init_sql)?;

        Ok(conn)
    }

    /// Example: `"11.4.8-MariaDB"`
    pub fn server_version(&self) -> &[u8] {
        &self.buffer_set.initial_handshake[self.initial_handshake.server_version.clone()]
    }

    /// Get the negotiated capability flags
    pub fn capability_flags(&self) -> CapabilityFlags {
        self.capability_flags
    }

    /// Check if the server is MySQL (as opposed to MariaDB)
    pub fn is_mysql(&self) -> bool {
        self.capability_flags.is_mysql()
    }

    /// Check if the server is MariaDB (as opposed to MySQL)
    pub fn is_mariadb(&self) -> bool {
        self.capability_flags.is_mariadb()
    }

    /// Get the connection ID assigned by the server
    pub fn connection_id(&self) -> u64 {
        self.initial_handshake.connection_id as u64
    }

    /// Get the server status flags from the initial handshake
    pub fn status_flags(&self) -> crate::constant::ServerStatusFlags {
        self.initial_handshake.status_flags
    }

    /// Indicates if the connection is broken by errors
    ///
    /// This state is used by Pool to decide if this Conn can be reset and reused or dropped.
    pub fn is_broken(&self) -> bool {
        self.is_broken
    }

    fn mark_broken_on_drop<'a>(
        &'a mut self,
    ) -> Result<std::mem::DropGuard<&'a mut Self, impl FnOnce(&'a mut Self)>> {
        match self.is_broken {
            true => Err(Error::ConnectionBroken),
            false => Ok(std::mem::DropGuard::new(self, |conn: &'a mut Self| {
                conn.is_broken = true
            })),
        }
    }

    fn write_payload(&mut self) -> Result<()> {
        let mut sequence_id = 0_u8;
        let mut buffer = self.buffer_set.write_buffer_mut().as_mut_slice();

        loop {
            let chunk_size = buffer[4..].len().min(0xFFFFFF);
            PacketHeader::mut_from_bytes(&mut buffer[0..4])?
                .encode_in_place(chunk_size, sequence_id);
            self.stream.write_all(&buffer[..4 + chunk_size])?;

            if chunk_size < 0xFFFFFF {
                break;
            }

            sequence_id = sequence_id.wrapping_add(1);
            buffer = &mut buffer[0xFFFFFF..];
        }
        self.stream.flush()?;
        Ok(())
    }

    /// Returns `Ok(statement_id)` on success
    pub fn prepare(&mut self, sql: &str) -> Result<PreparedStatement> {
        use crate::protocol::command::ColumnDefinitions;

        self.buffer_set.read_buffer.clear();

        write_prepare(self.buffer_set.new_write_buffer(), sql);

        let mut guard = self.mark_broken_on_drop()?;
        let conn: &mut Self = &mut guard;
        conn.write_payload()?;
        let _ = read_payload(&mut conn.stream, &mut conn.buffer_set.read_buffer)?;

        if unlikely(
            !conn.buffer_set.read_buffer.is_empty() && conn.buffer_set.read_buffer[0] == 0xFF,
        ) {
            let error = Error::from(ErrPayloadBytes(&conn.buffer_set.read_buffer));
            if !error.is_connection_broken() {
                std::mem::DropGuard::dismiss(guard);
            }
            return Err(error);
        }

        let prepare_ok = read_prepare_ok(&conn.buffer_set.read_buffer)?;
        let statement_id = prepare_ok.statement_id();
        let num_params = prepare_ok.num_params();
        let num_columns = prepare_ok.num_columns();

        // Skip param definitions (we don't cache them)
        if num_params > 0 {
            for _ in 0..num_params {
                let _ = read_payload(&mut conn.stream, &mut conn.buffer_set.read_buffer)?;
            }
        }

        // Read and cache column definitions for MARIADB_CLIENT_CACHE_METADATA support
        let column_definitions = if num_columns > 0 {
            read_column_definition_packets(
                &mut conn.stream,
                &mut conn.buffer_set.column_definition_buffer,
                num_columns as usize,
            )?;
            Some(ColumnDefinitions::new(
                num_columns as usize,
                std::mem::take(&mut conn.buffer_set.column_definition_buffer),
            )?)
        } else {
            None
        };

        std::mem::DropGuard::dismiss(guard);
        let mut stmt = PreparedStatement::new(statement_id, num_params, self.client_connection_id);
        if let Some(col_defs) = column_definitions {
            stmt.set_column_definitions(col_defs);
        }
        Ok(stmt)
    }

    /// Send the request in the write buffer and drive a state machine to completion.
    fn drive<S: StateMachine>(&mut self, state_machine: &mut S) -> Result<()> {
        let mut guard = self.mark_broken_on_drop()?;
        let conn: &mut Self = &mut guard;
        conn.write_payload()?;
        loop {
            let action = match state_machine.step(&mut conn.buffer_set, &mut conn.state) {
                Ok(action) => action,
                Err(error) => {
                    if !error.is_connection_broken() {
                        std::mem::DropGuard::dismiss(guard);
                    }
                    return Err(error);
                }
            };
            match action {
                Action::NeedPacket(buffer) => {
                    buffer.clear();
                    let _ = read_payload(&mut conn.stream, buffer)?;
                }
                Action::ReadColumnMetadata { num_columns } => {
                    read_column_definition_packets(
                        &mut conn.stream,
                        &mut conn.buffer_set.column_definition_buffer,
                        num_columns,
                    )?;
                }
                Action::Finished => {
                    std::mem::DropGuard::dismiss(guard);
                    return Ok(());
                }
            }
        }
    }

    /// Executes a prepared statement with parameters.
    ///
    /// This is the most general version of exec_*() methods.
    pub fn exec<P, H>(
        &mut self,
        statement: impl IntoStatement,
        params: P,
        handler: &mut H,
    ) -> Result<()>
    where
        P: Params,
        H: BinaryResultSetHandler,
    {
        match statement.into_statement() {
            Statement::Prepared(stmt) => {
                stmt.check_client_connection_id(self.client_connection_id)?;
                self.exec_prepared(stmt, params, handler)
            }
            Statement::Sql(sql) => {
                if let Some((index, mut stmt)) =
                    self.stmt_cache.take(self.state.db.as_deref(), &sql)
                {
                    let result = self.exec_prepared(&mut stmt, params, handler);
                    self.stmt_cache.put_back(index, stmt);
                    return result;
                }
                let key = (self.state.db.clone(), sql.into_owned());
                let mut stmt = self.prepare(&key.1)?;
                let result = self.exec_prepared(&mut stmt, params, handler);
                self.cache_statement(key, stmt);
                result
            }
        }
    }

    fn exec_prepared<P, H>(
        &mut self,
        stmt: &mut PreparedStatement,
        params: P,
        handler: &mut H,
    ) -> Result<()>
    where
        P: Params,
        H: BinaryResultSetHandler,
    {
        stmt.check_num_params(params.len())?;
        write_execute(self.buffer_set.new_write_buffer(), stmt.id(), params)?;
        let cache_metadata = self
            .mariadb_capabilities
            .contains(crate::constant::MariadbCapabilityFlags::MARIADB_CLIENT_CACHE_METADATA);
        let mut exec = Exec::new(handler, stmt, cache_metadata);
        let result = self.drive(&mut exec);
        merge_handler_error(result, exec.take_handler_error())
    }

    /// Execute a bulk prepared statement with a result set handler.
    ///
    /// On MariaDB, this sends all parameters in a single packet using the bulk command extension.
    /// On Oracle MySQL, this falls back to multiple `exec()` calls.
    pub fn exec_bulk_insert_or_update<P, I, H>(
        &mut self,
        statement: impl IntoStatement,
        params: P,
        flags: BulkFlags,
        handler: &mut H,
    ) -> Result<()>
    where
        P: BulkParamsSet + IntoIterator<Item = I>,
        I: Params,
        H: BinaryResultSetHandler,
    {
        match statement.into_statement() {
            Statement::Prepared(stmt) => {
                stmt.check_client_connection_id(self.client_connection_id)?;
                self.exec_bulk_prepared(stmt, params, flags, handler)
            }
            Statement::Sql(sql) => {
                if let Some((index, mut stmt)) =
                    self.stmt_cache.take(self.state.db.as_deref(), &sql)
                {
                    let result = self.exec_bulk_prepared(&mut stmt, params, flags, handler);
                    self.stmt_cache.put_back(index, stmt);
                    return result;
                }
                let key = (self.state.db.clone(), sql.into_owned());
                let mut stmt = self.prepare(&key.1)?;
                let result = self.exec_bulk_prepared(&mut stmt, params, flags, handler);
                self.cache_statement(key, stmt);
                result
            }
        }
    }

    fn exec_bulk_prepared<P, I, H>(
        &mut self,
        stmt: &mut PreparedStatement,
        params: P,
        flags: BulkFlags,
        handler: &mut H,
    ) -> Result<()>
    where
        P: BulkParamsSet + IntoIterator<Item = I>,
        I: Params,
        H: BinaryResultSetHandler,
    {
        if let Some(num_params) = params.num_params() {
            stmt.check_num_params(num_params)?;
        }
        if !self.is_mariadb() {
            // Fallback to multiple exec_drop for non-MariaDB servers
            for param in params {
                self.exec_prepared(stmt, param, &mut DropHandler::default())?;
            }
            Ok(())
        } else {
            // Use MariaDB bulk execute protocol
            write_bulk_execute(self.buffer_set.new_write_buffer(), stmt.id(), params, flags)?;
            let cache_metadata = self
                .mariadb_capabilities
                .contains(crate::constant::MariadbCapabilityFlags::MARIADB_CLIENT_CACHE_METADATA);
            let mut bulk_exec = BulkExec::new(handler, stmt, cache_metadata);
            let result = self.drive(&mut bulk_exec);
            merge_handler_error(result, bulk_exec.take_handler_error())
        }
    }

    /// Execute a prepared statement and return only the first row, dropping the rest.
    pub fn exec_first<Row, P>(
        &mut self,
        statement: impl IntoStatement,
        params: P,
    ) -> Result<Option<Row>>
    where
        Row: for<'buf> crate::raw::FromRow<'buf>,
        P: Params,
    {
        let mut handler = FirstHandler::<Row>::default();
        self.exec(statement, params, &mut handler)?;
        Ok(handler.take())
    }

    /// Execute a prepared statement and discard all results
    pub fn exec_drop<P>(&mut self, statement: impl IntoStatement, params: P) -> Result<()>
    where
        P: Params,
    {
        self.exec(statement, params, &mut DropHandler::default())
    }

    /// Execute a prepared statement and collect all rows into a Vec.
    pub fn exec_collect<Row, P>(
        &mut self,
        statement: impl IntoStatement,
        params: P,
    ) -> Result<Vec<Row>>
    where
        Row: for<'buf> crate::raw::FromRow<'buf>,
        P: Params,
    {
        let mut handler = crate::handler::CollectHandler::<Row>::default();
        self.exec(statement, params, &mut handler)?;
        Ok(handler.into_rows())
    }

    /// Execute a prepared statement and call a closure for each row.
    ///
    /// The closure can return an error to stop iteration early.
    pub fn exec_foreach<Row, P, F>(
        &mut self,
        statement: impl IntoStatement,
        params: P,
        f: F,
    ) -> Result<()>
    where
        Row: for<'buf> crate::raw::FromRow<'buf>,
        P: Params,
        F: FnMut(Row) -> Result<()>,
    {
        let mut handler = crate::handler::ForEachHandler::<Row, F>::new(f);
        self.exec(statement, params, &mut handler)
    }

    /// Execute a prepared statement and call a closure for each row using zero-copy decoding.
    ///
    /// Unlike `exec_foreach`, this method uses `RefFromRow` to decode rows as zero-copy
    /// references directly into the buffer. The closure receives a reference to the
    /// decoded struct.
    ///
    /// # Requirements
    ///
    /// - The row type must derive `RefFromRow`
    /// - The struct must have `#[repr(C, packed)]`
    /// - All fields must use fixed-size little-endian types (e.g., `I64LE`)
    /// - All columns must be `NOT NULL`
    ///
    /// # Example
    ///
    /// ```ignore
    /// use zero_mysql::ref_row::{RefFromRow, I64LE, I32LE};
    /// use zerocopy::{FromBytes, Immutable, KnownLayout};
    ///
    /// #[derive(FromBytes, KnownLayout, Immutable, RefFromRow)]
    /// #[repr(C, packed)]
    /// struct UserStats {
    ///     user_id: I64LE,
    ///     login_count: I32LE,
    /// }
    ///
    /// conn.exec_foreach_ref::<UserStats, _, _>(&mut stmt, (), |row| {
    ///     println!("user_id: {}", row.user_id.get());
    ///     Ok(())
    /// })?;
    /// ```
    pub fn exec_foreach_ref<Row, P, F>(
        &mut self,
        statement: impl IntoStatement,
        params: P,
        f: F,
    ) -> Result<()>
    where
        Row: for<'buf> crate::ref_row::RefFromRow<'buf>,
        P: Params,
        F: for<'buf> FnMut(&'buf Row) -> Result<()>,
    {
        let mut handler = crate::handler::ForEachRefHandler::<Row, F>::new(f);
        self.exec(statement, params, &mut handler)
    }

    pub fn close_statement(&mut self, stmt: PreparedStatement) -> Result<()> {
        stmt.check_client_connection_id(self.client_connection_id)?;
        write_close_statement(self.buffer_set.new_write_buffer(), stmt.id());
        self.drive(&mut CloseStatement)
    }

    fn cache_statement(&mut self, key: StatementKey, stmt: PreparedStatement) {
        for evicted in self.stmt_cache.insert(key, stmt) {
            let _ = self.close_statement(evicted);
        }
    }

    /// Execute a text protocol SQL query
    pub fn query<H>(&mut self, sql: &str, handler: &mut H) -> Result<()>
    where
        H: TextResultSetHandler,
    {
        write_query(self.buffer_set.new_write_buffer(), sql);
        let mut query = Query::new(handler);
        let result = self.drive(&mut query);
        merge_handler_error(result, query.take_handler_error())
    }

    /// Execute a text protocol SQL query and discard the result
    pub fn query_drop(&mut self, sql: &str) -> Result<()> {
        self.query(sql, &mut DropHandler::default())
    }

    /// Send a ping to the server to check if the connection is alive
    ///
    /// This sends a COM_PING command to the MySQL server and waits for an OK response.
    pub fn ping(&mut self) -> Result<()> {
        write_ping(self.buffer_set.new_write_buffer());
        let mut handler = DropHandler::default();
        let mut query = Query::new(&mut handler);
        let result = self.drive(&mut query);
        merge_handler_error(result, query.take_handler_error())
    }

    /// Reset the connection to its initial state
    ///
    /// `COM_RESET_CONNECTION` resets the following:
    /// - active transaction (rolled back)
    /// - session system variables, including `autocommit` and the character set
    /// - user variables
    /// - prepared statements
    /// - temporary tables
    /// - table locks
    /// - locks acquired with `GET_LOCK()`
    /// - open `HANDLER`s
    /// - `LAST_INSERT_ID()`
    ///
    /// Does not reset:
    /// - current database (`USE [db]`)
    /// - role activated with `SET ROLE`
    /// - connection ID
    pub fn reset(&mut self) -> Result<()> {
        write_reset_connection(self.buffer_set.new_write_buffer());
        let mut handler = DropHandler::default();
        let mut query = Query::new(&mut handler);
        let result = self.drive(&mut query);
        merge_handler_error(result, query.take_handler_error())?;
        self.in_transaction = false;
        self.client_connection_id = next_object_id();
        self.stmt_cache.drain();
        self.query_drop(&format!("SET NAMES utf8mb4, {TRACK_CONN_STATE}"))
    }

    /// Execute a closure within a transaction
    ///
    /// # Errors
    /// Returns `Error::InvalidUsage` if called while already in a transaction
    pub fn transaction<F, R>(&mut self, f: F) -> Result<R>
    where
        F: FnOnce(&mut Conn, super::transaction::Transaction) -> Result<R>,
    {
        if self.in_transaction {
            return Err(Error::InvalidUsage(
                "nested transactions are not supported".into(),
            ));
        }

        self.in_transaction = true;

        if let Err(e) = self.query_drop("BEGIN") {
            self.in_transaction = false;
            return Err(e);
        }

        let tx = super::transaction::Transaction::new(self.connection_id());
        let result = f(self, tx);

        // If no explicit commit/rollback was called, commit on Ok, rollback on Err
        if self.in_transaction {
            self.in_transaction = false;
            match &result {
                Ok(_) => self.query_drop("COMMIT")?,
                Err(_) => {
                    let _ = self.query_drop("ROLLBACK");
                }
            }
        }

        result
    }
}

/// Read a complete MySQL payload, concatenating payloads if they span multiple 16MB chunks
/// Returns the sequence_id of the last packet read.
fn read_payload(reader: &mut Stream, buffer: &mut Vec<u8>) -> Result<u8> {
    buffer.clear();

    let mut header = PacketHeader::new_zeroed();
    reader.read_exact(header.as_mut_bytes())?;

    let length = header.length();
    let mut sequence_id = header.sequence_id;

    buffer.reserve(length);

    {
        let spare = buffer.spare_capacity_mut();
        reader.read_buf_exact(&mut spare[..length])?;
        // SAFETY: read_buf_exact filled exactly `length` bytes
        unsafe {
            buffer.set_len(length);
        }
    }

    let mut current_length = length;
    while current_length == 0xFFFFFF {
        reader.read_exact(header.as_mut_bytes())?;

        current_length = header.length();
        sequence_id = header.sequence_id;

        buffer.reserve(current_length);
        let spare = buffer.spare_capacity_mut();
        reader.read_buf_exact(&mut spare[..current_length])?;
        // SAFETY: read_buf_exact filled exactly `current_length` bytes
        unsafe {
            buffer.set_len(buffer.len() + current_length);
        }
    }

    Ok(sequence_id)
}

fn read_column_definition_packets(
    reader: &mut Stream,
    out: &mut Vec<u8>,
    num_columns: usize,
) -> Result<u8> {
    out.clear();
    let mut header = PacketHeader::new_zeroed();

    // For each column, write [4 bytes len][payload]
    for _ in 0..num_columns {
        reader.read_exact(header.as_mut_bytes())?;
        let length = header.length();
        out.extend((length as u32).to_ne_bytes());

        out.reserve(length);
        let spare = out.spare_capacity_mut();
        reader.read_buf_exact(&mut spare[..length])?;
        // SAFETY: read_buf_exact filled exactly `length` bytes
        unsafe {
            out.set_len(out.len() + length);
        }
    }

    Ok(header.sequence_id)
}

fn write_handshake_payload(
    stream: &mut Stream,
    buffer_set: &mut BufferSet,
    sequence_id: u8,
) -> Result<()> {
    let mut buffer = buffer_set.write_buffer_mut().as_mut_slice();
    let mut seq_id = sequence_id;

    loop {
        let chunk_size = buffer[4..].len().min(0xFFFFFF);
        PacketHeader::mut_from_bytes(&mut buffer[0..4])?.encode_in_place(chunk_size, seq_id);
        stream.write_all(&buffer[..4 + chunk_size])?;

        if chunk_size < 0xFFFFFF {
            break;
        }

        seq_id = seq_id.wrapping_add(1);
        buffer = &mut buffer[0xFFFFFF..];
    }
    stream.flush()?;
    Ok(())
}
