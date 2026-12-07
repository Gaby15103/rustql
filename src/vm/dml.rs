use super::constraints;
use super::expressions;
use crate::btree::{Cursor, LEAF_NODE_MAX_CELLS, LeafNode, leaf_node_split_and_insert};
use crate::error::{RustqlError, StatementError};
use crate::sql_parser::AlterTableAction;
use crate::sql_parser::AlterTableStmt;
use crate::sql_parser::{CreateTableStmt, DeleteStmt, DropTableStmt, InsertStmt, UpdateStmt};
use crate::storage::{
    Column, Database, ForeignKey, Row, TableEntry, TableSchema, Value, ValueType,
};
use std::collections::HashSet;

pub(crate) fn execute_create_table(
    statement: &CreateTableStmt,
    database: &mut Database,
) -> Result<(), RustqlError> {
    if statement.columns.is_empty() {
        return Err(StatementError::InvalidRow.into());
    }

    let mut names = HashSet::new();
    for column in &statement.columns {
        if !names.insert(column.name.to_ascii_lowercase()) {
            return Err(StatementError::DuplicateColumn.into());
        }
    }

    let mut primary_key_index = None;
    let mut auto_increment_index = None;
    let mut columns = Vec::with_capacity(statement.columns.len());

    for (index, column) in statement.columns.iter().enumerate() {
        if column.is_primary_key {
            if primary_key_index.is_some() {
                return Err(StatementError::PrimaryKeyRequired.into());
            }

            if column.data_type != crate::sql_parser::DataType::Int {
                return Err(StatementError::PrimaryKeyMustBeInteger.into());
            }

            primary_key_index = Some(index);
        }

        if column.auto_increment {
            if auto_increment_index.is_some()
                || !column.is_primary_key
                || column.data_type != crate::sql_parser::DataType::Int
            {
                return Err(StatementError::InvalidRow.into());
            }
            auto_increment_index = Some(index);
        }

        columns.push(build_storage_column(column, database)?);
    }

    let schema = TableSchema {
        name: statement.table.clone(),
        columns,
        primary_key_index,
        auto_increment_next: auto_increment_index.map(|_| 1),
    };

    match database.create_table(schema) {
        Ok(()) => Ok(()),
        Err(RustqlError::Statement(StatementError::TableAlreadyExists))
            if statement.if_not_exists =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn execute_alter_table(
    statement: &AlterTableStmt,
    database: &mut Database,
) -> Result<usize, RustqlError> {
    let entry = database
        .table(&statement.table)
        .ok_or(StatementError::TableNotFound)?.clone();

    match &statement.action{
        crate::sql_parser::AlterTableAction::AddColumn(col_def) => {
            if entry
                .schema
                .columns
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(&col_def.name))
            {
                return Err(StatementError::DuplicateColumn.into());
            }

            let new_column = build_storage_column(col_def, database)?;

            let existing_rows = read_table_rows(database, &entry)?;
            if !new_column.nullable && !existing_rows.is_empty() {
                return Err(StatementError::NotNullViolation.into());
            }

            let mut new_schema = entry.schema.clone();
            new_schema.columns.push(new_column);

            let mut migrated_rows = Vec::with_capacity(existing_rows.len());
            for mut row in existing_rows {
                row.values.push(Value::Null);
                let built = new_schema.make_row(row.values).map_err(map_row_error)?;
                migrated_rows.push(built);
            }

            validate_table_constraints(&migrated_rows, &new_schema)?;
            constraints::validate_foreign_keys(database, &new_schema, &migrated_rows)?;

            let updated_entry = TableEntry {
                schema: new_schema,
                root_page_num: entry.root_page_num,
            };
            if let Some(catalog_entry) = database.catalog.get_mut(&entry.schema.name) {
                *catalog_entry = updated_entry.clone();
            } else {
                return Err(StatementError::TableNotFound.into());
            }

            let row_count = migrated_rows.len();
            rewrite_table(database, &updated_entry, &migrated_rows)?;

            Ok(row_count)
        }
        AlterTableAction::DropColumn(_) => todo!(),
        AlterTableAction::RenameColumn { old_name, new_name } => todo!(),
        AlterTableAction::RenameTable(_) => todo!(),
    }
}

pub(crate) fn execute_insert(
    statement: &InsertStmt,
    database: &mut Database,
) -> Result<usize, RustqlError> {
    let entry = database
        .table(&statement.table)
        .ok_or(StatementError::TableNotFound)?
        .clone();

    let mut final_rows = read_table_rows(database, &entry)?;
    let mut next_auto_increment = entry.schema.auto_increment_next;
    let auto_increment_index = entry
        .schema
        .columns
        .iter()
        .position(|column| column.auto_increment);
    let new_rows = statement
        .values
        .iter()
        .map(|values| {
            let row = bind_insert_row(
                &entry.schema,
                statement.columns.as_deref(),
                values,
                next_auto_increment,
            )?;
            if let Some(index) = auto_increment_index {
                let Value::Integer(value) = &row.values[index] else {
                    return Err(StatementError::InvalidRow);
                };
                let value = u64::try_from(*value).map_err(|_| StatementError::InvalidRow)?;
                if next_auto_increment.is_some_and(|next| value >= next) {
                    next_auto_increment =
                        Some(value.checked_add(1).ok_or(StatementError::InvalidRow)?);
                }
            }
            Ok(row)
        })
        .collect::<Result<Vec<_>, StatementError>>()?;

    final_rows.extend(new_rows.iter().cloned());

    validate_table_constraints(&final_rows, &entry.schema)?;
    constraints::validate_foreign_keys(database, &entry.schema, &final_rows)?;

    for row in &new_rows {
        insert_row(database, &entry, row)?;
    }
    if let Some(updated) = database.catalog.get_mut(&entry.schema.name) {
        updated.schema.auto_increment_next = next_auto_increment;
    }

    Ok(new_rows.len())
}

pub(crate) fn execute_update(
    statement: &UpdateStmt,
    database: &mut Database,
) -> Result<usize, RustqlError> {
    let entry = database
        .table(&statement.table)
        .ok_or(StatementError::TableNotFound)?
        .clone();

    if statement.assignments.is_empty() {
        return Err(StatementError::InvalidRow.into());
    }

    if let Some(where_clause) = &statement.where_clause {
        expressions::validate_select_expr(where_clause, &entry.schema)?;
    }

    let mut assignment_indices = Vec::with_capacity(statement.assignments.len());
    let mut seen_columns = HashSet::new();

    for assignment in &statement.assignments {
        let index = expressions::column_index(&entry.schema, &assignment.column)?;

        if !seen_columns.insert(index) {
            return Err(StatementError::InvalidRow.into());
        }

        expressions::validate_select_expr(&assignment.value, &entry.schema)?;
        assignment_indices.push(index);
    }

    let mut proposed_rows = read_table_rows(database, &entry)?;
    let mut rows_affected = 0;

    for row in &mut proposed_rows {
        let matches = match &statement.where_clause {
            Some(condition) => expressions::evaluate_condition(condition, row, &entry.schema)?,
            None => true,
        };

        if !matches {
            continue;
        }
        rows_affected += 1;

        let updated_values = statement
            .assignments
            .iter()
            .map(|assignment| expressions::evaluate_value(&assignment.value, row, &entry.schema))
            .collect::<Result<Vec<_>, StatementError>>()?;

        for (&index, value) in assignment_indices.iter().zip(updated_values) {
            row.values[index] = value;
        }

        *row = entry
            .schema
            .make_row(row.values.clone())
            .map_err(map_row_error)?;
    }

    validate_table_constraints(&proposed_rows, &entry.schema)?;
    constraints::validate_foreign_keys(database, &entry.schema, &proposed_rows)?;
    constraints::validate_no_referenced_values_removed(database, &entry, &proposed_rows)?;

    rewrite_table(database, &entry, &proposed_rows)?;
    Ok(rows_affected)
}

pub(crate) fn execute_delete(
    statement: &DeleteStmt,
    database: &mut Database,
) -> Result<usize, RustqlError> {
    let entry = database
        .table(&statement.table)
        .ok_or(StatementError::TableNotFound)?
        .clone();

    if let Some(where_clause) = &statement.where_clause {
        expressions::validate_select_expr(where_clause, &entry.schema)?;
    }

    let mut proposed_rows = Vec::new();
    let mut rows_affected = 0;

    for row in read_table_rows(database, &entry)? {
        let should_delete = match &statement.where_clause {
            Some(condition) => expressions::evaluate_condition(condition, &row, &entry.schema)?,
            None => true,
        };

        if !should_delete {
            proposed_rows.push(row);
        } else {
            rows_affected += 1;
        }
    }

    constraints::validate_no_referenced_values_removed(database, &entry, &proposed_rows)?;

    rewrite_table(database, &entry, &proposed_rows)?;
    Ok(rows_affected)
}

pub(crate) fn execute_drop_table(
    statement: &DropTableStmt,
    database: &mut Database,
) -> Result<(), RustqlError> {
    if database.drop_table(&statement.table) || statement.if_exists {
        Ok(())
    } else {
        Err(StatementError::TableNotFound.into())
    }
}

fn build_storage_column(
    column: &crate::sql_parser::ColumnDef,
    database: &mut Database,
) -> Result<Column, StatementError> {
    let value_type = match column.data_type {
        crate::sql_parser::DataType::Int => ValueType::Integer,
        crate::sql_parser::DataType::Text => ValueType::Text,
        crate::sql_parser::DataType::Bool => ValueType::Bool,
        crate::sql_parser::DataType::Email => ValueType::Email,
        crate::sql_parser::DataType::Uuid => ValueType::Uuid,
    };

    let foreign_key = if let Some(reference) = &column.foreign_key {
        let referenced_entry = database
            .table(&reference.table)
            .ok_or(StatementError::TableNotFound)?
            .clone();

        let referenced_index =
            expressions::column_index(&referenced_entry.schema, &reference.column)?;
        let referenced_column = &referenced_entry.schema.columns[referenced_index];

        if referenced_column.value_type != value_type {
            return Err(StatementError::InvalidRow);
        }

        if referenced_entry.schema.primary_key_index != Some(referenced_index)
            && !referenced_column.unique
        {
            return Err(StatementError::InvalidRow);
        }

        Some(ForeignKey {
            table: reference.table.to_ascii_lowercase(),
            column: reference.column.to_ascii_lowercase(),
        })
    } else {
        None
    };

    Ok(Column {
        name: column.name.clone(),
        value_type,
        max_length: match column.data_type {
            crate::sql_parser::DataType::Text => Some(crate::storage::MAX_TEXT_LENGTH),
            crate::sql_parser::DataType::Email => Some(255),
            crate::sql_parser::DataType::Uuid => Some(36),
            _ => None,
        },
        nullable: column.is_nullable && !column.is_primary_key,
        unique: column.is_unique || column.is_primary_key,
        auto_increment: column.auto_increment,
        foreign_key,
    })
}

fn bind_insert_row(
    schema: &TableSchema,
    requested_columns: Option<&[String]>,
    parsed_values: &[crate::sql_parser::Expr],
    next_auto_increment: Option<u64>,
) -> Result<Row, StatementError> {
    fn literal_value(expression: &crate::sql_parser::Expr) -> Result<Value, StatementError> {
        match expression {
            crate::sql_parser::Expr::Literal(crate::sql_parser::LiteralValue::Integer(value)) => {
                Ok(Value::Integer(*value))
            }
            crate::sql_parser::Expr::Literal(crate::sql_parser::LiteralValue::String(value)) => {
                Ok(Value::Text(value.clone()))
            }
            crate::sql_parser::Expr::Literal(crate::sql_parser::LiteralValue::Boolean(value)) => {
                Ok(Value::Bool(*value))
            }
            crate::sql_parser::Expr::Literal(crate::sql_parser::LiteralValue::Null) => {
                Ok(Value::Null)
            }
            crate::sql_parser::Expr::FunctionCall { name, args } => {
                let values = args
                    .iter()
                    .map(literal_value)
                    .collect::<Result<Vec<_>, _>>()?;
                crate::functions::invoke(name, &values)
            }
            _ => Err(StatementError::UnsupportedExpression),
        }
    }

    let mut ordered = vec![Value::Null; schema.columns.len()];

    if let Some(requested_columns) = requested_columns {
        if requested_columns.len() != parsed_values.len() {
            return Err(StatementError::InvalidRow);
        }

        for (column_name, expression) in requested_columns.iter().zip(parsed_values) {
            let index = schema
                .columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(column_name))
                .ok_or(StatementError::ColumnNotFound)?;

            if ordered[index] != Value::Null {
                return Err(StatementError::InvalidRow);
            }

            ordered[index] = literal_value(expression)?;
        }
    } else {
        if parsed_values.len() != schema.columns.len() {
            return Err(StatementError::InvalidRow);
        }

        for (index, expression) in parsed_values.iter().enumerate() {
            ordered[index] = literal_value(expression)?;
        }
    }

    if let Some(index) = schema
        .columns
        .iter()
        .position(|column| column.auto_increment)
    {
        if ordered[index] == Value::Null {
            let value = next_auto_increment.ok_or(StatementError::InvalidRow)?;
            let value = u32::try_from(value).map_err(|_| StatementError::InvalidRow)?;
            ordered[index] = Value::Integer(i64::from(value));
        }
    }

    schema.make_row(ordered).map_err(map_row_error)
}

