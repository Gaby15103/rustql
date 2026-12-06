use super::expressions;
use crate::btree::Cursor;
use crate::error::{RustqlError, StatementError, StorageError};
use crate::sql_parser::{Expr, LiteralValue, SelectItem, SelectStmt};
use crate::storage::{Database, Row, TableEntry, TableSchema, Value};
use std::cmp::Ordering;

use super::QueryResult;

pub(crate) fn execute_select(
    statement: &SelectStmt,
    database: &mut Database,
) -> Result<QueryResult, RustqlError> {
    let base_entry = database
        .table(&statement.from)
        .ok_or(StatementError::TableNotFound)?
        .clone();

    let base_rows = read_base_rows(database, &base_entry)?;
    let mut joined_schemas = vec![base_entry.schema.clone()];
    let mut combined_rows: Vec<Vec<(String, TableSchema, Row)>> = base_rows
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

        let join_rows = read_base_rows(database, &join_entry)?;
        let mut next_rows = Vec::new();

        for left in &combined_rows {
            let mut matched = false;

            for right_row in &join_rows {
                let mut combined = left.clone();
                combined.push((
                    join_entry.schema.name.clone(),
                    join_entry.schema.clone(),
                    right_row.clone(),
                ));

                if evaluate_join_expression(&join.on, &combined)?
                    == Value::Bool(true)
                {
                    next_rows.push(combined);
                    matched = true;
                }
            }

            if join.join_type == crate::sql_parser::JoinType::Left
                && !matched
            {
                let mut combined = left.clone();
                combined.push((
                    join_entry.schema.name.clone(),
                    join_entry.schema.clone(),
                    null_row(&join_entry.schema),
                ));
                next_rows.push(combined);
            }
        }

        combined_rows = next_rows;
    }

    // SQL clause order: FROM/JOIN -> WHERE -> ORDER BY -> LIMIT.
    if let Some(where_clause) = &statement.where_clause {
        let mut filtered = Vec::new();

        for combined in combined_rows {
            if evaluate_join_expression(where_clause, &combined)?
                == Value::Bool(true)
            {
                filtered.push(combined);
            }
        }

        combined_rows = filtered;
    }

    if let Some(order_by) = &statement.order_by {
        for combined in &combined_rows {
            let mut found = false;

            for (table, schema, row) in combined {
                if table.eq_ignore_ascii_case(&base_entry.schema.name)
                    && expressions::column_index(
                    schema,
                    &order_by.column,
                )
                    .is_ok()
                {
                    found = true;
                    break;
                }
            }

            if !found {
                for (table, schema, row) in combined {
                    let _ = (table, schema, row);
                }

                return Err(
                    StatementError::ColumnNotFound.into(),
                );
            }
        }

        combined_rows.sort_by(|left, right| {
            let left_value = joined_value(
                left,
                &base_entry.schema.name,
                &order_by.column,
            )
                .map_err(|_| StatementError::ColumnNotFound);

            let right_value = joined_value(
                right,
                &base_entry.schema.name,
                &order_by.column,
            )
                .map_err(|_| StatementError::ColumnNotFound);

            match (left_value, right_value) {
                (Ok(left), Ok(right)) => {
                    let ordering =
                        compare_projected_values(&left, &right);

                    if order_by.descending {
                        ordering.reverse()
                    } else {
                        ordering
                    }
                }
                _ => Ordering::Equal,
            }
        });
    }

    if let Some(limit) = statement.limit {
        combined_rows.truncate(limit);
    }

    let rows = combined_rows
        .iter()
        .map(|combined| project_joined_row(statement, combined))
        .collect::<Result<Vec<_>, _>>()?;

    let columns = output_column_names(statement, &base_entry, &joined_schemas)?;

    Ok(QueryResult { columns, rows })
}

