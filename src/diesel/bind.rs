use diesel::deserialize::FromSql;
use diesel::mysql::data_types::MysqlTime;
use diesel::mysql::{Mysql, MysqlType, MysqlValue};
use diesel::query_builder::bind_collector::RawBytesBindCollector;
use diesel::result::{Error as DieselError, QueryResult};
use diesel::sql_types::Timestamp;

use crate::constant::ColumnType;
use crate::error::Result;
use crate::protocol::primitive::{write_bytes_lenenc, write_int_2, write_int_4};
use crate::protocol::r#trait::param::{ParamIndicator, Params};

pub(in crate::diesel) struct Binds(Vec<Bind>);

struct Bind {
    column_type: ColumnType,
    is_unsigned: bool,
    wire_value: Option<Vec<u8>>,
}

impl Binds {
    pub(in crate::diesel) fn new(collector: RawBytesBindCollector<Mysql>) -> QueryResult<Self> {
        collector
            .metadata
            .into_iter()
            .zip(collector.binds)
            .map(|(mysql_type, value)| Bind::new(mysql_type, value))
            .collect::<QueryResult<Vec<_>>>()
            .map(Self)
    }
}

impl Bind {
    fn new(mysql_type: MysqlType, value: Option<Vec<u8>>) -> QueryResult<Self> {
        let (column_type, is_unsigned) = match mysql_type {
            MysqlType::Tiny => (ColumnType::MYSQL_TYPE_TINY, false),
            MysqlType::Short => (ColumnType::MYSQL_TYPE_SHORT, false),
            MysqlType::Long => (ColumnType::MYSQL_TYPE_LONG, false),
            MysqlType::LongLong => (ColumnType::MYSQL_TYPE_LONGLONG, false),
            MysqlType::UnsignedTiny => (ColumnType::MYSQL_TYPE_TINY, true),
            MysqlType::UnsignedShort => (ColumnType::MYSQL_TYPE_SHORT, true),
            MysqlType::UnsignedLong => (ColumnType::MYSQL_TYPE_LONG, true),
            MysqlType::UnsignedLongLong => (ColumnType::MYSQL_TYPE_LONGLONG, true),
            MysqlType::Float => (ColumnType::MYSQL_TYPE_FLOAT, false),
            MysqlType::Double => (ColumnType::MYSQL_TYPE_DOUBLE, false),
            MysqlType::Time => (ColumnType::MYSQL_TYPE_TIME, false),
            MysqlType::Date => (ColumnType::MYSQL_TYPE_DATE, false),
            MysqlType::DateTime => (ColumnType::MYSQL_TYPE_DATETIME, false),
            MysqlType::Timestamp => (ColumnType::MYSQL_TYPE_TIMESTAMP, false),
            MysqlType::String | MysqlType::Set | MysqlType::Enum => {
                (ColumnType::MYSQL_TYPE_STRING, false)
            }
            MysqlType::Blob => (ColumnType::MYSQL_TYPE_BLOB, false),
            MysqlType::Numeric => (ColumnType::MYSQL_TYPE_NEWDECIMAL, false),
            MysqlType::Bit => (ColumnType::MYSQL_TYPE_BIT, false),
            _ => {
                return Err(serialization_error(format!(
                    "unsupported bind type {mysql_type:?}"
                )));
            }
        };
        let wire_value = value
            .map(|value| to_wire_value(mysql_type, column_type, value))
            .transpose()?;
        Ok(Self {
            column_type,
            is_unsigned,
            wire_value,
        })
    }
}