fn map_row_error(error: crate::storage::RowError) -> StatementError {
    match error {
        crate::storage::RowError::NotNullViolation { .. } => StatementError::NotNullViolation,
        crate::storage::RowError::InvalidEmail { .. } => StatementError::InvalidEmail,
        crate::storage::RowError::InvalidUuid { .. } => StatementError::InvalidUuid,
        _ => StatementError::InvalidRow,
    }
}

fn insert_row(database: &mut Database, entry: &TableEntry, row: &Row) -> Result<(), RustqlError> {
    let schema = &entry.schema;

    if !schema.validate(row) {
        return Err(StatementError::InvalidRow.into());
    }

    let key = schema
        .primary_key_index
        .and_then(|index| row.values.get(index))
        .and_then(|value| match value {
            Value::Integer(value) => u32::try_from(*value).ok(),
            _ => None,
        })
        .ok_or(StatementError::InvalidRow)?;

    let row_bytes = row.to_bytes_var(schema, &mut database.pager)?;

    let cursor = Cursor::find(&mut database.pager, entry.root_page_num, 0)?;

    let page_num = cursor.page_num;
    let cell_num = cursor.cell_num;
    let page = database.pager.get_page(page_num)?;
    let num_cells = LeafNode::new(page.as_mut()).num_cells() as usize;

    if cell_num < num_cells {
        let existing_key = LeafNode::new(page.as_mut()).key(cell_num);

        if existing_key == key {
            return Err(StatementError::DuplicateKey.into());
        }
    }

    if num_cells >= LEAF_NODE_MAX_CELLS {
        leaf_node_split_and_insert(
            &mut database.pager,
            entry.root_page_num,
            page_num,
            cell_num,
            key,
            &row_bytes,
        )?;
    } else {
        let page = database.pager.get_page(page_num)?;
        LeafNode::new(page.as_mut()).insert(cell_num, key, &row_bytes);
    }

    Ok(())
}

