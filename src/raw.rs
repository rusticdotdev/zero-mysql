//! Flexible decoding API for MySQL binary protocol values.
//!
//! This module provides traits for decoding MySQL values directly into target types
//! without intermediate `Value` allocation.

use crate::constant::{ColumnFlags, ColumnType};
use crate::error::{Error, Result, eyre};
use crate::protocol::BinaryRowPayload;
use crate::protocol::command::{ColumnDefinition, ColumnDefinitionTail};
use crate::protocol::primitive::*;
use crate::value::{Time8, Time12, Timestamp4, Timestamp7, Timestamp11, Value};
use simdutf8::basic::from_utf8;
use zerocopy::FromBytes;

/// MySQL binary charset number - indicates binary/non-text data
const BINARY_CHARSET: u16 = 63;

/// Trait for types that can be decoded from MySQL binary protocol values.
///
/// Each method corresponds to a MySQL wire format. Implementations should
/// return `Err` for unsupported conversions.
pub trait FromRawValue<'buf>: Sized {
    fn from_null() -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type NULL to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_i8(_v: i8) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type TINYINT (i8) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_i16(_v: i16) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type SMALLINT (i16) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_i32(_v: i32) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type INT (i32) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_i64(_v: i64) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type BIGINT (i64) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_u8(_v: u8) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type TINYINT UNSIGNED (u8) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_u16(_v: u16) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type SMALLINT UNSIGNED (u16) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_u32(_v: u32) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type INT UNSIGNED (u32) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_u64(_v: u64) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type BIGINT UNSIGNED (u64) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_float(_v: f32) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type FLOAT (f32) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_double(_v: f64) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type DOUBLE (f64) to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_bytes(_v: &'buf [u8]) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type BYTES to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_str(_v: &'buf [u8]) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type STRING to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_decimal(_v: &'buf [u8]) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type DECIMAL to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_date0() -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type DATE to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_date4(_v: &'buf Timestamp4) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type DATE to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_datetime0() -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type DATETIME to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_datetime4(_v: &'buf Timestamp4) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type DATETIME to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_datetime7(_v: &'buf Timestamp7) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type DATETIME to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_datetime11(_v: &'buf Timestamp11) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type DATETIME to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_time0() -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type TIME to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_time8(_v: &'buf Time8) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type TIME to {}",
            std::any::type_name::<Self>()
        )))
    }

    fn from_time12(_v: &'buf Time12) -> Result<Self> {
        Err(Error::Decode(format!(
            "Cannot decode MySQL type TIME to {}",
            std::any::type_name::<Self>()
        )))
    }
}

