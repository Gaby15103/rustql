use crate::btree::Cursor;
use crate::btree::{LEAF_NODE_MAX_CELLS, LeafNode, leaf_node_split_and_insert};
use crate::sql_parser::Expr;
use crate::sql_parser::LiteralValue;
use crate::sql_parser::SelectItem;
use crate::sql_parser::{BinaryOperator, DataType, DropTableStmt, UnaryOperator};
use crate::sql_parser::{
    CreateTableStmt, DeleteStmt, InsertStmt, JoinType, SelectStmt, Statement, UpdateStmt,
};
use crate::storage::TableEntry;
use crate::storage::ValueType;
use crate::storage::{Column, ForeignKey};
use crate::storage::{Database, Row, TableSchema, Value};
use std::cmp::Ordering;
use std::collections::HashSet;

use crate::error::{ParseError, RustqlError, StatementError, StorageError};

pub enum StatementResult {
    Query(QueryResult),
    Command { rows_affected: usize },
}

pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedColumn {
    pub table: String,
    pub column: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionColumn {
    Column(usize),
    Qualified { table: String, column: String },
    Wildcard,
}

#[derive(Clone)]
struct JoinedRow {
    tables: Vec<(String, TableSchema, Row)>,
}

pub fn execute_statement(
    statement: &Statement,
    database: &mut Database,
) -> Result<StatementResult, RustqlError> {
    match statement {
        Statement::CreateTable(statement) => {
            execute_create_table(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::Insert(statement) => {
            execute_insert(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 1 })
        }
        Statement::Select(statement) => {
            Ok(StatementResult::Query(execute_select(statement, database)?))
        }
        Statement::Update(statement) => {
            execute_update(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::Delete(statement) => {
            execute_delete(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::DropTable(statement) => {
            execute_drop_table(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
    }
}

fn execute_create_table(
    statement: &CreateTableStmt,
    database: &mut Database,
) -> Result<(), RustqlError> {
    if statement.columns.is_empty() {
        return Err(StatementError::InvalidRow)?;
    }

    let mut column_names = std::collections::HashSet::new();
    for column in &statement.columns {
        if !column_names.insert(column.name.to_ascii_lowercase()) {
            return Err(StatementError::DuplicateColumn)?;
        }
    }

    let mut primary_key_index = None;
    let mut schema_columns = Vec::with_capacity(statement.columns.len());

    for (index, column) in statement.columns.iter().enumerate() {
        if column.is_primary_key {
            if primary_key_index.is_some() {
                return Err(StatementError::PrimaryKeyRequired)?;
            }
            if statement
                .columns
                .iter()
                .any(|column| column.is_primary_key && column.data_type != DataType::Int)
            {
                return Err(StatementError::PrimaryKeyMustBeInteger)?;
            }
            primary_key_index = Some(index);
        }

        let value_type = match column.data_type {
            DataType::Int => ValueType::Integer,
            DataType::Text => ValueType::Text,
            DataType::Bool => ValueType::Bool,
        };

        let foreign_key = if let Some(reference) = &column.foreign_key {
            let referenced_entry = database
                .table(&reference.table)
                .ok_or(StatementError::TableNotFound)?;
            let referenced_index = column_index(&referenced_entry.schema, &reference.column)?;
            let referenced_column = &referenced_entry.schema.columns[referenced_index];

            if (referenced_column.value_type != value_type) {
                return Err(StatementError::InvalidRow)?;
            }
            if referenced_entry.schema.primary_key_index != Some(referenced_index)
                && !referenced_column.unique
            {
                return Err(StatementError::InvalidRow)?;
            }

            Some(crate::storage::ForeignKey {
                table: reference.table.to_ascii_lowercase(),
                column: reference.column.to_ascii_lowercase(),
            })
        } else {
            None
        };

        schema_columns.push(Column {
            name: column.name.clone(),
            value_type,
            max_length: match column.data_type {
                DataType::Text => Some(255),
                _ => None,
            },
            nullable: column.is_nullable && !column.is_primary_key,
            unique: column.is_unique || column.is_primary_key,
            foreign_key,
        });
    }

    let schema = TableSchema {
        name: statement.table.clone(),
        columns: schema_columns,
        primary_key_index,
    };

    match database.create_table(schema) {
        Ok(()) => Ok(()),
        Err(RustqlError::Statement(StatementError::TableAlreadyExists))
        if statement.if_not_exists =>
            {
                Ok(())
            },
        Err(RustqlError::Parse(_)) | Err(RustqlError::Storage(_)) => todo!(),
        _ => todo!()
    }
}

fn execute_insert(
    statement: &InsertStmt,
    database: &mut Database,
) -> Result<(), RustqlError> {
    let entry = database
        .table(&statement.table)
        .ok_or(StatementError::TableNotFound)?
        .clone();

    let new_rows = statement
        .values
        .iter()
        .map(|values| bind_insert_row(&entry.schema, statement.columns.as_deref(), values))
        .collect::<Result<Vec<_>, _>>()?;
    let mut all_rows = read_table_rows(database, &entry)?;
    all_rows.extend(new_rows.iter().cloned());
    validate_table_constraints(&all_rows, &entry.schema)?;
    validate_foreign_keys(database, &entry.schema, &all_rows)?;

    for row in &new_rows {
        insert_row(database, &entry, row)?;
    }

    Ok(())
}

fn execute_select(
    statement: &SelectStmt,
    database: &mut Database,
) -> Result<QueryResult, RustqlError> {
    let base_entry = database
        .table(&statement.from)
        .ok_or(StatementError::TableNotFound)?
        .clone();

    let base_rows = read_table_rows(database, &base_entry)?;

    let mut joined_schemas = vec![base_entry.schema.clone()];

    let mut joined_rows: Vec<Vec<(String, TableSchema, Row)>> = base_rows
        .into_iter()
        .map(|row| {
            vec![(
                base_entry.schema.name.clone(),
                base_entry.schema.clone(),
                row,
            )]
        })
        .collect();

    for join in &statement.joins {
        let join_entry = database
            .table(&join.table)
            .ok_or(StatementError::TableNotFound)?
            .clone();

        joined_schemas.push(join_entry.schema.clone());

        let join_rows = read_table_rows(database, &join_entry)?;
        let mut next_joined_rows = Vec::new();

        for left_combined in &joined_rows {
            let mut matched = false;

            for right_row in &join_rows {
                let mut combined = left_combined.clone();
                combined.push((
                    join_entry.schema.name.clone(),
                    join_entry.schema.clone(),
                    right_row.clone(),
                ));

                let matches = match evaluate_join_expression(&join.on, &combined)? {
                    Value::Bool(value) => value,
                    Value::Null => false,
                    _ => false,
                };

                if matches {
                    next_joined_rows.push(combined);
                    matched = true;
                }
            }

            if join.join_type == JoinType::Left && !matched {
                let mut combined = left_combined.clone();
                combined.push((
                    join_entry.schema.name.clone(),
                    join_entry.schema.clone(),
                    null_row(&join_entry.schema),
                ));
                next_joined_rows.push(combined);
            }
        }

        joined_rows = next_joined_rows;
    }

    let mut rows = Vec::with_capacity(joined_rows.len());

    for combined in &joined_rows {
        rows.push(project_joined_row(statement, combined)?);
    }

    let mut columns = Vec::new();

    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {
                for schema in &joined_schemas {
                    for column in &schema.columns {
                        columns.push(format!("{}.{}", schema.name, column.name));
                    }
                }
            }
            SelectItem::Expr(Expr::Identifier(name)) => {
                columns.push(name.clone());
            }
            SelectItem::Expr(Expr::QualifiedIdentifier { table, column }) => {
                columns.push(format!("{table}.{column}"));
            }
            SelectItem::AliasedExpr { alias, .. } => {
                columns.push(alias.clone());
            }
            SelectItem::Expr(_) => {
                return Err(StatementError::UnsupportedExpression)?;
            }
        }
    }

    Ok(QueryResult { columns, rows })
}

fn execute_update(
    statement: &UpdateStmt,
    database: &mut Database,
) -> Result<(), RustqlError> {
    let entry = database
        .table(&statement.table)
        .ok_or(StatementError::TableNotFound)?
        .clone();

    if statement.assignments.is_empty() {
        return Err(StatementError::InvalidRow)?;
    }

    if let Some(where_clause) = &statement.where_clause {
        validate_select_expr(where_clause, &entry.schema)?;
    }

    let mut assignment_indices = Vec::with_capacity(statement.assignments.len());
    let mut seen_columns = HashSet::new();

    for assignment in &statement.assignments {
        let index = column_index(&entry.schema, &assignment.column)?;
        if !seen_columns.insert(index) {
            return Err(StatementError::InvalidRow)?;
        }
        assignment_indices.push(index);

        // Check column references before changing any rows.
        validate_select_expr(&assignment.value, &entry.schema)?;
    }

    let mut rows = read_table_rows(database, &entry)?;

    for row in &mut rows {
        let matches = match &statement.where_clause {
            Some(condition) => matches!(evaluate_condition(condition, row, &entry.schema)?, true),
            None => true,
        };

        if !matches {
            continue;
        }

        // Evaluate each right-hand side against the original row, as SQL UPDATE
        // normally does, then apply all resulting values together.
        let updated_values = statement
            .assignments
            .iter()
            .map(|assignment| evaluate_value(&assignment.value, row, &entry.schema))
            .collect::<Result<Vec<_>, _>>()?;

        for (&index, value) in assignment_indices.iter().zip(updated_values) {
            row.values[index] = value;
        }

        *row = entry
            .schema
            .make_row(row.values.clone())
            .map_err(|_| StatementError::InvalidRow)?;
    }

    rewrite_table(database, &entry, &rows)
}
fn execute_delete(
    statement: &DeleteStmt,
    database: &mut Database,
) -> Result<(), RustqlError> {
    let entry = database
        .table(&statement.table)
        .ok_or(StatementError::TableNotFound)?
        .clone();

    if let Some(where_clause) = &statement.where_clause {
        validate_select_expr(where_clause, &entry.schema)?;
    }

    let mut rows_to_keep = Vec::new();

    for row in read_table_rows(database, &entry)? {
        let should_delete = match &statement.where_clause {
            Some(condition) => evaluate_condition(condition, &row, &entry.schema)?,
            None => true,
        };

        if !should_delete {
            rows_to_keep.push(row);
        }
    }

    rewrite_table(database, &entry, &rows_to_keep)
}

fn execute_drop_table(
    statement: &DropTableStmt,
    database: &mut Database,
) -> Result<(), StatementError> {
    if database.drop_table(&statement.table) || statement.if_exists {
        Ok(())
    } else {
        Err(StatementError::TableNotFound)
    }
}

// --- non execute command ---

fn bind_insert_row(
    schema: &TableSchema,
    requested_columns: Option<&[String]>,
    parsed_values: &[Expr],
) -> Result<Row, StatementError> {
    fn literal_value(expr: &Expr) -> Result<Value, StatementError> {
        match expr {
            Expr::Literal(LiteralValue::Integer(value)) => Ok(Value::Integer(*value)),
            Expr::Literal(LiteralValue::String(value)) => Ok(Value::Text(value.clone())),
            Expr::Literal(LiteralValue::Boolean(value)) => Ok(Value::Bool(*value)),
            Expr::Literal(LiteralValue::Null) => Ok(Value::Null),
            _ => Err(StatementError::UnsupportedExpression),
        }
    }

    let mut ordered = vec![Value::Null; schema.columns.len()];

    if let Some(requested_columns) = requested_columns {
        if requested_columns.len() != parsed_values.len() {
            return Err(StatementError::InvalidRow);
        }

        for (column_name, expr) in requested_columns.iter().zip(parsed_values) {
            let index = schema
                .columns
                .iter()
                .position(|column| column.name == *column_name)
                .ok_or(StatementError::ColumnNotFound)?;

            if ordered[index] != Value::Null {
                return Err(StatementError::InvalidRow);
            }

            ordered[index] = literal_value(expr)?;
        }
    } else {
        if parsed_values.len() != schema.columns.len() {
            return Err(StatementError::InvalidRow);
        }

        for (index, expr) in parsed_values.iter().enumerate() {
            ordered[index] = literal_value(expr)?;
        }
    }

    schema
        .make_row(ordered)
        .map_err(|_| StatementError::InvalidRow)
}

fn insert_row(
    database: &mut Database,
    entry: &TableEntry,
    row: &Row,
) -> Result<(), RustqlError> {
    let schema = &entry.schema;

    if !entry.schema.validate(row) {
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

    let row_bytes = row
        .to_bytes(&entry.schema)
        .map_err(StorageError::Row)?;

    let mut cursor = Cursor::find(
        &mut database.pager,
        entry.root_page_num,
        0,
    )?;


    let page_num = cursor.page_num;
    let cell_num = cursor.cell_num;

    let page = database.pager.get_page(page_num)?;
    let num_cells = LeafNode::new(page.as_mut()).num_cells() as usize;

    if cell_num < num_cells {
        let existing_key = LeafNode::new(page.as_mut()).key(cell_num);
        if existing_key == key {
            return Err(StatementError::DuplicateKey)?;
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
        );
    } else {
        let page = database.pager.get_page(page_num)?;
        LeafNode::new(page.as_mut()).insert(cell_num, key, &row_bytes);
    }

    Ok(())
}

fn validate_select(
    statement: &SelectStmt,
    schema: &TableSchema,
) -> Result<Vec<ProjectionColumn>, StatementError> {
    let mut projection = Vec::new();

    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {
                projection.push(ProjectionColumn::Wildcard);
            }

            SelectItem::Expr(Expr::QualifiedIdentifier { table, column })
            | SelectItem::AliasedExpr {
                expr: Expr::QualifiedIdentifier { table, column },
                ..
            } => {
                projection.push(ProjectionColumn::Qualified {
                    table: table.to_ascii_lowercase(),
                    column: column.to_ascii_lowercase(),
                });
            }

            SelectItem::Expr(Expr::Identifier(name))
            | SelectItem::AliasedExpr {
                expr: Expr::Identifier(name),
                ..
            } => {
                let index = column_index(schema, name)?;
                projection.push(ProjectionColumn::Column(index));
            }

            _ => return Err(StatementError::UnsupportedExpression),
        }
    }

    if let Some(where_clause) = &statement.where_clause {
        validate_select_expr(where_clause, schema)?;
    }

    Ok(projection)
}

fn validate_select_expr(expression: &Expr, schema: &TableSchema) -> Result<(), StatementError> {
    match expression {
        Expr::Identifier(name) => {
            if !schema.columns.iter().any(|column| column.name == *name) {
                return Err(StatementError::ColumnNotFound);
            }
        }
        Expr::QualifiedIdentifier { column, .. } => {
            if !schema
                .columns
                .iter()
                .any(|candidate| candidate.name.eq_ignore_ascii_case(column))
            {
                return Err(StatementError::ColumnNotFound);
            }
        }
        Expr::Literal(_) => {}
        Expr::UnaryOp { expr, .. } => {
            validate_select_expr(expr, schema)?;
        }
        Expr::BinaryOp { left, right, .. } => {
            validate_select_expr(left, schema)?;
            validate_select_expr(right, schema)?;
        }
        Expr::FunctionCall { args, .. } => {
            for argument in args {
                validate_select_expr(argument, schema)?;
            }
        }
    }

    Ok(())
}
fn select_rows(
    database: &mut Database,
    entry: &TableEntry,
    projection: &[usize],
    limit: Option<usize>,
) -> Result<Vec<Row>, RustqlError> {
    let mut cursor = Cursor::table_start(&mut database.pager, entry.root_page_num)?;
    let mut rows = Vec::new();

    while !cursor.end_of_table {
        if limit.is_some_and(|max| rows.len() >= max) {
            break;
        }

        let row = Row::from_bytes(cursor.value()?, &entry.schema)
            .map_err(StorageError::Row)?;

        let values = projection
            .iter()
            .map(|index| row.values[*index].clone())
            .collect();

        rows.push(Row { values });
        cursor.advance()?;
    }

    Ok(rows)
}

fn column_index(schema: &TableSchema, name: &str) -> Result<usize, StatementError> {
    schema
        .columns
        .iter()
        .position(|column| column.name.eq_ignore_ascii_case(name))
        .ok_or(StatementError::ColumnNotFound)
}

fn read_table_rows(
    database: &mut Database,
    entry: &TableEntry,
) -> Result<Vec<Row>, RustqlError> {
    let mut rows = Vec::new();
    let mut cursor = Cursor::table_start(&mut database.pager, entry.root_page_num)?;

    while !cursor.end_of_table {
        let bytes = cursor.value()?;
        let row = Row::from_bytes(bytes, &entry.schema)
            .map_err(|error| StorageError::Row(error))?;

        rows.push(row);
        cursor.advance()?;
    }

    Ok(rows)
}
fn match_where(expression: &Expr, row: &Row, schema: &TableSchema) -> Result<bool, StatementError> {
    evaluate_condition(expression, row, schema)
}

fn evaluate_condition(
    expression: &Expr,
    row: &Row,
    schema: &TableSchema,
) -> Result<bool, StatementError> {
    match evaluate_value(expression, row, schema)? {
        Value::Bool(value) => Ok(value),
        // NULL and non-boolean values do not match a WHERE condition.
        Value::Null => Ok(false),
        _ => Err(StatementError::UnsupportedExpression),
    }
}

fn evaluate_value(
    expression: &Expr,
    row: &Row,
    schema: &TableSchema,
) -> Result<Value, StatementError> {
    match expression {
        Expr::QualifiedIdentifier { table, column } => {
            if !schema.name.eq_ignore_ascii_case(table) {
                return Err(StatementError::TableNotFound);
            }

            let index = column_index(schema, column)?;
            Ok(row.values[index].clone())
        }
        Expr::Literal(LiteralValue::Integer(value)) => Ok(Value::Integer(*value)),
        Expr::Literal(LiteralValue::String(value)) => Ok(Value::Text(value.clone())),
        Expr::Literal(LiteralValue::Boolean(value)) => Ok(Value::Bool(*value)),
        Expr::Literal(LiteralValue::Null) => Ok(Value::Null),

        Expr::Identifier(name) => {
            let index = column_index(schema, name)?;
            Ok(row.values[index].clone())
        }

        Expr::UnaryOp { op, expr } => {
            let value = evaluate_value(expr, row, schema)?;
            match (op, value) {
                (UnaryOperator::Not, Value::Bool(value)) => Ok(Value::Bool(!value)),
                (UnaryOperator::Minus, Value::Integer(value)) => value
                    .checked_neg()
                    .map(Value::Integer)
                    .ok_or(StatementError::UnsupportedExpression),
                _ => Err(StatementError::UnsupportedExpression),
            }
        }

        Expr::BinaryOp { left, op, right } => {
            let left = evaluate_value(left, row, schema)?;
            let right = evaluate_value(right, row, schema)?;

            match op {
                BinaryOperator::And => match (left, right) {
                    (Value::Bool(left), Value::Bool(right)) => Ok(Value::Bool(left && right)),
                    _ => Err(StatementError::UnsupportedExpression),
                },
                BinaryOperator::Or => match (left, right) {
                    (Value::Bool(left), Value::Bool(right)) => Ok(Value::Bool(left || right)),
                    _ => Err(StatementError::UnsupportedExpression),
                },

                BinaryOperator::Eq => {
                    if left == Value::Null || right == Value::Null {
                        Ok(Value::Bool(false))
                    } else {
                        Ok(Value::Bool(left == right))
                    }
                }
                BinaryOperator::NotEq => {
                    if left == Value::Null || right == Value::Null {
                        Ok(Value::Bool(false))
                    } else {
                        Ok(Value::Bool(left != right))
                    }
                }

                BinaryOperator::Lt
                | BinaryOperator::Gt
                | BinaryOperator::LtEq
                | BinaryOperator::GtEq => {
                    let Some(ordering) = compare_values(&left, &right)? else {
                        return Ok(Value::Bool(false));
                    };

                    let result = match op {
                        BinaryOperator::Lt => ordering == Ordering::Less,
                        BinaryOperator::Gt => ordering == Ordering::Greater,
                        BinaryOperator::LtEq => ordering != Ordering::Greater,
                        BinaryOperator::GtEq => ordering != Ordering::Less,
                        _ => unreachable!(),
                    };

                    Ok(Value::Bool(result))
                }

                BinaryOperator::Plus
                | BinaryOperator::Minus
                | BinaryOperator::Star
                | BinaryOperator::Slash => {
                    let (Value::Integer(left), Value::Integer(right)) = (left, right) else {
                        return Err(StatementError::UnsupportedExpression);
                    };

                    let result = match op {
                        BinaryOperator::Plus => left.checked_add(right),
                        BinaryOperator::Minus => left.checked_sub(right),
                        BinaryOperator::Star => left.checked_mul(right),
                        BinaryOperator::Slash if right != 0 => left.checked_div(right),
                        BinaryOperator::Slash => None,
                        _ => unreachable!(),
                    }
                    .ok_or(StatementError::UnsupportedExpression)?;

                    Ok(Value::Integer(result))
                }
            }
        }

        Expr::FunctionCall { .. } => Err(StatementError::UnsupportedExpression),
    }
}

fn compare_values(left: &Value, right: &Value) -> Result<Option<Ordering>, StatementError> {
    match (left, right) {
        (Value::Null, _) | (_, Value::Null) => Ok(None),
        (Value::Integer(left), Value::Integer(right)) => Ok(Some(left.cmp(right))),
        (Value::Text(left), Value::Text(right)) => Ok(Some(left.cmp(right))),
        (Value::Bool(left), Value::Bool(right)) => Ok(Some(left.cmp(right))),
        _ => Err(StatementError::UnsupportedExpression),
    }
}

fn compare_for_order(left: &Value, right: &Value) -> Ordering {
    match compare_values(left, right) {
        Ok(Some(ordering)) => ordering,
        // Put NULL values after non-NULL values for ascending order.
        Ok(None) => match (left, right) {
            (Value::Null, Value::Null) => Ordering::Equal,
            (Value::Null, _) => Ordering::Greater,
            (_, Value::Null) => Ordering::Less,
            _ => Ordering::Equal,
        },
        Err(_) => Ordering::Equal,
    }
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
            return Err(StatementError::InvalidRow)?;
        }

        let key = match row.values.get(primary_key_index) {
            Some(Value::Integer(value)) => {
                u32::try_from(*value).map_err(|_| StatementError::InvalidRow)?
            }
            _ => return Err(StatementError::InvalidRow)?,
        };

        if !seen_keys.insert(key) {
            return Err(StatementError::DuplicateKey)?;
        }
    }

    validate_table_constraints(rows, &entry.schema)?;

    // Reset the existing root page. Old child pages become unreachable; rows
    // are reinserted using the normal B-tree insertion path.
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

fn validate_foreign_keys(
    database: &mut Database,
    schema: &TableSchema,
    rows: &[Row],
) -> Result<(), RustqlError> {
    for (child_column_index, column) in schema.columns.iter().enumerate() {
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
        let referenced_index = column_index(&referenced_entry.schema, &foreign_key.column)
            .map_err(|_| {
                foreign_key_error(
                    schema,
                    column,
                    foreign_key,
                    "referenced table does not exist",
                )
            })?;
        let referenced_rows = read_table_rows(database, &referenced_entry)?;

        for row in rows {
            let value = &row.values[child_column_index];
            if value == &Value::Null {
                continue;
            }
            if !referenced_rows
                .iter()
                .any(|referenced_row| referenced_row.values[referenced_index] == *value)
            {
                return Err(foreign_key_error(
                    schema,
                    column,
                    foreign_key,
                    &format!("value {value:?} has no matching row"),
                ))?;
            }
        }
    }
    Ok(())
}

fn validate_no_referenced_values_removed(
    database: &mut Database,
    parent_entry: &TableEntry,
    proposed_parent_rows: &[Row],
) -> Result<(), RustqlError> {
    let old_parent_rows = read_table_rows(database, &parent_entry)?;
    let parent_name = parent_entry.schema.name.to_ascii_lowercase();

    for dependent_name in database.table_names() {
        let Some(dependent_entry) = database.table(&dependent_name).cloned() else {
            continue;
        };

        for (child_column_index, child_column) in dependent_entry.schema.columns.iter().enumerate()
        {
            let Some(foreign_key) = &child_column.foreign_key else {
                continue;
            };
            if !foreign_key.table.eq_ignore_ascii_case(&parent_name) {
                continue;
            }

            let parent_column_index = column_index(&parent_entry.schema, &foreign_key.column)?;
            let removed_values: Vec<Value> = old_parent_rows
                .iter()
                .map(|row| row.values[parent_column_index].clone())
                .filter(|value| {
                    !proposed_parent_rows
                        .iter()
                        .any(|row| row.values[parent_column_index] == *value)
                })
                .collect();

            if removed_values.is_empty() {
                continue;
            }

            let child_rows = if dependent_entry
                .schema
                .name
                .eq_ignore_ascii_case(&parent_name)
            {
                proposed_parent_rows.to_vec()
            } else {
                read_table_rows(database, &parent_entry)?
            };

            if child_rows.iter().any(|row| {
                let value = &row.values[child_column_index];
                value != &Value::Null && removed_values.contains(value)
            }) {
                return Err(StatementError::ForeignKeyViolation(format!(
                    "foreign key constraint failed: {}.{} still references {}.{}",
                    dependent_entry.schema.name,
                    child_column.name,
                    parent_entry.schema.name,
                    foreign_key.column
                )))?;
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
        schema.name, column.name, foreign_key.table, foreign_key.column
    ))
}

fn validate_table_constraints(rows: &[Row], schema: &TableSchema) -> Result<(), StatementError> {
    let primary_key_index = schema
        .primary_key_index
        .ok_or(StatementError::PrimaryKeyRequired)?;

    let mut primary_keys = HashSet::new();
    let mut unique_values: Vec<(usize, Vec<Value>)> = schema
        .columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column.unique)
        .map(|(index, _)| (index, Vec::new()))
        .collect();

    for row in rows {
        schema
            .make_row(row.values.clone())
            .map_err(|error| match error {
                crate::storage::RowError::NotNullViolation { .. } => {
                    StatementError::NotNullViolation
                }
                _ => StatementError::InvalidRow,
            })?;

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
                if seen_values.contains(value) {
                    return Err(StatementError::UniqueViolation);
                }
                seen_values.push(value.clone());
            }
        }
    }

    Ok(())
}
fn null_row(schema: &TableSchema) -> Row {
    Row {
        values: vec![Value::Null; schema.columns.len()],
    }
}
fn joined_value(
    combined: &[(String, TableSchema, Row)],
    table_name: &str,
    column_name: &str,
) -> Result<Value, StatementError> {
    for (table, schema, row) in combined {
        if table.eq_ignore_ascii_case(table_name) {
            let index = column_index(schema, column_name)?;
            return Ok(row.values[index].clone());
        }
    }

    Err(StatementError::TableNotFound)
}
fn evaluate_join_expression(
    expression: &Expr,
    combined: &[(String, TableSchema, Row)],
) -> Result<Value, StatementError> {
    match expression {
        Expr::Literal(LiteralValue::Integer(value)) => Ok(Value::Integer(*value)),

        Expr::Literal(LiteralValue::String(value)) => Ok(Value::Text(value.clone())),

        Expr::Literal(LiteralValue::Boolean(value)) => Ok(Value::Bool(*value)),

        Expr::Literal(LiteralValue::Null) => Ok(Value::Null),

        Expr::QualifiedIdentifier { table, column } => joined_value(combined, table, column),

        Expr::BinaryOp { left, op, right } => {
            let left = evaluate_join_expression(left, combined)?;
            let right = evaluate_join_expression(right, combined)?;

            match op {
                BinaryOperator::Eq => Ok(Value::Bool(left == right)),
                BinaryOperator::NotEq => Ok(Value::Bool(left != right)),
                _ => Err(StatementError::UnsupportedExpression),
            }
        }

        _ => Err(StatementError::UnsupportedExpression),
    }
}

fn project_joined_row(
    statement: &SelectStmt,
    combined: &[(String, TableSchema, Row)],
) -> Result<Row, StatementError> {
    let mut projected_values = Vec::new();

    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {
                for (_, _, row) in combined {
                    projected_values.extend(row.values.clone());
                }
            }

            SelectItem::Expr(Expr::QualifiedIdentifier { table, column })
            | SelectItem::AliasedExpr {
                expr: Expr::QualifiedIdentifier { table, column },
                ..
            } => {
                projected_values.push(joined_value(combined, table, column)?);
            }

            SelectItem::Expr(Expr::Identifier(column))
            | SelectItem::AliasedExpr {
                expr: Expr::Identifier(column),
                ..
            } => {
                let mut found = None;

                for (_, _, row) in combined {
                    if let Some(table) = combined.iter().find(|(_, schema, candidate_row)| {
                        std::ptr::eq(candidate_row, row) && column_index(schema, column).is_ok()
                    }) {
                        let (_, schema, _) = table;
                        let index = column_index(schema, column)?;
                        found = Some(row.values[index].clone());
                        break;
                    }
                }

                projected_values.push(found.ok_or(StatementError::ColumnNotFound)?);
            }

            _ => return Err(StatementError::UnsupportedExpression),
        }
    }

    Ok(Row {
        values: projected_values,
    })
}