fn rewrite_table(
    database: &mut Database,
    entry: &TableEntry,
    rows: &[Row],
) -> Result<(), RustqlError> {
    let primary_key_index = entry
        .schema
        .primary_key_index
        .ok_or(StatementError::InvalidRow)?;

    let mut seen_keys = HashSet::new();

    for row in rows {
        if !entry.schema.validate(row) {
            return Err(StatementError::InvalidRow.into());
        }

        let key = match row.values.get(primary_key_index) {
            Some(Value::Integer(value)) => {
                u32::try_from(*value).map_err(|_| StatementError::InvalidRow)?
            }
            _ => return Err(StatementError::InvalidRow.into()),
        };

        if !seen_keys.insert(key) {
            return Err(StatementError::DuplicateKey.into());
        }
    }

    validate_table_constraints(rows, &entry.schema)?;

    let mut existing = Cursor::table_start(&mut database.pager, entry.root_page_num)?;
    while !existing.end_of_table {
        let bytes = existing.value()?.to_vec();
        crate::storage::record::free_overflow_pages_var(&bytes, &entry.schema, existing.pager)?;
        existing.advance()?;
    }

    {
        let page = database.pager.get_page(entry.root_page_num)?;
        LeafNode::new(page.as_mut()).initialize();
        crate::btree::set_node_root(page.as_mut(), true);
    }

    for row in rows {
        insert_row(database, entry, row)?;
    }

    Ok(())
}

