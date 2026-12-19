use std::ops::AsyncFnOnce;
use std::time::Duration;

use tokio::net::TcpStream;
#[cfg(unix)]
use tokio::net::UnixStream;
use tracing::instrument;
use zerocopy::{FromBytes, FromZeros, IntoBytes};

use crate::PreparedStatement;
use crate::buffer::BufferSet;
use crate::buffer_pool::PooledBufferSet;
use crate::conn_state::{ConnState, TRACK_CONN_STATE};
use crate::constant::CapabilityFlags;
use crate::error::{Error, Result};
use crate::object_id::next_object_id;
use crate::protocol::command::Action;
use crate::protocol::command::StateMachine;
use crate::protocol::command::bulk_exec::{BulkExec, BulkFlags, BulkParamsSet, write_bulk_execute};
use crate::protocol::command::merge_handler_error;
use crate::protocol::command::prepared::{
    CloseStatement, Exec, Prepare, write_close_statement, write_execute, write_prepare,
};
use crate::protocol::command::query::{Query, write_query};
use crate::protocol::command::utility::{
    DropHandler, FirstHandler, write_ping, write_quit, write_reset_connection,
};
use crate::protocol::connection::{Handshake, HandshakeAction, InitialHandshake};
use crate::protocol::packet::PacketHeader;
use crate::protocol::r#trait::{BinaryResultSetHandler, TextResultSetHandler, param::Params};
use crate::statement::{IntoStatement, Statement};
use crate::statement_cache::{StatementCache, StatementKey};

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
    query_timeout: Option<Duration>,
    pub(super) state: ConnState,
}

impl Conn {
    /// Create a new MySQL connection from connection options (async)
    pub async fn new<O: TryInto<crate::opts::Opts>>(opts: O) -> Result<Self>
    where
        Error: From<O::Error>,
    {
        let opts: crate::opts::Opts = opts.try_into()?;
        timeout(opts.client_timeout.connect, Self::connect(&opts)).await
    }

    async fn connect(opts: &crate::opts::Opts) -> Result<Self> {
        #[cfg(unix)]
        let stream = if let Some(socket_path) = &opts.socket {
            let stream = UnixStream::connect(socket_path).await?;
            Stream::unix(stream)
        } else {
            if opts.host.is_empty() {
                return Err(Error::InvalidOpts(
                    "Missing host in connection options".to_string(),
                ));
            }
            let addr = format!("{}:{}", opts.host, opts.port);
            let stream = TcpStream::connect(&addr).await?;
            stream.set_nodelay(opts.tcp_nodelay)?;
            opts.set_tcp_keepalive(&stream)?;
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
            let stream = TcpStream::connect(&addr).await?;
            stream.set_nodelay(opts.tcp_nodelay)?;
            opts.set_tcp_keepalive(&stream)?;
            Stream::tcp(stream)
        };

        Self::handshake(stream, opts).await
    }

    /// Create a new MySQL connection with an existing stream (async)
    pub async fn new_with_stream(stream: Stream, opts: &crate::opts::Opts) -> Result<Self> {
        timeout(opts.client_timeout.connect, Self::handshake(stream, opts)).await
    }