/// Parse a single value from binary data into target type `T`.
///
/// Returns the parsed value and remaining bytes.
pub fn parse_value<'buf, T: FromRawValue<'buf>>(
    col: &ColumnDefinitionTail,
    is_null: bool,
    data: &'buf [u8],
) -> Result<(T, &'buf [u8])> {
    if is_null {
        return Ok((T::from_null()?, data));
    }
    let is_unsigned = col.flags()?.contains(ColumnFlags::UNSIGNED_FLAG);
    let is_binary_charset = col.charset() == BINARY_CHARSET;

    match col.column_type()? {
        ColumnType::MYSQL_TYPE_NULL => Ok((T::from_null()?, data)),

        // Integer types
        ColumnType::MYSQL_TYPE_TINY => {
            let (val, rest) = read_int_1(data)?;
            let out = if is_unsigned {
                T::from_u8(val)?
            } else {
                T::from_i8(val as i8)?
            };
            Ok((out, rest))
        }

        ColumnType::MYSQL_TYPE_SHORT | ColumnType::MYSQL_TYPE_YEAR => {
            let (val, rest) = read_int_2(data)?;
            let out = if is_unsigned {
                T::from_u16(val)?
            } else {
                T::from_i16(val as i16)?
            };
            Ok((out, rest))
        }

        ColumnType::MYSQL_TYPE_INT24 | ColumnType::MYSQL_TYPE_LONG => {
            let (val, rest) = read_int_4(data)?;
            let out = if is_unsigned {
                T::from_u32(val)?
            } else {
                T::from_i32(val as i32)?
            };
            Ok((out, rest))
        }

        ColumnType::MYSQL_TYPE_LONGLONG => {
            let (val, rest) = read_int_8(data)?;
            let out = if is_unsigned {
                T::from_u64(val)?
            } else {
                T::from_i64(val as i64)?
            };
            Ok((out, rest))
        }

        // Floating point types
        ColumnType::MYSQL_TYPE_FLOAT => {
            let (val, rest) = read_int_4(data)?;
            Ok((T::from_float(f32::from_bits(val))?, rest))
        }

        ColumnType::MYSQL_TYPE_DOUBLE => {
            let (val, rest) = read_int_8(data)?;
            Ok((T::from_double(f64::from_bits(val))?, rest))
        }

        // DATE types
        ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE => {
            let (len, mut rest) = read_int_1(data)?;
            match len {
                0 => Ok((T::from_date0()?, rest)),
                4 => {
                    let ts = Timestamp4::ref_from_bytes(&rest[..4])?;
                    rest = &rest[4..];
                    Ok((T::from_date4(ts)?, rest))
                }
                _ => Err(Error::ProtocolBug(eyre!("invalid date length: {}", len))),
            }
        }

        // DATETIME/TIMESTAMP types
        ColumnType::MYSQL_TYPE_DATETIME
        | ColumnType::MYSQL_TYPE_TIMESTAMP
        | ColumnType::MYSQL_TYPE_TIMESTAMP2
        | ColumnType::MYSQL_TYPE_DATETIME2 => {
            let (len, rest) = read_int_1(data)?;
            match len {
                0 => Ok((T::from_datetime0()?, rest)),
                4 => {
                    let (chunk, tail) = rest
                        .split_first_chunk::<4>()
                        .ok_or_else(|| Error::ProtocolBug(eyre!("truncated datetime4")))?;
                    let ts = Timestamp4::ref_from_bytes(chunk)?;
                    Ok((T::from_datetime4(ts)?, tail))
                }
                7 => {
                    let (chunk, tail) = rest
                        .split_first_chunk::<7>()
                        .ok_or_else(|| Error::ProtocolBug(eyre!("truncated datetime7")))?;
                    let ts = Timestamp7::ref_from_bytes(chunk)?;
                    Ok((T::from_datetime7(ts)?, tail))
                }
                11 => {
                    let (chunk, tail) = rest
                        .split_first_chunk::<11>()
                        .ok_or_else(|| Error::ProtocolBug(eyre!("truncated datetime11")))?;
                    let ts = Timestamp11::ref_from_bytes(chunk)?;
                    Ok((T::from_datetime11(ts)?, tail))
                }
                _ => Err(Error::ProtocolBug(eyre!(
                    "invalid datetime length: {}",
                    len
                ))),
            }
        }

        // TIME types
        ColumnType::MYSQL_TYPE_TIME | ColumnType::MYSQL_TYPE_TIME2 => {
            let (len, rest) = read_int_1(data)?;
            match len {
                0 => Ok((T::from_time0()?, rest)),
                8 => {
                    let (chunk, tail) = rest
                        .split_first_chunk::<8>()
                        .ok_or_else(|| Error::ProtocolBug(eyre!("truncated time8")))?;
                    let time = Time8::ref_from_bytes(chunk)?;
                    Ok((T::from_time8(time)?, tail))
                }
                12 => {
                    let (chunk, tail) = rest
                        .split_first_chunk::<12>()
                        .ok_or_else(|| Error::ProtocolBug(eyre!("truncated time12")))?;
                    let time = Time12::ref_from_bytes(chunk)?;
                    Ok((T::from_time12(time)?, tail))
                }
                _ => Err(Error::ProtocolBug(eyre!("invalid time length: {}", len))),
            }
        }

        // DECIMAL types
        ColumnType::MYSQL_TYPE_DECIMAL | ColumnType::MYSQL_TYPE_NEWDECIMAL => {
            let (bytes, rest) = read_string_lenenc(data)?;
            Ok((T::from_decimal(bytes)?, rest))
        }

        // String and BLOB types
        ColumnType::MYSQL_TYPE_VARCHAR
        | ColumnType::MYSQL_TYPE_VAR_STRING
        | ColumnType::MYSQL_TYPE_STRING
        | ColumnType::MYSQL_TYPE_BLOB
        | ColumnType::MYSQL_TYPE_TINY_BLOB
        | ColumnType::MYSQL_TYPE_MEDIUM_BLOB
        | ColumnType::MYSQL_TYPE_LONG_BLOB
        | ColumnType::MYSQL_TYPE_GEOMETRY
        | ColumnType::MYSQL_TYPE_VECTOR
        | ColumnType::MYSQL_TYPE_ENUM
        | ColumnType::MYSQL_TYPE_SET
        | ColumnType::MYSQL_TYPE_BIT
        | ColumnType::MYSQL_TYPE_TYPED_ARRAY => {
            let (bytes, rest) = read_string_lenenc(data)?;
            let out = if is_binary_charset {
                T::from_bytes(bytes)?
            } else {
                T::from_str(bytes)?
            };
            Ok((out, rest))
        }

        // MySQL sends as a binary, Mariadb sends as a text, but the bytes are UTF8 in both cases
        ColumnType::MYSQL_TYPE_JSON => {
            let (bytes, rest) = read_string_lenenc(data)?;
            Ok((T::from_str(bytes)?, rest))
        }
    }
}

