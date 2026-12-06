use std::fmt;
use crate::storage::{RowError, TableSchema, ValueType};

pub const NULL_BITMAP_SIZE: usize = 64;
pub const MAX_COLUMNS: usize = NULL_BITMAP_SIZE * 8;
pub const RECORD_DATA_SIZE: usize = 4 + 255 + 255;
pub const ROW_SIZE_V1: usize = RECORD_DATA_SIZE;
pub const ROW_SIZE: usize = NULL_BITMAP_SIZE + RECORD_DATA_SIZE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Integer(i64),
    Text(String),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub values: Vec<Value>,
}

impl Row {
    pub fn to_bytes(&self, schema: &TableSchema) -> Result<Vec<u8>, RowError> {
        let mut bytes = vec![0; ROW_SIZE];
        self.serialize(schema, &mut bytes)?;
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8], schema: &TableSchema) -> Result<Self, RowError> {
        if bytes.len() != ROW_SIZE {
            return Err(RowError::InvalidRecordSize {
                expected: ROW_SIZE,
                actual: bytes.len(),
            });
        }

        Self::deserialize(schema, bytes)
    }

    fn serialize(&self, schema: &TableSchema, destination: &mut [u8]) -> Result<(), RowError> {
        schema.make_row(self.values.clone())?;
        schema.record_size()?;

        if destination.len() != ROW_SIZE {
            return Err(RowError::InvalidRecordSize {
                expected: ROW_SIZE,
                actual: destination.len(),
            });
        }

        destination.fill(0);
        let mut offset = NULL_BITMAP_SIZE;

        for (index, (column, value)) in
            schema.columns.iter().zip(&self.values).enumerate()
        {
            let width = column.encoded_width()?;

            match value {
                Value::Null => {
                    // Bit 1 means the corresponding column is NULL.
                    destination[index / 8] |= 1 << (index % 8);
                }
                Value::Integer(value) => {
                    let encoded = u32::try_from(*value).map_err(|_| {
                        RowError::IntegerOutOfRange {
                            column: column.name.clone(),
                        }
                    })?;

                    destination[offset..offset + 4]
                        .copy_from_slice(&encoded.to_ne_bytes());
                }
                Value::Text(text) => {
                    copy_fixed_text(
                        &mut destination[offset..offset + width],
                        text,
                    );
                }
                Value::Bool(value) => {
                    destination[offset] = u8::from(*value);
                }
            }

            offset += width;
        }

        Ok(())
    }

    fn deserialize(schema: &TableSchema, source: &[u8]) -> Result<Self, RowError> {
        schema.record_size()?;

        let mut values = Vec::with_capacity(schema.columns.len());
        let mut offset = NULL_BITMAP_SIZE;

        for (index, column) in schema.columns.iter().enumerate() {
            let width = column.encoded_width()?;
            let is_null = source[index / 8] & (1 << (index % 8)) != 0;

            if is_null {
                if !column.nullable {
                    return Err(RowError::NotNullViolation {
                        column: column.name.clone(),
                    });
                }

                values.push(Value::Null);
                offset += width;
                continue;
            }

            let field = &source[offset..offset + width];

            let value = match column.value_type {
                ValueType::Integer => {
                    let int_bytes: [u8; 4] =
                        field.try_into().map_err(|_| {
                            RowError::InvalidRecordSize {
                                expected: 4,
                                actual: field.len(),
                            }
                        })?;

                    Value::Integer(u32::from_ne_bytes(int_bytes) as i64)
                }
                ValueType::Text | ValueType::Email | ValueType::Uuid => {
                    Value::Text(read_fixed_text(field))
                }
                ValueType::Bool => match field[0] {
                    0 => Value::Bool(false),
                    1 => Value::Bool(true),
                    _ => {
                        return Err(RowError::TypeMismatch {
                            column: column.name.clone(),
                        });
                    }
                },
                ValueType::Null => {
                    return Err(RowError::UnsupportedNull {
                        column: column.name.clone(),
                    });
                }
            };

            values.push(value);
            offset += width;
        }

        schema.make_row(values)
    }
}
impl fmt::Display for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, value) in self.values.iter().enumerate() {
            if index > 0 {
                f.write_str(",")?;
            }

            match value {
                Value::Integer(value) => write!(f, "{value}")?,
                Value::Text(value) => f.write_str(value)?,
                Value::Bool(value) => write!(f, "{value}")?,
                Value::Null => f.write_str("NULL")?,
            }
        }

        Ok(())
    }
}

fn copy_fixed_text(destination: &mut [u8], text: &str) {
    destination.fill(0);

    let bytes = text.as_bytes();
    let length = bytes.len().min(destination.len());
    destination[..length].copy_from_slice(&bytes[..length]);
}
fn read_fixed_text(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}