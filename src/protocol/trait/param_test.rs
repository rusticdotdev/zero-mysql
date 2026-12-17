use crate::constant::ColumnType;
use crate::protocol::r#trait::param::{Params, TypedParam};
#[cfg(any(feature = "with-jiff", feature = "with-time"))]
use crate::test_macros::check_err;
use crate::test_macros::{check, check_eq};

#[test]
fn param_i32() -> crate::error::Result<()> {
    let param: i32 = -42;
    let mut types = Vec::new();
    let mut values = Vec::new();

    i32::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_LONG as u8, 0x00]);
    check_eq!(values, (-42i32).to_le_bytes());
    check!(!param.is_null());
    Ok(())
}

#[test]
fn param_u64() -> crate::error::Result<()> {
    let param: u64 = 12345678901234;
    let mut types = Vec::new();
    let mut values = Vec::new();

    u64::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_LONGLONG as u8, 0x80]);
    check_eq!(values, 12345678901234u64.to_le_bytes());
    Ok(())
}

#[test]
fn param_f64() -> crate::error::Result<()> {
    let param: f64 = 3.12159;
    let mut types = Vec::new();
    let mut values = Vec::new();

    f64::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_DOUBLE as u8, 0x00]);
    check_eq!(values, 3.12159f64.to_bits().to_le_bytes());
    Ok(())
}

#[test]
fn param_str() -> crate::error::Result<()> {
    let param = "Hello, MySQL!";
    let mut types = Vec::new();
    let mut values = Vec::new();

    <&str>::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_VAR_STRING as u8, 0x00]);
    check_eq!(values[0], 13);
    check_eq!(&values[1..], b"Hello, MySQL!");
    Ok(())
}

#[test]
fn param_string() -> crate::error::Result<()> {
    let param = String::from("Rust");
    let mut types = Vec::new();
    let mut values = Vec::new();

    String::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_VAR_STRING as u8, 0x00]);
    check_eq!(values[0], 4);
    check_eq!(&values[1..], b"Rust");
    Ok(())
}

#[test]
fn param_bytes() -> crate::error::Result<()> {
    let param: &[u8] = &[0xDE, 0xAD, 0xBE, 0xEF];
    let mut types = Vec::new();
    let mut values = Vec::new();

    <&[u8]>::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_BLOB as u8, 0x00]);
    check_eq!(values[0], 4);
    check_eq!(&values[1..], &[0xDE, 0xAD, 0xBE, 0xEF]);
    Ok(())
}

#[test]
fn param_vec_u8() -> crate::error::Result<()> {
    let param = vec![1u8, 2, 3, 4, 5];
    let mut types = Vec::new();
    let mut values = Vec::new();

    Vec::<u8>::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_BLOB as u8, 0x00]);
    check_eq!(values[0], 5);
    check_eq!(&values[1..], &[1, 2, 3, 4, 5]);
    Ok(())
}

#[test]
fn param_option_some() -> crate::error::Result<()> {
    let param = Some(42i32);
    let mut types = Vec::new();
    let mut values = Vec::new();

    check!(!param.is_null());
    Option::<i32>::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_LONG as u8, 0x00]);
    check_eq!(values, 42i32.to_le_bytes());
    Ok(())
}

#[test]
fn param_option_none() -> crate::error::Result<()> {
    let param: Option<i32> = None;
    let mut types = Vec::new();
    let mut values = Vec::new();

    check!(param.is_null());
    Option::<i32>::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_LONG as u8, 0x00]);
    check_eq!(values, Vec::<u8>::new());
    Ok(())
}

#[test]
fn param_option_string() -> crate::error::Result<()> {
    let param = Some("test".to_string());
    let mut types = Vec::new();
    let mut values = Vec::new();

    Option::<String>::encode_type(&mut types);
    param.encode_value(&mut values)?;

    check_eq!(types, vec![ColumnType::MYSQL_TYPE_VAR_STRING as u8, 0x00]);
    check_eq!(values[0], 4);
    check_eq!(&values[1..], b"test");
    Ok(())
}

// ============================================================================
// Tests for Params trait
// ============================================================================

#[test]
fn params_tuple() -> crate::error::Result<()> {
    let params = (42i32, "hello", 3.12f64);
    check_eq!(Params::len(&params), 3);

    let mut null_bitmap = Vec::new();
    Params::encode_null_bitmap(&params, &mut null_bitmap);
    check_eq!(null_bitmap, vec![0]);

    let mut types = Vec::new();
    Params::encode_types(&params, &mut types);
    check_eq!(types.len(), 6);

    let mut values = Vec::new();
    Params::encode_values(&params, &mut values)?;
    check!(values.len() > 12);
    Ok(())
}

#[test]
fn params_tuple_with_option() -> crate::error::Result<()> {
    let params = (Some(42i32), None::<String>, Some("test"));
    check_eq!(Params::len(&params), 3);

    let mut null_bitmap = Vec::new();
    Params::encode_null_bitmap(&params, &mut null_bitmap);
    check_eq!(null_bitmap, vec![0b00000010]);

    let mut values = Vec::new();
    Params::encode_values(&params, &mut values)?;
    check_eq!(values.len(), 9);
    Ok(())
}