/// Skip a single value in binary data without parsing it.
///
/// Returns the remaining bytes after the skipped value.
pub fn skip_value<'buf>(
    col: &ColumnDefinitionTail,
    is_null: bool,
    data: &'buf [u8],
) -> Result<((), &'buf [u8])> {
    if is_null {
        return Ok(((), data));
    }

    match col.column_type()? {
        ColumnType::MYSQL_TYPE_NULL => Ok(((), data)),

        // Fixed-size integer types
        ColumnType::MYSQL_TYPE_TINY => Ok(((), &data[1..])),
        ColumnType::MYSQL_TYPE_SHORT | ColumnType::MYSQL_TYPE_YEAR => Ok(((), &data[2..])),
        ColumnType::MYSQL_TYPE_INT24
        | ColumnType::MYSQL_TYPE_LONG
        | ColumnType::MYSQL_TYPE_FLOAT => Ok(((), &data[4..])),
        ColumnType::MYSQL_TYPE_LONGLONG | ColumnType::MYSQL_TYPE_DOUBLE => Ok(((), &data[8..])),

        // Variable-length date/time types
        ColumnType::MYSQL_TYPE_DATE
        | ColumnType::MYSQL_TYPE_NEWDATE
        | ColumnType::MYSQL_TYPE_DATETIME
        | ColumnType::MYSQL_TYPE_TIMESTAMP
        | ColumnType::MYSQL_TYPE_TIMESTAMP2
        | ColumnType::MYSQL_TYPE_DATETIME2
        | ColumnType::MYSQL_TYPE_TIME
        | ColumnType::MYSQL_TYPE_TIME2 => {
            let (len, rest) = read_int_1(data)?;
            Ok(((), &rest[len as usize..]))
        }

        // Length-encoded string types
        ColumnType::MYSQL_TYPE_DECIMAL
        | ColumnType::MYSQL_TYPE_NEWDECIMAL
        | ColumnType::MYSQL_TYPE_VARCHAR
        | ColumnType::MYSQL_TYPE_VAR_STRING
        | ColumnType::MYSQL_TYPE_STRING
        | ColumnType::MYSQL_TYPE_BLOB
        | ColumnType::MYSQL_TYPE_TINY_BLOB
        | ColumnType::MYSQL_TYPE_MEDIUM_BLOB
        | ColumnType::MYSQL_TYPE_LONG_BLOB
        | ColumnType::MYSQL_TYPE_GEOMETRY
        | ColumnType::MYSQL_TYPE_VECTOR
        | ColumnType::MYSQL_TYPE_JSON
        | ColumnType::MYSQL_TYPE_ENUM
        | ColumnType::MYSQL_TYPE_SET
        | ColumnType::MYSQL_TYPE_BIT
        | ColumnType::MYSQL_TYPE_TYPED_ARRAY => {
            let (_, rest) = read_string_lenenc(data)?;
            Ok(((), rest))
        }
    }
}

