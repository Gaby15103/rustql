use super::expressions;
use crate::btree::Cursor;
use crate::error::{RustqlError, StatementError, StorageError};
use crate::storage::{
    Column, Database, ForeignKey, Row, TableEntry, TableSchema, Value,
};

pub(crate) fn validate_foreign_keys(
    database: &mut Database,
    schema: &TableSchema,
    rows: &[Row],
) -> Result<(), RustqlError> {
    for (child_column_index, column) in
        schema.columns.iter().enumerate()
    {
        let Some(foreign_key) = &column.foreign_key else {
            continue;
        };

        let referenced_entry = database
            .table(&foreign_key.table)
            .ok_or_else(|| {
                foreign_key_error(
                    schema,
                    column,
                    foreign_key,
                    "referenced table does not exist",
                )
            })?
            .clone();

        let referenced_index =
            expressions::column_index(
                &referenced_entry.schema,
                &foreign_key.column,
            )
                .map_err(|_| {
                    foreign_key_error(
                        schema,
                        column,
                        foreign_key,
                        "referenced table does not exist",
                    )
                })?;

        let referenced_rows =
            read_table_rows(database, &referenced_entry)?;

        for row in rows {
            let value = &row.values[child_column_index];

            if value == &Value::Null {
                continue;
            }

            if !referenced_rows.iter().any(|referenced_row| {
                referenced_row.values[referenced_index] == *value
            }) {
                return Err(foreign_key_error(
                    schema,
                    column,
                    foreign_key,
                    &format!("value {value:?} has no matching row"),
                )
                    .into());
            }
        }
    }

    Ok(())
}

pub(crate) fn validate_no_referenced_values_removed(
    database: &mut Database,
    parent_entry: &TableEntry,
    proposed_parent_rows: &[Row],
) -> Result<(), RustqlError> {
    let old_parent_rows =
        read_table_rows(database, parent_entry)?;
    let parent_name =
        parent_entry.schema.name.to_ascii_lowercase();

    for dependent_name in database.table_names() {
        let Some(dependent_entry) =
            database.table(&dependent_name).cloned()
        else {
            continue;
        };

        for (child_column_index, child_column) in
            dependent_entry.schema.columns.iter().enumerate()
        {
            let Some(foreign_key) = &child_column.foreign_key
            else {
                continue;
            };

            if !foreign_key.table.eq_ignore_ascii_case(&parent_name)
            {
                continue;
            }

            let parent_column_index = expressions::column_index(
                &parent_entry.schema,
                &foreign_key.column,
            )?;

            let removed_values: Vec<Value> = old_parent_rows
                .iter()
                .map(|row| {
                    row.values[parent_column_index].clone()
                })
                .filter(|value| {
                    !proposed_parent_rows.iter().any(|row| {
                        row.values[parent_column_index] == *value
                    })
                })
                .collect();

            if removed_values.is_empty() {
                continue;
            }

            let child_rows =
                if dependent_entry.schema.name.eq_ignore_ascii_case(
                    &parent_name,
                ) {
                    proposed_parent_rows.to_vec()
                } else {
                    read_table_rows(database, &dependent_entry)?
                };

            if child_rows.iter().any(|row| {
                let value = &row.values[child_column_index];
                value != &Value::Null
                    && removed_values.contains(value)
            }) {
                return Err(
                    StatementError::ForeignKeyViolation(format!(
                        "foreign key constraint failed: {}.{} still references {}.{}",
                        dependent_entry.schema.name,
                        child_column.name,
                        parent_entry.schema.name,
                        foreign_key.column
                    ))
                        .into(),
                );
            }
        }
    }

    Ok(())
}

fn foreign_key_error(
    schema: &TableSchema,
    column: &Column,
    foreign_key: &ForeignKey,
    reason: &str,
) -> StatementError {
    StatementError::ForeignKeyViolation(format!(
        "foreign key constraint failed: {}.{} references {}.{} ({reason})",
        schema.name,
        column.name,
        foreign_key.table,
        foreign_key.column
    ))
}

fn read_table_rows(
    database: &mut Database,
    entry: &TableEntry,
) -> Result<Vec<Row>, RustqlError> {
    let mut rows = Vec::new();
    let mut cursor =
        Cursor::table_start(&mut database.pager, entry.root_page_num)?;

    while !cursor.end_of_table {
        let bytes = cursor.value()?;
        let row = Row::from_bytes(bytes, &entry.schema)
            .map_err(StorageError::Row)?;

        rows.push(row);
        cursor.advance()?;
    }

    Ok(rows)
}