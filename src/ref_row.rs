//! Zero-copy row decoding for fixed-size types.
//!
//! This module provides traits and types for zero-copy decoding of database rows
//! where all fields have fixed wire sizes. This is useful for high-performance
//! scenarios where avoiding allocations is critical.
//!
//! # Requirements
//!
//! - The struct derives `zerocopy::{FromBytes, KnownLayout, Immutable}` alongside `RefFromRow`
//! - All struct fields must implement `RefFromRawValue`
//! - All columns must be `NOT NULL` (no `Option<T>` support)
//! - Struct must use `#[repr(C, packed)]` for predictable layout
//! - Fields must use endian-aware types (e.g., `I64LE` instead of `i64`)

use zerocopy::{FromBytes, Immutable, KnownLayout};

use crate::constant::{ColumnFlags, ColumnType};
use crate::error::{Error, Result};
use crate::protocol::BinaryRowPayload;
use crate::protocol::command::ColumnDefinition;

/// Trait for types that can be a field of a `RefFromRow` struct.
///
/// Native integer types like `i64` are NOT implemented because
/// MySQL uses little-endian encoding, which differs from native byte order on
/// big-endian platforms.
///
/// Use zerocopy's little-endian types instead:
/// - `zerocopy::little_endian::I16` instead of `i16`
/// - `zerocopy::little_endian::I32` instead of `i32`
/// - `zerocopy::little_endian::I64` instead of `i64`
/// - etc.
pub trait RefFromRawValue {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()>;
}

// Single-byte types are endian-agnostic
impl RefFromRawValue for i8 {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()> {
        verify_integer_column::<Self>(col, &[ColumnType::MYSQL_TYPE_TINY], false)
    }
}
impl RefFromRawValue for u8 {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()> {
        verify_integer_column::<Self>(col, &[ColumnType::MYSQL_TYPE_TINY], true)
    }
}

// Little-endian integer types (MySQL wire format)
impl RefFromRawValue for zerocopy::little_endian::I16 {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()> {
        verify_integer_column::<Self>(col, &[ColumnType::MYSQL_TYPE_SHORT], false)
    }
}
impl RefFromRawValue for zerocopy::little_endian::U16 {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()> {
        verify_integer_column::<Self>(
            col,
            &[ColumnType::MYSQL_TYPE_SHORT, ColumnType::MYSQL_TYPE_YEAR],
            true,
        )
    }
}
impl RefFromRawValue for zerocopy::little_endian::I32 {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()> {
        verify_integer_column::<Self>(
            col,
            &[ColumnType::MYSQL_TYPE_INT24, ColumnType::MYSQL_TYPE_LONG],
            false,
        )
    }
}
impl RefFromRawValue for zerocopy::little_endian::U32 {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()> {
        verify_integer_column::<Self>(
            col,
            &[ColumnType::MYSQL_TYPE_INT24, ColumnType::MYSQL_TYPE_LONG],
            true,
        )
    }
}
impl RefFromRawValue for zerocopy::little_endian::I64 {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()> {
        verify_integer_column::<Self>(col, &[ColumnType::MYSQL_TYPE_LONGLONG], false)
    }
}
impl RefFromRawValue for zerocopy::little_endian::U64 {
    fn verify(col: &ColumnDefinition<'_>) -> Result<()> {
        verify_integer_column::<Self>(col, &[ColumnType::MYSQL_TYPE_LONGLONG], true)
    }
}

fn verify_integer_column<T>(
    col: &ColumnDefinition<'_>,
    column_types: &[ColumnType],
    is_unsigned: bool,
) -> Result<()> {
    let column_type = col.tail.column_type()?;
    let is_column_unsigned = col.tail.flags()?.contains(ColumnFlags::UNSIGNED_FLAG);
    if column_types.contains(&column_type) && is_column_unsigned == is_unsigned {
        return Ok(());
    }
    Err(Error::Decode(format!(
        "RefFromRow: cannot read column {} of type {column_type:?}{} as {}",
        String::from_utf8_lossy(col.name_alias),
        if is_column_unsigned { " UNSIGNED" } else { "" },
        std::any::type_name::<T>()
    )))
}