/// Trait for types that can be decoded from a MySQL row.
pub trait FromRow<'buf>: Sized {
    fn from_row(cols: &[ColumnDefinition<'_>], row: BinaryRowPayload<'buf>) -> Result<Self>;
}

// ============================================================================
// FromRawValue implementations for Value<'a>
// ============================================================================

impl<'buf, 'value> FromRawValue<'buf> for Value<'value>
where
    'buf: 'value,
{
    fn from_null() -> Result<Self> {
        Ok(Value::Null)
    }

    fn from_i8(v: i8) -> Result<Self> {
        Ok(Value::SignedInt(v as i64))
    }

    fn from_i16(v: i16) -> Result<Self> {
        Ok(Value::SignedInt(v as i64))
    }

    fn from_i32(v: i32) -> Result<Self> {
        Ok(Value::SignedInt(v as i64))
    }

    fn from_i64(v: i64) -> Result<Self> {
        Ok(Value::SignedInt(v))
    }

    fn from_u8(v: u8) -> Result<Self> {
        Ok(Value::UnsignedInt(v as u64))
    }

    fn from_u16(v: u16) -> Result<Self> {
        Ok(Value::UnsignedInt(v as u64))
    }

    fn from_u32(v: u32) -> Result<Self> {
        Ok(Value::UnsignedInt(v as u64))
    }

    fn from_u64(v: u64) -> Result<Self> {
        Ok(Value::UnsignedInt(v))
    }

    fn from_float(v: f32) -> Result<Self> {
        Ok(Value::Float(v))
    }

    fn from_double(v: f64) -> Result<Self> {
        Ok(Value::Double(v))
    }

    fn from_bytes(v: &'buf [u8]) -> Result<Self> {
        Ok(Value::Byte(v))
    }

    fn from_str(v: &'buf [u8]) -> Result<Self> {
        Ok(Value::Byte(v))
    }

    fn from_decimal(v: &'buf [u8]) -> Result<Self> {
        Ok(Value::Byte(v))
    }

    fn from_date0() -> Result<Self> {
        Ok(Value::Date0)
    }

    fn from_date4(v: &'buf Timestamp4) -> Result<Self> {
        Ok(Value::Date4(v))
    }

    fn from_datetime0() -> Result<Self> {
        Ok(Value::Datetime0)
    }

    fn from_datetime4(v: &'buf Timestamp4) -> Result<Self> {
        Ok(Value::Datetime4(v))
    }

    fn from_datetime7(v: &'buf Timestamp7) -> Result<Self> {
        Ok(Value::Datetime7(v))
    }

    fn from_datetime11(v: &'buf Timestamp11) -> Result<Self> {
        Ok(Value::Datetime11(v))
    }

    fn from_time0() -> Result<Self> {
        Ok(Value::Time0)
    }

    fn from_time8(v: &'buf Time8) -> Result<Self> {
        Ok(Value::Time8(v))
    }

    fn from_time12(v: &'buf Time12) -> Result<Self> {
        Ok(Value::Time12(v))
    }
}

// ============================================================================
// FromRawValue implementations for primitive types
// ============================================================================

