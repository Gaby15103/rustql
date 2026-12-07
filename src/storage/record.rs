use crate::error::{RustqlError, StorageError};
use crate::storage::pager::OVERFLOW_PAGE_MAGIC;
use crate::storage::{PAGE_SIZE, Pager, RowError, TableSchema, ValueType};
use std::collections::HashSet;
use std::fmt;

pub const NULL_BITMAP_SIZE: usize = 64;
pub const MAX_COLUMNS: usize = NULL_BITMAP_SIZE * 8;
pub const RECORD_DATA_SIZE: usize = 4 + 255 + 255;
pub const ROW_SIZE_V1: usize = RECORD_DATA_SIZE;
pub const ROW_SIZE: usize = NULL_BITMAP_SIZE + RECORD_DATA_SIZE;

const OVERFLOW_HEADER_SIZE: usize = 12;
const OVERFLOW_CHUNK_SIZE: usize = PAGE_SIZE - OVERFLOW_HEADER_SIZE;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Value {
    /// An unsigned 32-bit integer represented as an `i64`.
    Integer(i64),
    /// UTF-8 text.
    Text(String),
    /// A boolean.
    Bool(bool),
    /// SQL NULL.
    Null,
}

/// A row represented as values in schema column order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The values belonging to this row.
    pub values: Vec<Value>,
}

const TAG_INLINE_TEXT: u8 = 0;
const TAG_OVERFLOW_TEXT: u8 = 1;

impl Row {
    pub(crate) fn to_bytes_var(
        &self,
        schema: &TableSchema,
        pager: &mut Pager,
    ) -> Result<Vec<u8>, RustqlError> {
        schema.make_row(self.values.clone())?;

        let mut out = vec![0u8; NULL_BITMAP_SIZE];
        for (index, (column, value)) in schema.columns.iter().zip(&self.values).enumerate() {
            if value == &Value::Null {
                out[index / 8] |= 1 << (index % 8);
                continue;
            }

            match (column.value_type, value) {
                (ValueType::Integer, Value::Integer(v)) => {
                    out.extend_from_slice(&v.to_le_bytes()); // 8 bytes (or varint/i64)
                }
                (ValueType::Bool, Value::Bool(b)) => {
                    out.push(u8::from(*b));
                }
                (ValueType::Text | ValueType::Email | ValueType::Uuid, Value::Text(s)) => {
                    let raw = s.as_bytes();
                    if raw.len() <= OVERFLOW_CHUNK_SIZE {
                        out.push(TAG_INLINE_TEXT);
                        let len = u32::try_from(raw.len())
                            .map_err(|_| RowError::TextTooLong {
                                column: column.name.clone(),
                                max_length: u32::MAX as usize,
                            })?;
                        out.extend_from_slice(&len.to_le_bytes());
                        out.extend_from_slice(raw);
                    } else {
                        let first_page = write_overflow_chain(raw, pager)?;
                        let len = u32::try_from(raw.len())
                            .map_err(|_| RowError::TextTooLong {
                                column: column.name.clone(),
                                max_length: u32::MAX as usize,
                            })?;
                        out.push(TAG_OVERFLOW_TEXT);
                        out.extend_from_slice(&first_page.to_le_bytes());
                        out.extend_from_slice(&len.to_le_bytes());
                    }
                }
                _ => {
                    return Err(RowError::TypeMismatch {
                        column: column.name.clone(),
                    }
                               .into());
                }
            }
        }

        Ok(out)
    }

