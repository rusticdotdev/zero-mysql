# Changelog

## [v0.8.0](https://github.com/rusticdotdev/zero-mysql/compare/v0.7.0...v0.8.0) - 2026-12-19

### <!-- 0 -->New features
- [**breaking**] retry connecting with backoff in the sync Pool::get
- ping at most two idle connections and retry connecting in Pool::get
- [**breaking**] add client timeout options
- [**breaking**] accept SQL in exec methods and cache prepared statements
- add Conn::close_statement
- [**breaking**] replace TlsMode variants with Insecure, Pki, MariaDbChannelBinding and MariaDbHardened
- [**breaking**] add Opts::password_fn
- add BufferPool::soft_buffer_cap

### <!-- 1 -->Bug fixes
- [**breaking**] reject sql_mode changes outside init_command
- never negotiate CLIENT_COMPRESS or CLIENT_LOCAL_FILES
- accept repeated AuthSwitchRequests and unterminated plugin data
- mark the connection broken when a transaction closure is cancelled or panics
- pass the handler to each exec in the MySQL bulk fallback
- send the cleartext password in caching_sha2_password full authentication over a Unix socket
- stop retrying in the sync Pool::get after client_timeout.pool_get
- parse ERR packets without SQLSTATE
- encrypt the password with the AuthSwitchRequest scramble
- send an empty auth response for an empty password
- discard pooled connections whose database cannot be restored
- [**breaking**] reject session charsets other than utf8mb4
- send COM_QUIT when closing connections
- read all result sets of a bulk execution
- [**breaking**] restore the whole session after connection reset
- restore utf8mb4 and rerun init_command after connection reset
- read text rows whose first column is 16 MiB or larger instead of treating them as EOF
- [**breaking**] reject pool_max_concurrency=0 and accept pool_max_idle_conn=0
- respect pool_reset_conn in the compio pool
- reject years MySQL cannot represent instead of sending year 0
- MaybeUninit memory leak in #[derive(FromRow)]
- [**breaking**] reject prepared statements from another connection and wrong parameter counts
- strip brackets from IPv6 hosts in URLs
- return decode errors from exec_first
- [**breaking**] remove upgrade_to_unix_socket
- reject NUL bytes in user, db and password
- return server errors from ping and reset
- [**breaking**] keep the connection usable after decode, closure and server errors
- mark the connection broken when an operation stops mid-response

### <!-- 2 -->Performance
- skip USE on reset if the database is unchanged

### <!-- 3 -->Documentation
- update README.md
- remove a redundant comment in Query
- move wire protocol link to user guide references

### <!-- 9 -->Other
- refactor: compute the auth response for both handshake packets in one function
- refactor: drive COM_STMT_PREPARE with a Prepare state machine
- test: propagate errors instead of unwrapping in the RSA auth switch test
- refactor: restore Opts in the pool instead of Conn::reset
- refactor: return handler errors from every command
- [**breaking**] refactor!: classify Error by the nature of the failure
- [**breaking**] refactor!: drive every state machine through one Conn::drive

## [v0.7.0](https://github.com/rusticdotdev/zero-mysql/compare/v0.6.0...v0.7.0) - 2026-11-21

### Breaking Changes
- [**breaking**] replace the `with-chrono` feature with `with-jiff`
- [**breaking**] replace `Opts::tls` with `Opts::tls_mode`
- 
### <!-- 0 -->New features
- add Opts::tls_config for custom rustls 

### <!-- 1 -->Bug fixes
- release the sync pool permit when connecting fails
- make the compio pool safe to drop without a runtime and limit it
- make #[derive(RefFromRow)] compile and check every column
- [**breaking**] replace native-tls with rustls and native root certificates
- require CLIENT_CONNECT_WITH_DB when a database is set
- accept unknown MariaDB capability bits from the server
- [**breaking**] decide TLS support per driver in Handshake
- percent-decode the user, password and database in connection URLs
- stop capping tracing levels in applications that depend on the crate
- map more MySQL error codes to Diesel error kinds
- drop the misleading authentication-plugin wording from Error::Unsupported
- hold the tokio pool permit until the connection reset finishes

### <!-- 9 -->Other
- refactor: verify TLS certificates with rustls-platform-verifier
- refactor: use tokio's semaphore in the compio pool instead of async-lock

## [v0.6.0](https://github.com/elbaro/zero-mysql/compare/v0.5.1...v0.6.0) - 2026-04-11