fn read_table_rows(database: &mut Database, entry: &TableEntry) -> Result<Vec<Row>, RustqlError> {
    let mut rows = Vec::new();
    let mut cursor = Cursor::table_start(&mut database.pager, entry.root_page_num)?;

    while !cursor.end_of_table {
        let bytes = cursor.value()?.to_vec();
        let row = Row::from_bytes_var(&bytes, &entry.schema, cursor.pager)?;

        rows.push(row);
        cursor.advance()?;
    }

    Ok(rows)
}

fn validate_table_constraints(rows: &[Row], schema: &TableSchema) -> Result<(), StatementError> {
    let primary_key_index = schema
        .primary_key_index
        .ok_or(StatementError::PrimaryKeyRequired)?;

    let mut primary_keys = HashSet::new();
    let mut unique_values: Vec<(usize, HashSet<Value>)> = schema
        .columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column.unique)
        .map(|(index, _)| (index, HashSet::new()))
        .collect();

    for row in rows {
        schema
            .make_row(row.values.clone())
            .map_err(|error| map_row_error(error))?;

        let key = match row.values.get(primary_key_index) {
            Some(Value::Integer(value)) => {
                u32::try_from(*value).map_err(|_| StatementError::InvalidRow)?
            }
            _ => return Err(StatementError::InvalidRow),
        };

        if !primary_keys.insert(key) {
            return Err(StatementError::DuplicateKey);
        }

        for (index, seen_values) in &mut unique_values {
            let value = &row.values[*index];

            if value != &Value::Null {
                if !seen_values.insert(value.clone()) {
                    return Err(StatementError::UniqueViolation);
                }
            }
        }
    }

    Ok(())
}