    pub fn from_bytes_var(
        bytes: &[u8],
        schema: &TableSchema,
        pager: &mut Pager,
    ) -> Result<Self, RustqlError> {
        if bytes.len() < NULL_BITMAP_SIZE {
            return Err(invalid_record(NULL_BITMAP_SIZE, bytes.len()));
        }

        let mut offset = NULL_BITMAP_SIZE;
        let mut values = Vec::with_capacity(schema.columns.len());

        for (index, column) in schema.columns.iter().enumerate() {
            let is_null = bytes[index / 8] & (1 << (index % 8)) != 0;
            if is_null {
                if !column.nullable {
                    return Err(RowError::NotNullViolation {
                        column: column.name.clone(),
                    }
                               .into());
                }
                values.push(Value::Null);
                continue;
            }

            match column.value_type {
                ValueType::Integer => {
                    let end = offset + 8;
                    let slice = bytes
                        .get(offset..end)
                        .ok_or_else(|| invalid_record(end, bytes.len()))?;
                    values.push(Value::Integer(i64::from_le_bytes(slice.try_into().unwrap())));
                    offset = end;
                }
                ValueType::Bool => {
                    let b = *bytes
                        .get(offset)
                        .ok_or_else(|| invalid_record(offset + 1, bytes.len()))?;
                    offset += 1;
                    values.push(Value::Bool(b != 0));
                }
                ValueType::Text | ValueType::Email | ValueType::Uuid => {
                    let tag = *bytes
                        .get(offset)
                        .ok_or_else(|| invalid_record(offset + 1, bytes.len()))?;
                    offset += 1;

                    match tag {
                        TAG_INLINE_TEXT => {
                            let len_end = offset + 4;
                            let len_bytes = bytes
                                .get(offset..len_end)
                                .ok_or_else(|| invalid_record(len_end, bytes.len()))?;
                            let len = u32::from_le_bytes(len_bytes.try_into().unwrap()) as usize;
                            offset = len_end;

                            let data_end = offset
                                .checked_add(len)
                                .ok_or_else(|| invalid_record(bytes.len(), offset))?;
                            let data = &bytes[offset..data_end];
                            offset = data_end;

                            let text = String::from_utf8(data.to_vec()).map_err(|_| {
                                RowError::TypeMismatch {
                                    column: column.name.clone(),
                                }
                            })?;
                            values.push(Value::Text(text));
                        }
                        TAG_OVERFLOW_TEXT => {
                            let hdr_end = offset + 8;
                            let hdr = bytes
                                .get(offset..hdr_end)
                                .ok_or_else(|| invalid_record(hdr_end, bytes.len()))?;
                            let first_page = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
                            let expected_len =
                                u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
                            offset = hdr_end;

                            let raw = read_overflow_chain(first_page, expected_len, pager)?;
                            let text = String::from_utf8(raw).map_err(|_| {
                                RowError::TypeMismatch {
                                    column: column.name.clone(),
                                }
                            })?;
                            values.push(Value::Text(text));
                        }
                        _ => {
                            return Err(RowError::TypeMismatch {
                                column: column.name.clone(),
                            }
                                       .into());
                        }
                    }
                }
                ValueType::Null => {
                    return Err(RowError::UnsupportedNull {
                        column: column.name.clone(),
                    }
                               .into());
                }
            }
        }

        Ok(schema.make_row(values)?)
    }
}

pub(crate) fn free_overflow_pages_var(
    source: &[u8],
    schema: &TableSchema,
    pager: &mut Pager,
) -> Result<(), RustqlError> {
    if source.len() < NULL_BITMAP_SIZE {
        return Err(invalid_record(NULL_BITMAP_SIZE, source.len()));
    }

    let mut offset = NULL_BITMAP_SIZE;

    for (index, column) in schema.columns.iter().enumerate() {
        if offset == source.len() {
            break;
        }
        let is_null = source[index / 8] & (1 << (index % 8)) != 0;
        if is_null {
            continue;
        }

        match column.value_type {
            ValueType::Integer => {
                offset = offset
                    .checked_add(8)
                    .ok_or_else(|| invalid_record(source.len(), offset))?;
                if offset > source.len() {
                    return Err(invalid_record(offset, source.len()));
                }
            }
            ValueType::Bool => {
                offset = offset
                    .checked_add(1)
                    .ok_or_else(|| invalid_record(source.len(), offset))?;
                if offset > source.len() {
                    return Err(invalid_record(offset, source.len()));
                }
            }
            ValueType::Text | ValueType::Email | ValueType::Uuid => {
                let tag = *source
                    .get(offset)
                    .ok_or_else(|| invalid_record(offset + 1, source.len()))?;
                offset += 1;

                match tag {
                    TAG_INLINE_TEXT => {
                        let len_end = offset
                            .checked_add(4)
                            .ok_or_else(|| invalid_record(source.len(), offset))?;
                        let len_bytes = source
                            .get(offset..len_end)
                            .ok_or_else(|| invalid_record(len_end, source.len()))?;
                        let len = u32::from_le_bytes(len_bytes.try_into().unwrap()) as usize;
                        offset = len_end
                            .checked_add(len)
                            .ok_or_else(|| invalid_record(source.len(), len_end))?;
                        if offset > source.len() {
                            return Err(invalid_record(offset, source.len()));
                        }
                    }
                    TAG_OVERFLOW_TEXT => {
                        let hdr_end = offset
                            .checked_add(8)
                            .ok_or_else(|| invalid_record(source.len(), offset))?;
                        let hdr = source
                            .get(offset..hdr_end)
                            .ok_or_else(|| invalid_record(hdr_end, source.len()))?;
                        let mut page_num = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
                        offset = hdr_end;

                        let mut seen = HashSet::new();
                        while page_num != 0 {
                            if !seen.insert(page_num) {
                                return Err(invalid_record(0, seen.len()));
                            }
                            let next = {
                                let page = pager.get_page(page_num as usize)?;
                                if &page[..4] != OVERFLOW_PAGE_MAGIC {
                                    return Err(invalid_record(OVERFLOW_HEADER_SIZE, 0));
                                }
                                u32::from_le_bytes(page[4..8].try_into().unwrap())
                            };
                            pager.free_page(page_num as usize)?;
                            page_num = next;
                        }
                    }
                    _ => {
                        return Err(RowError::TypeMismatch {
                            column: column.name.clone(),
                        }
                                   .into());
                    }
                }
            }
            ValueType::Null => {
                return Err(RowError::UnsupportedNull {
                    column: column.name.clone(),
                }
                           .into());
            }
        }
    }

    Ok(())
}