### <!-- 1 -->Bug fixes
- replace rsa crate with aws-lc-rs (RUSTSEC-2023-0071) ([#29](https://github.com/elbaro/zero-mysql/pull/29))

### <!-- 9 -->Other
- [**breaking**] infra!: update breaking dependencies ([#30](https://github.com/elbaro/zero-mysql/pull/30))
- tidy: unify renovate.json formatting across repos
- infra: disable Renovate dependency dashboard
- infra: run security audit on main push and PRs, not every branch push
- infra: update Rust crate tokio to v1.51.1 ([#38](https://github.com/elbaro/zero-mysql/pull/38))
- infra: update Rust crate tokio to v1.51.0 ([#37](https://github.com/elbaro/zero-mysql/pull/37))
- infra: update Rust crate mysql_async to v0.36.2 ([#36](https://github.com/elbaro/zero-mysql/pull/36))
- infra: update Rust crate zerocopy to v0.8.48 ([#35](https://github.com/elbaro/zero-mysql/pull/35))
- infra: update Rust crate rust_decimal to v1.41.0 ([#34](https://github.com/elbaro/zero-mysql/pull/34))
- infra: update Rust crate uuid to v1.23.0 ([#33](https://github.com/elbaro/zero-mysql/pull/33))
- infra: update non-breaking dependencies ([#32](https://github.com/elbaro/zero-mysql/pull/32))
- infra: update Rust crate zerocopy to v0.8.46 ([#31](https://github.com/elbaro/zero-mysql/pull/31))
- [**breaking**] infra!: update breaking dependencies ([#25](https://github.com/elbaro/zero-mysql/pull/25))
- infra: update non-breaking dependencies ([#28](https://github.com/elbaro/zero-mysql/pull/28))
- infra: enable platform automerge and remove schedule restriction
- infra: disable Renovate platformAutomerge
- tidy: move unwrap/expect clippy lints from Cargo.toml to lib.rs

## [v0.5.1](https://github.com/elbaro/zero-mysql/compare/v0.5.0...v0.5.1) - 2026-03-02

### <!-- 1 -->Bug fixes
- move separateMajorMinor to top-level config

### <!-- 9 -->Other
- infra: allow empty password in ci
- infra: change mariadb-12.3 to 12.3-rc
- tidy: replace panicking assertions with fallible check macros ([#26](https://github.com/elbaro/zero-mysql/pull/26))
- tidy: relax clippy lints, add clippy.toml, simplify const
- tidy: fix all clippy warnings with infallible conversions
- tidy: sync clippy lint set with zero-postgres
- infra: update Rust crate zerocopy to v0.8.40 ([#24](https://github.com/elbaro/zero-mysql/pull/24))
- infra: fix mariadb tests by adding MARIADB_ env vars
- infra: add multi-backend DB compatibility matrix to CI
- tidy: remove redundant test_ prefix from test functions
- tidy: use std::io::Error::other and fix redundant closures
- infra: grant checks:write permission to security audit
- infra: tune renovate config and normalize dep ranges
- infra: fix renovate hourly limit and branch splitting
- infra: group renovate PRs by breaking changes
- infra: configure renovate
- infra: add compile_fail doc tests for RefFromRow

## [v0.5.0](https://github.com/elbaro/zero-mysql/compare/v0.4.1...v0.5.0) - 2026-02-26

### <!-- 0 -->New features
- support caching_sha2_password authentication (MySQL 8.0+)
- compio, diesel
- zerocopy exec_foreach_ref

### <!-- 3 -->Documentation
- add feature flags

### <!-- 9 -->Other
- infra: fix typing in test
- infra: fix README.md title header
- release: zero-mysql-derive v0.2.0
- tidy: clippy
- infra: fix release PR body for multi-packages
- infra: fix release-plz for multi packages
- infra: fix release-plz config
- tidy: cleanup tracy_* examples
- [**breaking**] tidy!: rename feature flags
- [**breaking**] tidy!: rename FromRawRow to FromRow

## [v0.4.1](https://github.com/elbaro/zero-mysql/compare/v0.4.0...v0.4.1) - 2026-01-21

### <!-- 0 -->New features
- support [T], Vec<T> as params
- add support for common external crate types

### <!-- 3 -->Documentation
- revise datatype page
- add data type conversion

## [v0.4.0](https://github.com/elbaro/zero-mysql/compare/v0.3.1...v0.4.0) - 2026-01-11

### <!-- 1 -->Bug fixes
- [**breaking**] fix async closure API

### <!-- 3 -->Documentation
- simplification
- bulk command
- don't hard-code package version

## [v0.3.1](https://github.com/elbaro/zero-mysql/compare/v0.3.0...v0.3.1) - 2026-01-10

### <!-- 0 -->New features
- compiles on stable

## [v0.3.0](https://github.com/elbaro/zero-mysql/compare/v0.2.1...v0.3.0) - 2026-01-10

### <!-- 0 -->New features
- #[derive(FromRow)]
- exec_foreach() which is useful for mapping tuples to structs

### <!-- 1 -->Bug fixes
- [**breaking**] exec_foreach closure can return Result
- point derive changelog to root CHANGELOG.md
- wrong release-plz config
- wrong release-plz config
- runs audit-check only on Cargo.* changes

### <!-- 3 -->Documentation
- remove api reference
- no API Reference
- explain mapping rows to structs
- clean up README
- link to docs.rs for connection options
- add mdbook and documentation links
- typos
- add tls feature flags

### <!-- 9 -->Other
- tidy: rename _typos.toml to typos.toml
- infra: add mdbook GitHub Pages workflow

## [v0.2.1](https://github.com/elbaro/zero-mysql/compare/v0.2.0...v0.2.1) - 2025-12-29

### <!-- 1 -->Bug fixes
- add rust-toolchain.toml to force nightly
- gate unix socket code behind cfg(unix)

## [v0.2.0](https://github.com/elbaro/zero-mysql/compare/v0.1.1...v0.2.0) - 2025-12-29

### <!-- 9 -->Other
- [**breaking**] tidy!: rename exec_bulk to exec_bulk_insert_or_update
- infra: remove reqray
- infra: release-plz config
- infra: fix release.yml
- infra: change release PR title
- infra: merge test/coverage steps
- infra: trusted publishing
- infra: setup release-plz
- ci