impl FromRawValue<'_> for i8 {
    fn from_i8(v: i8) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for i16 {
    fn from_i8(v: i8) -> Result<Self> {
        Ok(v as i16)
    }

    fn from_i16(v: i16) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for i32 {
    fn from_i8(v: i8) -> Result<Self> {
        Ok(v as i32)
    }

    fn from_i16(v: i16) -> Result<Self> {
        Ok(v as i32)
    }

    fn from_i32(v: i32) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for i64 {
    fn from_i8(v: i8) -> Result<Self> {
        Ok(v as i64)
    }

    fn from_i16(v: i16) -> Result<Self> {
        Ok(v as i64)
    }

    fn from_i32(v: i32) -> Result<Self> {
        Ok(v as i64)
    }

    fn from_i64(v: i64) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for bool {
    fn from_i8(v: i8) -> Result<Self> {
        Ok(v != 0)
    }

    fn from_u8(v: u8) -> Result<Self> {
        Ok(v != 0)
    }
}

impl FromRawValue<'_> for u8 {
    fn from_u8(v: u8) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for u16 {
    fn from_u8(v: u8) -> Result<Self> {
        Ok(v as u16)
    }

    fn from_u16(v: u16) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for u32 {
    fn from_u8(v: u8) -> Result<Self> {
        Ok(v as u32)
    }

    fn from_u16(v: u16) -> Result<Self> {
        Ok(v as u32)
    }

    fn from_u32(v: u32) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for u64 {
    fn from_u8(v: u8) -> Result<Self> {
        Ok(v as u64)
    }

    fn from_u16(v: u16) -> Result<Self> {
        Ok(v as u64)
    }

    fn from_u32(v: u32) -> Result<Self> {
        Ok(v as u64)
    }

    fn from_u64(v: u64) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for f32 {
    fn from_float(v: f32) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for f64 {
    fn from_double(v: f64) -> Result<Self> {
        Ok(v)
    }

    fn from_float(v: f32) -> Result<Self> {
        Ok(v as f64)
    }
}

impl<'a> FromRawValue<'a> for &'a [u8] {
    fn from_bytes(v: &'a [u8]) -> Result<Self> {
        Ok(v)
    }

    fn from_str(v: &'a [u8]) -> Result<Self> {
        Ok(v)
    }
}

impl FromRawValue<'_> for Vec<u8> {
    fn from_bytes(v: &[u8]) -> Result<Self> {
        Ok(v.to_vec())
    }

    fn from_str(v: &[u8]) -> Result<Self> {
        Ok(v.to_vec())
    }
}

impl<'a> FromRawValue<'a> for &'a str {
    fn from_str(v: &'a [u8]) -> Result<Self> {
        from_utf8(v)
            .map_err(|e| Error::Decode(format!("Cannot decode MySQL type STRING to &str: {}", e)))
    }
}

impl FromRawValue<'_> for String {
    fn from_str(v: &[u8]) -> Result<Self> {
        from_utf8(v)
            .map(|s| s.to_owned())
            .map_err(|e| Error::Decode(format!("Cannot decode MySQL type STRING to String: {}", e)))
    }
}

impl<'a, T: FromRawValue<'a>> FromRawValue<'a> for Option<T> {
    fn from_null() -> Result<Self> {
        Ok(None)
    }

    fn from_i8(v: i8) -> Result<Self> {
        T::from_i8(v).map(Some)
    }

    fn from_i16(v: i16) -> Result<Self> {
        T::from_i16(v).map(Some)
    }

    fn from_i32(v: i32) -> Result<Self> {
        T::from_i32(v).map(Some)
    }

    fn from_i64(v: i64) -> Result<Self> {
        T::from_i64(v).map(Some)
    }

    fn from_u8(v: u8) -> Result<Self> {
        T::from_u8(v).map(Some)
    }

    fn from_u16(v: u16) -> Result<Self> {
        T::from_u16(v).map(Some)
    }

    fn from_u32(v: u32) -> Result<Self> {
        T::from_u32(v).map(Some)
    }

    fn from_u64(v: u64) -> Result<Self> {
        T::from_u64(v).map(Some)
    }

    fn from_float(v: f32) -> Result<Self> {
        T::from_float(v).map(Some)
    }

    fn from_double(v: f64) -> Result<Self> {
        T::from_double(v).map(Some)
    }

    fn from_bytes(v: &'a [u8]) -> Result<Self> {
        T::from_bytes(v).map(Some)
    }

    fn from_str(v: &'a [u8]) -> Result<Self> {
        T::from_str(v).map(Some)
    }

    fn from_decimal(v: &'a [u8]) -> Result<Self> {
        T::from_decimal(v).map(Some)
    }

    fn from_date0() -> Result<Self> {
        T::from_date0().map(Some)
    }

    fn from_date4(v: &'a Timestamp4) -> Result<Self> {
        T::from_date4(v).map(Some)
    }

    fn from_datetime0() -> Result<Self> {
        T::from_datetime0().map(Some)
    }

    fn from_datetime4(v: &'a Timestamp4) -> Result<Self> {
        T::from_datetime4(v).map(Some)
    }

    fn from_datetime7(v: &'a Timestamp7) -> Result<Self> {
        T::from_datetime7(v).map(Some)
    }

    fn from_datetime11(v: &'a Timestamp11) -> Result<Self> {
        T::from_datetime11(v).map(Some)
    }

    fn from_time0() -> Result<Self> {
        T::from_time0().map(Some)
    }

    fn from_time8(v: &'a Time8) -> Result<Self> {
        T::from_time8(v).map(Some)
    }

    fn from_time12(v: &'a Time12) -> Result<Self> {
        T::from_time12(v).map(Some)
    }
}

// ============================================================================
// FromRow implementations for tuples
// ============================================================================

macro_rules! impl_from_row_tuple {
    ($($idx:tt: $T:ident),+) => {
        impl<'buf, 'value, $($T: FromRawValue<'buf>),+> FromRow<'buf> for ($($T,)+) {
            #[expect(non_snake_case)]
            fn from_row(cols: &[ColumnDefinition<'_>], row: BinaryRowPayload<'buf>) -> Result<Self> {
                let mut data = row.values();
                let null_bitmap = row.null_bitmap();
                $(
                    let col = cols.get($idx)
                        .ok_or_else(|| Error::Decode(format!(
                            "from_row: column index {} out of bounds (got {} columns)",
                            $idx, cols.len()
                        )))?;
                    let ($T, rest) = parse_value::<$T>(&col.tail, null_bitmap.is_null($idx), data)?;
                    data = rest;
                )+
                let _ = data; // suppress unused warning for last element
                Ok(($($T,)+))
            }
        }
    };
}

impl_from_row_tuple!(0: A);
impl_from_row_tuple!(0: A, 1: B);
impl_from_row_tuple!(0: A, 1: B, 2: C);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D, 4: E);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H, 8: I);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H, 8: I, 9: J);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H, 8: I, 9: J, 10: K);
impl_from_row_tuple!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H, 8: I, 9: J, 10: K, 11: L);