    async fn handshake(stream: Stream, opts: &crate::opts::Opts) -> Result<Self> {
        let mut conn_stream = stream;
        let mut buffer_set = opts.buffer_pool.get_buffer_set();

        #[cfg(feature = "tokio-tls")]
        let host = opts.host.clone();

        #[cfg(unix)]
        let is_secure_transport = matches!(conn_stream, Stream::Unix(_));
        #[cfg(not(unix))]
        let is_secure_transport = false;

        let mut handshake = Handshake::new(
            opts,
            cfg!(feature = "tokio-tls") && matches!(conn_stream, Stream::Tcp(_)),
            is_secure_transport,
        )?;

        loop {
            match handshake.step(&mut buffer_set)? {
                HandshakeAction::ReadPacket(buffer) => {
                    buffer.clear();
                    read_payload(&mut conn_stream, buffer).await?;
                }
                HandshakeAction::WritePacket { sequence_id } => {
                    write_handshake_payload(&mut conn_stream, &mut buffer_set, sequence_id).await?;
                    buffer_set.read_buffer.clear();
                    read_payload(&mut conn_stream, &mut buffer_set.read_buffer).await?;
                }
                #[cfg(feature = "tokio-tls")]
                HandshakeAction::UpgradeTls { sequence_id } => {
                    write_handshake_payload(&mut conn_stream, &mut buffer_set, sequence_id).await?;
                    let config = crate::tls::client_config(opts)?;
                    conn_stream = conn_stream.upgrade_to_tls(&host, config).await?;
                    if let Some(certificate_fingerprint) = conn_stream.certificate_fingerprint() {
                        handshake.set_certificate_fingerprint(certificate_fingerprint);
                    }
                }
                #[cfg(not(feature = "tokio-tls"))]
                HandshakeAction::UpgradeTls { .. } => {
                    return Err(Error::InvalidOpts(
                        "TLS requested but tokio-tls feature is not enabled".to_string(),
                    ));
                }
                HandshakeAction::Finished => break,
            }
        }

        let (initial_handshake, capability_flags, mariadb_capabilities) = handshake.finish()?;

        let mut conn = Self {
            stream: conn_stream,
            buffer_set,
            state: ConnState {
                db: opts.db.clone(),
                server_status: initial_handshake.status_flags,
                ..ConnState::default()
            },
            initial_handshake,
            capability_flags,
            mariadb_capabilities,
            in_transaction: false,
            is_broken: false,
            client_connection_id: next_object_id(),
            stmt_cache: StatementCache::new(opts.stmt_cache_size),
            query_timeout: opts.client_timeout.query,
        };

        // HandshakeResponse includes collation=utf8mb4_general_ci. `SET NAMES utf8mb4` resets the collation to the server default.
        let mut init_sql = format!("SET NAMES utf8mb4, {TRACK_CONN_STATE}");
        // Execute init command if specified
        if let Some(init_command) = &opts.init_command {
            init_sql.push_str("; ");
            init_sql.push_str(init_command);
        }
        conn.query_drop(&init_sql).await?;

        Ok(conn)
    }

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

    /// Get the server status flags
    pub fn status_flags(&self) -> crate::constant::ServerStatusFlags {
        self.state.server_status
    }

    /// Check if the connection is broken due to a previous I/O error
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

    pub(crate) fn set_in_transaction(&mut self, value: bool) {
        self.in_transaction = value;
    }

    /// Returns true if the connection is currently in a transaction
    pub fn in_transaction(&self) -> bool {
        self.in_transaction
    }

    /// Write a MySQL packet from write_buffer asynchronously, splitting it into 16MB chunks if necessary
    #[instrument(skip_all)]
    async fn write_payload(&mut self) -> Result<()> {
        let mut sequence_id = 0_u8;
        let mut buffer = self.buffer_set.write_buffer_mut().as_mut_slice();

        loop {
            let chunk_size = buffer[4..].len().min(0xFFFFFF);
            PacketHeader::mut_from_bytes(&mut buffer[0..4])?
                .encode_in_place(chunk_size, sequence_id);
            self.stream.write_all(&buffer[..4 + chunk_size]).await?;

            if chunk_size < 0xFFFFFF {
                break;
            }

            sequence_id = sequence_id.wrapping_add(1);
            buffer = &mut buffer[0xFFFFFF..];
        }
        self.stream.flush().await?;
        Ok(())
    }

    /// Prepare a statement and return the PreparedStatement (async)
    ///
    /// Returns `Ok(PreparedStatement)` on success.
    pub async fn prepare(&mut self, sql: &str) -> Result<PreparedStatement> {
        write_prepare(self.buffer_set.new_write_buffer(), sql);
        let mut prepare = Prepare::new(self.client_connection_id);
        self.drive(&mut prepare).await?;
        prepare.into_statement()
    }