fn write_overflow_chain(data: &[u8], pager: &mut Pager) -> Result<u32, RustqlError> {
    let mut next_page = 0u32;
    for chunk in data.chunks(OVERFLOW_CHUNK_SIZE).rev() {
        let page_num = pager.allocate_page()?;
        let page_id = u32::try_from(page_num).map_err(|_| StorageError::PageLimitExceeded {
            requested: page_num,
            max_pages: crate::storage::TABLE_MAX_PAGES,
        })?;
        let page = pager.get_page(page_num)?;
        page[..4].copy_from_slice(OVERFLOW_PAGE_MAGIC);
        page[4..8].copy_from_slice(&next_page.to_le_bytes());
        page[8..12].copy_from_slice(&(chunk.len() as u32).to_le_bytes());
        page[OVERFLOW_HEADER_SIZE..OVERFLOW_HEADER_SIZE + chunk.len()].copy_from_slice(chunk);
        next_page = page_id;
    }
    Ok(next_page)
}

fn read_overflow_chain(
    first_page: u32,
    expected_len: usize,
    pager: &mut Pager,
) -> Result<Vec<u8>, RustqlError> {
    let mut out = Vec::with_capacity(expected_len);
    let mut page_num = first_page;
    let mut seen = HashSet::new();

    while page_num != 0 && out.len() < expected_len {
        if !seen.insert(page_num) {
            return Err(invalid_record(expected_len, out.len()));
        }
        let (next, chunk) = {
            let page = pager.get_page(page_num as usize)?;
            if &page[..4] != OVERFLOW_PAGE_MAGIC {
                return Err(invalid_record(expected_len, out.len()));
            }
            let next = u32::from_le_bytes(page[4..8].try_into().unwrap());
            let chunk_len = u32::from_le_bytes(page[8..12].try_into().unwrap()) as usize;
            let end = OVERFLOW_HEADER_SIZE
                .checked_add(chunk_len)
                .ok_or_else(|| invalid_record(OVERFLOW_CHUNK_SIZE, chunk_len))?;
            if chunk_len == 0 || chunk_len > OVERFLOW_CHUNK_SIZE || end > page.len() {
                return Err(invalid_record(OVERFLOW_CHUNK_SIZE, chunk_len));
            }
            (next, page[OVERFLOW_HEADER_SIZE..end].to_vec())
        };
        out.extend_from_slice(&chunk);
        page_num = next;
    }

    if out.len() != expected_len || page_num != 0 {
        return Err(invalid_record(expected_len, out.len()));
    }
    Ok(out)
}


fn invalid_record(expected: usize, actual: usize) -> RustqlError {
    StorageError::Row(RowError::InvalidRecordSize { expected, actual }).into()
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