// ============================================================================
// UUID support
// ============================================================================

#[cfg(feature = "with-uuid")]
impl FromRawValue<'_> for uuid::Uuid {
    fn from_str(v: &[u8]) -> Result<Self> {
        let s = from_utf8(v)
            .map_err(|e| Error::Decode(format!("Cannot decode MySQL STRING to UUID: {}", e)))?;
        uuid::Uuid::parse_str(s)
            .map_err(|e| Error::Decode(format!("Cannot parse UUID from '{}': {}", s, e)))
    }

    fn from_bytes(v: &[u8]) -> Result<Self> {
        uuid::Uuid::from_slice(v)
            .map_err(|e| Error::Decode(format!("Cannot decode MySQL BINARY to UUID: {}", e)))
    }
}

// ============================================================================
// jiff support
// ============================================================================

#[cfg(feature = "with-jiff")]
fn jiff_date(year: u16, month: u8, day: u8) -> Result<jiff::civil::Date> {
    let invalid = || Error::Decode(format!("Invalid date: {}-{}-{}", year, month, day));
    let (Ok(jiff_year), Ok(jiff_month), Ok(jiff_day)) =
        (i16::try_from(year), i8::try_from(month), i8::try_from(day))
    else {
        return Err(invalid());
    };
    jiff::civil::Date::new(jiff_year, jiff_month, jiff_day).map_err(|_err| invalid())
}

#[cfg(feature = "with-jiff")]
fn jiff_time(hour: u8, minute: u8, second: u8, microsecond: u32) -> Option<jiff::civil::Time> {
    let subsec_nanosecond = i32::try_from(microsecond).ok()?.checked_mul(1000)?;
    jiff::civil::Time::new(
        i8::try_from(hour).ok()?,
        i8::try_from(minute).ok()?,
        i8::try_from(second).ok()?,
        subsec_nanosecond,
    )
    .ok()
}

