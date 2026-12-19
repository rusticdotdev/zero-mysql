# zero-mysql

A high-performance MySQL client library for Rust.

[API Reference (docs.rs)](https://docs.rs/zero-mysql) | [User Guide](https://rusticdotdev.github.io/zero-mysql/)

Python binding: [pyro-mysql](https://github.com/rusticdotdev/pyro-mysql/)

## Feature Flags

- `derive` (default): `#[derive(FromRow)]` and `#[derive(RefFromRow)]` macros
- `diesel`: Diesel support (experimental)

Runtimes:
- `sync` (default): Synchronous API
- `sync-tls`: TLS support for synchronous API
- `tokio` (default): Asynchronous API
- `tokio-tls`: TLS support for tokio
- `compio`: asynchronous API using compio (experimental)
- `compio-tls`: TLS support for compio (experimental)

[External type supports](https://rusticdotdev.github.io/zero-mysql/datatype.html#feature-gated-types):
- `with-jiff` - Support [jiff](https://crates.io/crates/jiff) date/time types
- `with-time` - Support [time](https://crates.io/crates/time) date/time types
- `with-uuid` - Support [uuid](https://crates.io/crates/uuid) types
- `with-rust-decimal` - Support [rust_decimal](https://crates.io/crates/rust_decimal) types

## Perf Notes
- Prefer MariaDB to MySQL
- Prefer UnixSocket to TCP
- Use Conn.exec_bulk_insert_or_update to group 2~1000 `INSERT`s or `UPDATE`s