fn to_wire_value(
    mysql_type: MysqlType,
    column_type: ColumnType,
    mut value: Vec<u8>,
) -> QueryResult<Vec<u8>> {
    let fixed_size = match column_type {
        ColumnType::MYSQL_TYPE_TINY => Some(1),
        ColumnType::MYSQL_TYPE_SHORT => Some(2),
        ColumnType::MYSQL_TYPE_LONG | ColumnType::MYSQL_TYPE_FLOAT => Some(4),
        ColumnType::MYSQL_TYPE_LONGLONG | ColumnType::MYSQL_TYPE_DOUBLE => Some(8),
        _ => None,
    };
    if let Some(fixed_size) = fixed_size {
        if value.len() < fixed_size {
            return Err(serialization_error(format!(
                "bind of type {mysql_type:?} has {} bytes, expected {fixed_size}",
                value.len()
            )));
        }
        value.truncate(fixed_size);
        return Ok(value);
    }

    match column_type {
        ColumnType::MYSQL_TYPE_TIME
        | ColumnType::MYSQL_TYPE_DATE
        | ColumnType::MYSQL_TYPE_DATETIME
        | ColumnType::MYSQL_TYPE_TIMESTAMP => {
            let time: MysqlTime =
                FromSql::<Timestamp, Mysql>::from_sql(MysqlValue::new(&value, mysql_type))
                    .map_err(DieselError::SerializationError)?;
            time_to_wire_value(&time, column_type)
        }
        _ => {
            let mut out = Vec::with_capacity(value.len() + 9);
            write_bytes_lenenc(&mut out, &value);
            Ok(out)
        }
    }
}

fn time_to_wire_value(time: &MysqlTime, column_type: ColumnType) -> QueryResult<Vec<u8>> {
    let out_of_range = || serialization_error(format!("{time:?} is out of range"));
    let to_u8 = |field: std::os::raw::c_uint| u8::try_from(field).map_err(|_err| out_of_range());
    let microsecond = u32::try_from(time.second_part).map_err(|_err| out_of_range())?;

    let mut out = Vec::with_capacity(13);
    if column_type == ColumnType::MYSQL_TYPE_TIME {
        out.push(12);
        out.push(u8::from(time.neg));
        write_int_4(&mut out, time.hour / 24);
        out.push(to_u8(time.hour % 24)?);
        out.push(to_u8(time.minute)?);
        out.push(to_u8(time.second)?);
        write_int_4(&mut out, microsecond);
        return Ok(out);
    }

    let is_date = column_type == ColumnType::MYSQL_TYPE_DATE;
    out.push(if is_date { 4 } else { 11 });
    write_int_2(
        &mut out,
        u16::try_from(time.year).map_err(|_err| out_of_range())?,
    );
    out.push(to_u8(time.month)?);
    out.push(to_u8(time.day)?);
    if !is_date {
        out.push(to_u8(time.hour)?);
        out.push(to_u8(time.minute)?);
        out.push(to_u8(time.second)?);
        write_int_4(&mut out, microsecond);
    }
    Ok(out)
}

fn serialization_error(message: String) -> DieselError {
    DieselError::SerializationError(message.into())
}

impl Params for Binds {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn encode_null_bitmap(&self, out: &mut Vec<u8>) {
        let start_len = out.len();
        out.resize(start_len + self.0.len().div_ceil(8), 0);
        for (index, bind) in self.0.iter().enumerate() {
            if bind.wire_value.is_none() {
                out[start_len + (index >> 3)] |= 1 << (index & 7);
            }
        }
    }

    fn encode_types(&self, out: &mut Vec<u8>) {
        for bind in &self.0 {
            out.push(bind.column_type as u8);
            out.push(if bind.is_unsigned { 0x80 } else { 0x00 });
        }
    }

    fn encode_values(&self, out: &mut Vec<u8>) -> Result<()> {
        for wire_value in self.0.iter().filter_map(|bind| bind.wire_value.as_ref()) {
            out.extend_from_slice(wire_value);
        }
        Ok(())
    }

    fn encode_values_for_bulk(&self, out: &mut Vec<u8>) -> Result<()> {
        for bind in &self.0 {
            match &bind.wire_value {
                Some(wire_value) => {
                    out.push(ParamIndicator::None as u8);
                    out.extend_from_slice(wire_value);
                }
                None => out.push(ParamIndicator::Null as u8),
            }
        }
        Ok(())
    }
}