#[cfg(feature = "with-jiff")]
impl FromRawValue<'_> for jiff::civil::Date {
    fn from_date0() -> Result<Self> {
        Err(Error::Decode(
            "Cannot decode zero DATE to jiff::civil::Date".to_string(),
        ))
    }

    fn from_date4(v: &Timestamp4) -> Result<Self> {
        jiff_date(v.year(), v.month, v.day)
    }
}

#[cfg(feature = "with-jiff")]
impl FromRawValue<'_> for jiff::civil::Time {
    fn from_time0() -> Result<Self> {
        Ok(jiff::civil::Time::midnight())
    }

    fn from_time8(v: &Time8) -> Result<Self> {
        if v.is_negative() || v.days() > 0 {
            return Err(Error::Decode(
                "Cannot decode TIME with days or negative to jiff::civil::Time".to_string(),
            ));
        }
        jiff_time(v.hour, v.minute, v.second, 0).ok_or_else(|| {
            Error::Decode(format!(
                "Invalid time: {}:{}:{}",
                v.hour, v.minute, v.second
            ))
        })
    }

    fn from_time12(v: &Time12) -> Result<Self> {
        if v.is_negative() || v.days() > 0 {
            return Err(Error::Decode(
                "Cannot decode TIME with days or negative to jiff::civil::Time".to_string(),
            ));
        }
        jiff_time(v.hour, v.minute, v.second, v.microsecond()).ok_or_else(|| {
            Error::Decode(format!(
                "Invalid time: {}:{}:{}.{}",
                v.hour,
                v.minute,
                v.second,
                v.microsecond()
            ))
        })
    }
}

#[cfg(feature = "with-jiff")]
impl FromRawValue<'_> for jiff::civil::DateTime {
    fn from_datetime0() -> Result<Self> {
        Err(Error::Decode(
            "Cannot decode zero DATETIME to jiff::civil::DateTime".to_string(),
        ))
    }

    fn from_datetime4(v: &Timestamp4) -> Result<Self> {
        let date = jiff_date(v.year(), v.month, v.day)?;
        Ok(date.to_datetime(jiff::civil::Time::midnight()))
    }

    fn from_datetime7(v: &Timestamp7) -> Result<Self> {
        let date = jiff_date(v.year(), v.month, v.day)?;
        let time = jiff_time(v.hour, v.minute, v.second, 0).ok_or_else(|| {
            Error::Decode(format!(
                "Invalid time: {}:{}:{}",
                v.hour, v.minute, v.second
            ))
        })?;
        Ok(date.to_datetime(time))
    }

    fn from_datetime11(v: &Timestamp11) -> Result<Self> {
        let date = jiff_date(v.year(), v.month, v.day)?;
        let time = jiff_time(v.hour, v.minute, v.second, v.microsecond()).ok_or_else(|| {
            Error::Decode(format!(
                "Invalid datetime: {}-{}-{} {}:{}:{}.{}",
                v.year(),
                v.month,
                v.day,
                v.hour,
                v.minute,
                v.second,
                v.microsecond()
            ))
        })?;
        Ok(date.to_datetime(time))
    }
}

// ============================================================================
// time crate support
// ============================================================================

#[cfg(feature = "with-time")]
impl FromRawValue<'_> for time::Date {
    fn from_date0() -> Result<Self> {
        Err(Error::Decode(
            "Cannot decode zero DATE to time::Date".to_string(),
        ))
    }

    fn from_date4(v: &Timestamp4) -> Result<Self> {
        let month = time::Month::try_from(v.month)
            .map_err(|e| Error::Decode(format!("Invalid month {}: {}", v.month, e)))?;
        time::Date::from_calendar_date(v.year() as i32, month, v.day).map_err(|e| {
            Error::Decode(format!(
                "Invalid date {}-{}-{}: {}",
                v.year(),
                v.month,
                v.day,
                e
            ))
        })
    }
}