    #[tracing::instrument(skip_all)]
    async fn read_column_definition_packets(&mut self, num_columns: usize) -> Result<u8> {
        let mut header = PacketHeader::new_zeroed();
        let out = &mut self.buffer_set.column_definition_buffer;
        out.clear();

        // For each column, write [4 bytes len][payload]
        for _ in 0..num_columns {
            self.stream.read_exact(header.as_mut_bytes()).await?;
            let length = header.length();
            out.extend((length as u32).to_ne_bytes());

            out.reserve(length);
            let spare = out.spare_capacity_mut();
            self.stream.read_buf_exact(&mut spare[..length]).await?;
            // SAFETY: read_buf_exact filled exactly `length` bytes
            unsafe {
                out.set_len(out.len() + length);
            }
        }

        Ok(header.sequence_id)
    }

    /// Send the request in the write buffer and drive a state machine to completion.
    async fn drive<S: StateMachine>(&mut self, state_machine: &mut S) -> Result<()> {
        timeout(self.query_timeout, self.drive_state_machine(state_machine)).await
    }

    async fn drive_state_machine<S: StateMachine>(&mut self, state_machine: &mut S) -> Result<()> {
        let mut guard = self.mark_broken_on_drop()?;
        let conn: &mut Self = &mut guard;
        conn.write_payload().await?;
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
                    let _ = read_payload(&mut conn.stream, buffer).await?;
                }
                Action::ReadColumnMetadata { num_columns } => {
                    conn.read_column_definition_packets(num_columns).await?;
                }
                Action::Finished => {
                    std::mem::DropGuard::dismiss(guard);
                    return Ok(());
                }
            }
        }
    }

    /// Execute a prepared statement with a result set handler (async)
    pub async fn exec<P, H>(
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
                self.exec_prepared(stmt, params, handler).await
            }
            Statement::Sql(sql) => {
                self.clear_stmt_cache_if_sql_mode_changed().await;
                if let Some((index, mut stmt)) =
                    self.stmt_cache.take(self.state.db.as_deref(), &sql)
                {
                    let result = self.exec_prepared(&mut stmt, params, handler).await;
                    self.stmt_cache.put_back(index, stmt);
                    return result;
                }
                let key = (self.state.db.clone(), sql.into_owned());
                let mut stmt = self.prepare(&key.1).await?;
                let result = self.exec_prepared(&mut stmt, params, handler).await;
                self.cache_statement(key, stmt).await;
                result
            }
        }
    }

    async fn exec_prepared<P, H>(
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
        let result = self.drive(&mut exec).await;
        merge_handler_error(result, exec.take_handler_error())
    }

    /// Execute a bulk prepared statement with a result set handler (async)
    pub async fn exec_bulk_insert_or_update<P, I, H>(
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
                self.exec_bulk_prepared(stmt, params, flags, handler).await
            }
            Statement::Sql(sql) => {
                self.clear_stmt_cache_if_sql_mode_changed().await;
                if let Some((index, mut stmt)) =
                    self.stmt_cache.take(self.state.db.as_deref(), &sql)
                {
                    let result = self
                        .exec_bulk_prepared(&mut stmt, params, flags, handler)
                        .await;
                    self.stmt_cache.put_back(index, stmt);
                    return result;
                }
                let key = (self.state.db.clone(), sql.into_owned());
                let mut stmt = self.prepare(&key.1).await?;
                let result = self
                    .exec_bulk_prepared(&mut stmt, params, flags, handler)
                    .await;
                self.cache_statement(key, stmt).await;
                result
            }
        }
    }

    async fn exec_bulk_prepared<P, I, H>(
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
            // Fallback to multiple exec for non-MariaDB servers
            for param in params {
                self.exec_prepared(stmt, param, handler).await?;
            }
            Ok(())
        } else {
            // Use MariaDB bulk execute protocol
            write_bulk_execute(self.buffer_set.new_write_buffer(), stmt.id(), params, flags)?;
            let cache_metadata = self
                .mariadb_capabilities
                .contains(crate::constant::MariadbCapabilityFlags::MARIADB_CLIENT_CACHE_METADATA);
            let mut bulk_exec = BulkExec::new(handler, stmt, cache_metadata);
            let result = self.drive(&mut bulk_exec).await;
            merge_handler_error(result, bulk_exec.take_handler_error())
        }
    }

    /// Execute a prepared statement and return only the first row, dropping the rest (async).
    pub async fn exec_first<Row, P>(
        &mut self,
        statement: impl IntoStatement,
        params: P,
    ) -> Result<Option<Row>>
    where
        Row: for<'buf> crate::raw::FromRow<'buf>,
        P: Params,
    {
        let mut handler = FirstHandler::<Row>::default();
        self.exec(statement, params, &mut handler).await?;
        Ok(handler.take())
    }

    /// Execute a prepared statement and discard all results (async)
    #[instrument(skip_all)]
    pub async fn exec_drop<P>(&mut self, statement: impl IntoStatement, params: P) -> Result<()>
    where
        P: Params,
    {
        self.exec(statement, params, &mut DropHandler::default())
            .await
    }

    /// Execute a prepared statement and collect all rows into a Vec (async).
    pub async fn exec_collect<Row, P>(
        &mut self,
        statement: impl IntoStatement,
        params: P,
    ) -> Result<Vec<Row>>
    where
        Row: for<'buf> crate::raw::FromRow<'buf>,
        P: Params,
    {
        let mut handler = crate::handler::CollectHandler::<Row>::default();
        self.exec(statement, params, &mut handler).await?;
        Ok(handler.into_rows())
    }

    /// Execute a prepared statement and call a closure for each row (async).
    ///
    /// The closure can return an error to stop iteration early.
    pub async fn exec_foreach<Row, P, F>(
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
        self.exec(statement, params, &mut handler).await
    }

    pub async fn close_statement(&mut self, stmt: PreparedStatement) -> Result<()> {
        stmt.check_client_connection_id(self.client_connection_id)?;
        write_close_statement(self.buffer_set.new_write_buffer(), stmt.id());
        self.drive(&mut CloseStatement).await
    }

    async fn clear_stmt_cache_if_sql_mode_changed(&mut self) {
        if std::mem::take(&mut self.state.sql_mode_changed) {
            for stmt in self.stmt_cache.drain() {
                let _ = self.close_statement(stmt).await;
            }
        }
    }

    async fn cache_statement(&mut self, key: StatementKey, stmt: PreparedStatement) {
        for evicted in self.stmt_cache.insert(key, stmt) {
            let _ = self.close_statement(evicted).await;
        }
    }

    /// Execute a text protocol SQL query (async)
    pub async fn query<H>(&mut self, sql: &str, handler: &mut H) -> Result<()>
    where
        H: TextResultSetHandler,
    {
        write_query(self.buffer_set.new_write_buffer(), sql);
        let mut query = Query::new(handler);
        let result = self.drive(&mut query).await;
        merge_handler_error(result, query.take_handler_error())
    }

    /// Execute a text protocol SQL query and discard all results (async)
    #[instrument(skip_all)]
    pub async fn query_drop(&mut self, sql: &str) -> Result<()> {
        self.query(sql, &mut DropHandler::default()).await
    }

    /// Send a ping to the server to check if the connection is alive (async)
    ///
    /// This sends a COM_PING command to the MySQL server and waits for an OK response.
    pub async fn ping(&mut self) -> Result<()> {
        write_ping(self.buffer_set.new_write_buffer());
        let mut handler = DropHandler::default();
        let mut query = Query::new(&mut handler);
        let result = self.drive(&mut query).await;
        merge_handler_error(result, query.take_handler_error())
    }

    /// Reset the connection to its initial state (async)
    pub async fn reset(&mut self) -> Result<()> {
        write_reset_connection(self.buffer_set.new_write_buffer());
        let mut handler = DropHandler::default();
        let mut query = Query::new(&mut handler);
        let result = self.drive(&mut query).await;
        merge_handler_error(result, query.take_handler_error())?;
        self.in_transaction = false;
        self.client_connection_id = next_object_id();
        self.stmt_cache.drain();
        self.query_drop(&format!("SET NAMES utf8mb4, {TRACK_CONN_STATE}"))
            .await
    }

    pub async fn close(mut self) -> Result<()> {
        if self.is_broken {
            return Err(Error::ConnectionBroken);
        }
        // SO_LINGER is off by default, so closing the socket returns immediately
        // and the OS sends the buffered COM_QUIT and the FIN afterwards.
        write_quit(self.buffer_set.new_write_buffer());
        timeout(self.query_timeout, self.write_payload()).await
    }

    /// Execute a closure within a transaction (async)
    ///
    /// # Errors
    /// Returns `Error::InvalidUsage` if called while already in a transaction
    pub async fn transaction<F, R>(&mut self, f: F) -> Result<R>
    where
        F: AsyncFnOnce(&mut Conn, super::transaction::Transaction) -> Result<R>,
    {
        if self.in_transaction {
            return Err(Error::InvalidUsage(
                "nested transactions are not supported".into(),
            ));
        }

        self.in_transaction = true;

        if let Err(err) = self.query_drop("BEGIN").await {
            self.in_transaction = false;
            return Err(err);
        }

        let tx = super::transaction::Transaction::new(self.connection_id());
        let mut guard = self.mark_broken_on_drop()?;
        let conn: &mut Self = &mut guard;
        let result = f(conn, tx).await;
        std::mem::DropGuard::dismiss(guard);

        // If no explicit commit/rollback was called, commit on Ok, rollback on Err
        if self.in_transaction {
            self.in_transaction = false;
            match &result {
                Ok(_) => self.query_drop("COMMIT").await?,
                Err(_) => {
                    let _ = self.query_drop("ROLLBACK").await;
                }
            }
        }

        result
    }
}