// Re-export little-endian types for convenience
pub use zerocopy::little_endian::{
    I16 as I16LE, I32 as I32LE, I64 as I64LE, U16 as U16LE, U32 as U32LE, U64 as U64LE,
};

/// Trait for zero-copy decoding of a row into a fixed-size struct.
///
/// Unlike `FromRow`, this trait returns a reference directly into the buffer
/// without any copying or allocation. This requires:
///
/// 1. All fields implement `RefFromRawValue`
/// 2. No NULL values (columns must be `NOT NULL`)
/// 3. Struct has `#[repr(C, packed)]` layout
/// 4. Struct derives `zerocopy::{FromBytes, KnownLayout, Immutable}`
///
/// # Example
///
/// ```
/// use zero_mysql::ref_row::{I32LE, I64LE};
/// use zero_mysql_derive::RefFromRow;
/// use zerocopy::{FromBytes, Immutable, KnownLayout};
///
/// #[derive(FromBytes, KnownLayout, Immutable, RefFromRow)]
/// #[repr(C, packed)]
/// struct UserStats {
///     user_id: I64LE,
///     login_count: I32LE,
/// }
/// ```
///
/// # Compile-fail tests
///
/// Missing zerocopy derives:
/// ```compile_fail,E0277
/// use zero_mysql::ref_row::I32LE;
/// use zero_mysql_derive::RefFromRow;
///
/// #[derive(RefFromRow)]
/// #[repr(C, packed)]
/// struct Invalid {
///     value: I32LE,
/// }
/// ```
///
/// Missing `#[repr(C, packed)]`:
/// ```compile_fail
/// use zero_mysql::ref_row::I32LE;
/// use zero_mysql_derive::RefFromRow;
/// use zerocopy::{FromBytes, Immutable, KnownLayout};
///
/// #[derive(FromBytes, KnownLayout, Immutable, RefFromRow)]
/// struct Invalid {
///     value: I32LE,
/// }
/// ```
///
/// Native integer types (must use little-endian wrappers):
/// ```compile_fail,E0277
/// use zero_mysql_derive::RefFromRow;
/// use zerocopy::{FromBytes, Immutable, KnownLayout};
///
/// #[derive(FromBytes, KnownLayout, Immutable, RefFromRow)]
/// #[repr(C, packed)]
/// struct Invalid {
///     value: i64,
/// }
/// ```
pub trait RefFromRow<'buf>: Sized {
    /// # Errors
    ///
    /// Returns an error if:
    /// - The column count doesn't match the field count
    /// - Any column's name is not the name of the field at its position
    /// - Any column cannot be read as its field's type
    fn verify(cols: &[ColumnDefinition<'_>]) -> Result<()>;

    /// Decode a row as a zero-copy reference.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - Any column is NULL (RefFromRow doesn't support NULL)
    /// - The row's size doesn't match the struct's size
    fn ref_from_row(row: BinaryRowPayload<'buf>) -> Result<&'buf Self>;
}

#[doc(hidden)]
pub fn column_count_error(expected: usize, actual: usize) -> Error {
    Error::Decode(format!(
        "RefFromRow expects {expected} columns, got {actual}"
    ))
}

#[doc(hidden)]
pub fn verify_column_name(col: &ColumnDefinition<'_>, field_name: &str) -> Result<()> {
    if col.name_alias == field_name.as_bytes() {
        return Ok(());
    }
    Err(Error::Decode(format!(
        "RefFromRow: expected column {field_name}, got {}",
        String::from_utf8_lossy(col.name_alias)
    )))
}

#[doc(hidden)]
pub fn ref_from_binary_row<'buf, T>(row: BinaryRowPayload<'buf>) -> Result<&'buf T>
where
    T: FromBytes + KnownLayout + Immutable,
{
    let data = row.values();
    T::ref_from_bytes(data).map_err(|_size_error| {
        let null_bitmap = row.null_bitmap();
        match (0..row.num_columns()).find(|&index| null_bitmap.is_null(index)) {
            Some(index) => Error::Decode(format!("RefFromRow: column {index} is NULL")),
            None => Error::Decode(format!(
                "RefFromRow: row has {} bytes, expected {}",
                data.len(),
                size_of::<T>()
            )),
        }
    })
}