fn read_base_rows(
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

fn output_column_names(
    statement: &SelectStmt,
    base_entry: &TableEntry,
    joined_schemas: &[TableSchema],
) -> Result<Vec<String>, RustqlError> {
    let mut columns = Vec::new();

    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {
                for schema in joined_schemas {
                    for column in &schema.columns {
                        columns.push(format!("{}.{}", schema.name, column.name));
                    }
                }
            }
            SelectItem::Expr(Expr::Identifier(name)) => {
                columns.push(name.clone());
            }
            SelectItem::Expr(Expr::QualifiedIdentifier {
                                 table,
                                 column,
                             }) => {
                columns.push(format!("{table}.{column}"));
            }
            SelectItem::Expr(_) => {
                columns.push("expression".to_string());
            }
            SelectItem::AliasedExpr { alias, .. } => {
                columns.push(alias.clone());
            }
        }
    }

    // Validate wildcard-free projections against the base table.
    for item in &statement.columns {
        if let SelectItem::Expr(Expr::Identifier(name)) = item {
            expressions::column_index(&base_entry.schema, name)?;
        }

        if let SelectItem::Expr(
            Expr::QualifiedIdentifier { table, column },
        ) = item
        {
            if !base_entry.schema.name.eq_ignore_ascii_case(table) {
                return Err(StatementError::TableNotFound.into());
            }

            expressions::column_index(&base_entry.schema, column)?;
        }

        if let SelectItem::AliasedExpr {
            expr:
            Expr::Identifier(name)
            | Expr::QualifiedIdentifier {
                table: _,
                column: name,
            },
            ..
        } = item
        {
            expressions::column_index(&base_entry.schema, name)?;
        }
    }

    Ok(columns)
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
            let index =
                expressions::column_index(schema, column_name)?;

            return Ok(row.values[index].clone());
        }
    }

    Err(StatementError::ColumnNotFound)
}

fn evaluate_join_expression(
    expression: &Expr,
    combined: &[(String, TableSchema, Row)],
) -> Result<Value, StatementError> {
    match expression {
        Expr::Literal(LiteralValue::Integer(value)) => {
            Ok(Value::Integer(*value))
        }
        Expr::Literal(LiteralValue::String(value)) => {
            Ok(Value::Text(value.clone()))
        }
        Expr::Literal(LiteralValue::Boolean(value)) => {
            Ok(Value::Bool(*value))
        }
        Expr::Literal(LiteralValue::Null) => Ok(Value::Null),
        Expr::Identifier(name) => {
            let mut found = None;

            for (_table_name, schema, row) in combined {
                if let Ok(index) = expressions::column_index(schema, name) {
                    if found.is_some() {
                        return Err(
                            StatementError::AmbiguousColumn(name.clone()).into(),
                        );
                    }

                    found = Some(row.values[index].clone());
                }
            }

            found.ok_or(StatementError::ColumnNotFound.into())
        }
        Expr::QualifiedIdentifier { table, column } => {
            joined_value(combined, table, column)
        }
        Expr::UnaryOp { op, expr } => {
            let value =
                evaluate_join_expression(expr, combined)?;

            match op {
                crate::sql_parser::UnaryOperator::Not => {
                    match value {
                        Value::Bool(value) => {
                            Ok(Value::Bool(!value))
                        }
                        Value::Null => Ok(Value::Null),
                        _ => Err(
                            StatementError::UnsupportedExpression
                        ),
                    }
                }
                crate::sql_parser::UnaryOperator::Minus => {
                    match value {
                        Value::Integer(value) => value
                            .checked_neg()
                            .map(Value::Integer)
                            .ok_or(
                                StatementError::UnsupportedExpression,
                            ),
                        Value::Null => Ok(Value::Null),
                        _ => Err(
                            StatementError::UnsupportedExpression
                        ),
                    }
                }
            }
        }
        Expr::BinaryOp { left, op, right } => {
            let left =
                evaluate_join_expression(left, combined)?;
            let right =
                evaluate_join_expression(right, combined)?;

            if left == Value::Null || right == Value::Null {
                return match op {
                    crate::sql_parser::BinaryOperator::Eq
                    | crate::sql_parser::BinaryOperator::NotEq => {
                        Ok(Value::Bool(false))
                    }

                    crate::sql_parser::BinaryOperator::And => {
                        if left == Value::Bool(false) || right == Value::Bool(false) {
                            Ok(Value::Bool(false))
                        } else {
                            Ok(Value::Null)
                        }
                    }

                    crate::sql_parser::BinaryOperator::Or => {
                        if left == Value::Bool(true) || right == Value::Bool(true) {
                            Ok(Value::Bool(true))
                        } else {
                            Ok(Value::Null)
                        }
                    }

                    // Relational and arithmetic operations propagate NULL.
                    crate::sql_parser::BinaryOperator::Lt
                    | crate::sql_parser::BinaryOperator::Gt
                    | crate::sql_parser::BinaryOperator::LtEq
                    | crate::sql_parser::BinaryOperator::GtEq
                    | crate::sql_parser::BinaryOperator::Plus
                    | crate::sql_parser::BinaryOperator::Minus
                    | crate::sql_parser::BinaryOperator::Star
                    | crate::sql_parser::BinaryOperator::Slash => Ok(Value::Null),
                };
            }

            match op {
                crate::sql_parser::BinaryOperator::And => {
                    match (left, right) {
                        (Value::Bool(left), Value::Bool(right)) => {
                            Ok(Value::Bool(left && right))
                        }
                        _ => Err(
                            StatementError::UnsupportedExpression
                        ),
                    }
                }
                crate::sql_parser::BinaryOperator::Or => {
                    match (left, right) {
                        (Value::Bool(left), Value::Bool(right)) => {
                            Ok(Value::Bool(left || right))
                        }
                        _ => Err(
                            StatementError::UnsupportedExpression
                        ),
                    }
                }
                crate::sql_parser::BinaryOperator::Eq => {
                    Ok(Value::Bool(left == right))
                }
                crate::sql_parser::BinaryOperator::NotEq => {
                    Ok(Value::Bool(left != right))
                }
                crate::sql_parser::BinaryOperator::Lt
                | crate::sql_parser::BinaryOperator::Gt
                | crate::sql_parser::BinaryOperator::LtEq
                | crate::sql_parser::BinaryOperator::GtEq => {
                    let Some(ordering) =
                        compare_projected_values_optional(
                            &left,
                            &right,
                        )?
                    else {
                        return Ok(Value::Null);
                    };

                    let result = match op {
                        crate::sql_parser::BinaryOperator::Lt => {
                            ordering == Ordering::Less
                        }
                        crate::sql_parser::BinaryOperator::Gt => {
                            ordering == Ordering::Greater
                        }
                        crate::sql_parser::BinaryOperator::LtEq => {
                            ordering != Ordering::Greater
                        }
                        crate::sql_parser::BinaryOperator::GtEq => {
                            ordering != Ordering::Less
                        }
                        _ => unreachable!(),
                    };

                    Ok(Value::Bool(result))
                }
                crate::sql_parser::BinaryOperator::Plus
                | crate::sql_parser::BinaryOperator::Minus
                | crate::sql_parser::BinaryOperator::Star
                | crate::sql_parser::BinaryOperator::Slash => {
                    let (Value::Integer(left), Value::Integer(right)) =
                        (left, right)
                    else {
                        return Err(
                            StatementError::UnsupportedExpression
                        );
                    };

                    let result = match op {
                        crate::sql_parser::BinaryOperator::Plus => {
                            left.checked_add(right)
                        }
                        crate::sql_parser::BinaryOperator::Minus => {
                            left.checked_sub(right)
                        }
                        crate::sql_parser::BinaryOperator::Star => {
                            left.checked_mul(right)
                        }
                        crate::sql_parser::BinaryOperator::Slash
                        if right != 0 =>
                            {
                                left.checked_div(right)
                            }
                        crate::sql_parser::BinaryOperator::Slash => {
                            None
                        }
                        _ => unreachable!(),
                    }
                        .ok_or(
                            StatementError::UnsupportedExpression,
                        )?;

                    Ok(Value::Integer(result))
                }
            }
        }
        Expr::FunctionCall { .. } => {
            Err(StatementError::UnsupportedExpression)
        }
    }
}