#[test]
fn params_mixed_types() -> crate::error::Result<()> {
    let params = (
        1i8, 2i16, 3i32, 4i64, 5u8, 6u16, 7u32, 8u64, 1.5f32, 2.5f64, "hello",
    );
    check_eq!(Params::len(&params), 11);

    let mut types = Vec::new();
    Params::encode_types(&params, &mut types);
    check_eq!(types.len(), 22);

    let mut values = Vec::new();
    Params::encode_values(&params, &mut values)?;
    check_eq!(values.len(), 48);
    Ok(())
}

#[test]
fn params_string_variants() -> crate::error::Result<()> {
    let s1 = "hello";
    let s2 = String::from("world");
    let s3 = &String::from("test");

    let params = (s1, s2, s3);
    check_eq!(Params::len(&params), 3);

    let mut values = Vec::new();
    Params::encode_values(&params, &mut values)?;
    check_eq!(values.len(), 17);
    Ok(())
}

#[test]
fn params_byte_variants() -> crate::error::Result<()> {
    let b1: &[u8] = &[1, 2, 3];
    let b2 = vec![4, 5, 6];
    let b3 = &vec![7, 8];

    let params = (b1, b2, b3);
    check_eq!(Params::len(&params), 3);

    let mut out = Vec::new();
    Params::encode_values(&params, &mut out)?;
    check_eq!(out.len(), 11);
    Ok(())
}

// ============================================================================
// Tests for slice and Vec params
// ============================================================================

#[test]
fn params_slice() -> crate::error::Result<()> {
    let values: &[i32] = &[1, 2, 3];
    check_eq!(Params::len(&values), 3);

    let mut null_bitmap = Vec::new();
    Params::encode_null_bitmap(&values, &mut null_bitmap);
    check_eq!(null_bitmap, vec![0]);

    let mut types = Vec::new();
    Params::encode_types(&values, &mut types);
    check_eq!(types.len(), 6); // 3 params * 2 bytes

    let mut out = Vec::new();
    Params::encode_values(&values, &mut out)?;
    check_eq!(out.len(), 12); // 3 * 4 bytes for i32
    Ok(())
}

#[test]
fn params_vec() -> crate::error::Result<()> {
    let values: Vec<i32> = vec![1, 2, 3];
    check_eq!(Params::len(&values), 3);

    let mut types = Vec::new();
    Params::encode_types(&values, &mut types);
    check_eq!(types.len(), 6);

    let mut out = Vec::new();
    Params::encode_values(&values, &mut out)?;
    check_eq!(out.len(), 12);
    Ok(())
}

#[test]
fn params_vec_ref() {
    let values: Vec<i32> = vec![1, 2, 3];
    let values_ref = &values;
    assert_eq!(Params::len(&values_ref), 3);

    let mut types = Vec::new();
    Params::encode_types(&values_ref, &mut types);
    assert_eq!(types.len(), 6);
}

#[test]
fn params_slice_with_options() -> crate::error::Result<()> {
    let values: &[Option<i32>] = &[Some(1), None, Some(3)];
    check_eq!(Params::len(&values), 3);

    let mut null_bitmap = Vec::new();
    Params::encode_null_bitmap(&values, &mut null_bitmap);
    check_eq!(null_bitmap, vec![0b00000010]); // bit 1 set for None

    let mut out = Vec::new();
    Params::encode_values(&values, &mut out)?;
    check_eq!(out.len(), 8); // 2 * 4 bytes (None is skipped)
    Ok(())
}

#[test]
fn params_empty_slice() {
    let values: &[i32] = &[];
    assert_eq!(Params::len(&values), 0);

    let mut null_bitmap = Vec::new();
    Params::encode_null_bitmap(&values, &mut null_bitmap);
    assert_eq!(null_bitmap, Vec::<u8>::new());

    let mut types = Vec::new();
    Params::encode_types(&values, &mut types);
    assert_eq!(types.len(), 0);
}

#[test]
fn params_slice_strings() -> crate::error::Result<()> {
    let values: Vec<&str> = vec!["hello", "world"];
    check_eq!(Params::len(&values), 2);

    let mut types = Vec::new();
    Params::encode_types(&values, &mut types);
    check_eq!(types.len(), 4); // 2 params * 2 bytes

    let mut out = Vec::new();
    Params::encode_values(&values, &mut out)?;
    // "hello" = 1 (len) + 5 (data), "world" = 1 (len) + 5 (data)
    check_eq!(out.len(), 12);
    Ok(())
}

#[cfg(any(feature = "with-jiff", feature = "with-time"))]
#[test]
fn mysql_year_range() -> crate::error::Result<()> {
    use crate::protocol::r#trait::param::mysql_year;

    check_eq!(mysql_year(0)?, 0);
    check_eq!(mysql_year(9999)?, 9999);
    for year in [i32::MIN, -1, 10_000, 0x1_07E8, i32::MAX] {
        let err = check_err!(mysql_year(year));
        check!(matches!(err, crate::error::Error::Encode(_)));
    }
    Ok(())
}

#[cfg(feature = "with-time")]
#[test]
fn param_time_year_out_of_range() -> crate::error::Result<()> {
    let date = time::Date::MIN;
    let whole_seconds = date.midnight();
    let with_micros = whole_seconds + time::Duration::microseconds(1);

    let mut out = Vec::new();
    for result in [
        date.encode_value(&mut out),
        whole_seconds.encode_value(&mut out),
        with_micros.encode_value(&mut out),
    ] {
        let err = check_err!(result);
        check!(matches!(err, crate::error::Error::Encode(_)));
    }
    Ok(())
}