#[cfg(feature = "with-time")]
impl FromRawValue<'_> for time::Time {
    fn from_time0() -> Result<Self> {
        Ok(time::Time::MIDNIGHT)
    }

    fn from_time8(v: &Time8) -> Result<Self> {
        if v.is_negative() || v.days() > 0 {
            return Err(Error::Decode(
                "Cannot decode TIME with days or negative to time::Time".to_string(),
            ));
        }
        time::Time::from_hms(v.hour, v.minute, v.second).map_err(|e| {
            Error::Decode(format!(
                "Invalid time {}:{}:{}: {}",
                v.hour, v.minute, v.second, e
            ))
        })
    }

    fn from_time12(v: &Time12) -> Result<Self> {
        if v.is_negative() || v.days() > 0 {
            return Err(Error::Decode(
                "Cannot decode TIME with days or negative to time::Time".to_string(),
            ));
        }
        time::Time::from_hms_micro(v.hour, v.minute, v.second, v.microsecond()).map_err(|e| {
            Error::Decode(format!(
                "Invalid time {}:{}:{}.{}: {}",
                v.hour,
                v.minute,
                v.second,
                v.microsecond(),
                e
            ))
        })
    }
}

#[cfg(feature = "with-time")]
impl FromRawValue<'_> for time::PrimitiveDateTime {
    fn from_datetime0() -> Result<Self> {
        Err(Error::Decode(
            "Cannot decode zero DATETIME to time::PrimitiveDateTime".to_string(),
        ))
    }

    fn from_datetime4(v: &Timestamp4) -> Result<Self> {
        let month = time::Month::try_from(v.month)
            .map_err(|e| Error::Decode(format!("Invalid month {}: {}", v.month, e)))?;
        let date = time::Date::from_calendar_date(v.year() as i32, month, v.day).map_err(|e| {
            Error::Decode(format!(
                "Invalid date {}-{}-{}: {}",
                v.year(),
                v.month,
                v.day,
                e
            ))
        })?;
        Ok(time::PrimitiveDateTime::new(date, time::Time::MIDNIGHT))
    }

    fn from_datetime7(v: &Timestamp7) -> Result<Self> {
        let month = time::Month::try_from(v.month)
            .map_err(|e| Error::Decode(format!("Invalid month {}: {}", v.month, e)))?;
        let date = time::Date::from_calendar_date(v.year() as i32, month, v.day).map_err(|e| {
            Error::Decode(format!(
                "Invalid date {}-{}-{}: {}",
                v.year(),
                v.month,
                v.day,
                e
            ))
        })?;
        let time = time::Time::from_hms(v.hour, v.minute, v.second).map_err(|e| {
            Error::Decode(format!(
                "Invalid time {}:{}:{}: {}",
                v.hour, v.minute, v.second, e
            ))
        })?;
        Ok(time::PrimitiveDateTime::new(date, time))
    }

    fn from_datetime11(v: &Timestamp11) -> Result<Self> {
        let month = time::Month::try_from(v.month)
            .map_err(|e| Error::Decode(format!("Invalid month {}: {}", v.month, e)))?;
        let date = time::Date::from_calendar_date(v.year() as i32, month, v.day).map_err(|e| {
            Error::Decode(format!(
                "Invalid date {}-{}-{}: {}",
                v.year(),
                v.month,
                v.day,
                e
            ))
        })?;
        let time = time::Time::from_hms_micro(v.hour, v.minute, v.second, v.microsecond())
            .map_err(|e| {
                Error::Decode(format!(
                    "Invalid time {}:{}:{}.{}: {}",
                    v.hour,
                    v.minute,
                    v.second,
                    v.microsecond(),
                    e
                ))
            })?;
        Ok(time::PrimitiveDateTime::new(date, time))
    }
}

// ============================================================================
// rust_decimal support
// ============================================================================

#[cfg(feature = "with-rust-decimal")]
impl FromRawValue<'_> for rust_decimal::Decimal {
    fn from_decimal(v: &[u8]) -> Result<Self> {
        let s = from_utf8(v)
            .map_err(|e| Error::Decode(format!("Cannot decode MySQL DECIMAL to string: {}", e)))?;
        s.parse()
            .map_err(|e| Error::Decode(format!("Cannot parse Decimal from '{}': {}", s, e)))
    }

    fn from_str(v: &[u8]) -> Result<Self> {
        Self::from_decimal(v)
    }
}