fn compare_projected_values(
    left: &Value,
    right: &Value,
) -> Ordering {
    match (left, right) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Greater,
        (_, Value::Null) => Ordering::Less,
        (Value::Integer(left), Value::Integer(right)) => {
            left.cmp(right)
        }
        (Value::Text(left), Value::Text(right)) => {
            left.cmp(right)
        }
        (Value::Bool(left), Value::Bool(right)) => {
            left.cmp(right)
        }
        _ => Ordering::Equal,
    }
}

fn compare_projected_values_optional(
    left: &Value,
    right: &Value,
) -> Result<Option<Ordering>, StatementError> {
    match (left, right) {
        (Value::Null, _) | (_, Value::Null) => Ok(None),
        (Value::Integer(left), Value::Integer(right)) => {
            Ok(Some(left.cmp(right)))
        }
        (Value::Text(left), Value::Text(right)) => {
            Ok(Some(left.cmp(right)))
        }
        (Value::Bool(left), Value::Bool(right)) => {
            Ok(Some(left.cmp(right)))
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
            SelectItem::Expr(expr) => {
                projected_values.push(
                    evaluate_join_expression(expr, combined)?,
                );
            }
            SelectItem::AliasedExpr { expr, .. } => {
                projected_values.push(
                    evaluate_join_expression(expr, combined)?,
                );
            }
        }
    }

    Ok(Row {
        values: projected_values,
    })
}