/// Read a complete MySQL payload asynchronously, concatenating packets if they span multiple 16MB chunks
/// Returns the sequence_id of the last packet read.
#[instrument(skip_all)]
async fn read_payload(reader: &mut Stream, buffer: &mut Vec<u8>) -> Result<u8> {
    let mut packet_header = PacketHeader::new_zeroed();

    buffer.clear();
    reader.read_exact(packet_header.as_mut_bytes()).await?;

    let length = packet_header.length();
    let mut sequence_id = packet_header.sequence_id;

    buffer.reserve(length);

    // read the first payload
    {
        let spare = buffer.spare_capacity_mut();
        reader.read_buf_exact(&mut spare[..length]).await?;
        // SAFETY: read_buf_exact filled exactly `length` bytes
        unsafe {
            buffer.set_len(length);
        }
    }

    let mut current_length = length;
    while current_length == 0xFFFFFF {
        reader.read_exact(packet_header.as_mut_bytes()).await?;

        current_length = packet_header.length();
        sequence_id = packet_header.sequence_id;

        buffer.reserve(current_length);
        let spare = buffer.spare_capacity_mut();
        reader.read_buf_exact(&mut spare[..current_length]).await?;
        // SAFETY: read_buf_exact filled exactly `current_length` bytes
        unsafe {
            buffer.set_len(buffer.len() + current_length);
        }
    }

    Ok(sequence_id)
}

async fn write_handshake_payload(
    stream: &mut Stream,
    buffer_set: &mut BufferSet,
    sequence_id: u8,
) -> Result<()> {
    let mut buffer = buffer_set.write_buffer_mut().as_mut_slice();
    let mut seq_id = sequence_id;

    loop {
        let chunk_size = buffer[4..].len().min(0xFFFFFF);
        PacketHeader::mut_from_bytes(&mut buffer[0..4])?.encode_in_place(chunk_size, seq_id);
        stream.write_all(&buffer[..4 + chunk_size]).await?;

        if chunk_size < 0xFFFFFF {
            break;
        }

        seq_id = seq_id.wrapping_add(1);
        buffer = &mut buffer[0xFFFFFF..];
    }
    stream.flush().await?;
    Ok(())
}

pub(crate) async fn timeout<T>(
    duration: Option<Duration>,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    let Some(duration) = duration else {
        return future.await;
    };
    match tokio::time::timeout(duration, future).await {
        Ok(result) => result,
        Err(_elapsed) => Err(Error::Timeout),
    }
}
