use super::expressions;
use crate::btree::{Cursor, LeafNode};
use crate::error::{RustqlError, StatementError};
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

    if statement.limit.is_some()
        && statement.joins.is_empty()
        && statement.group_by.is_empty()
        && statement.having.is_none()
        && statement.order_by.is_none()
        && !statement.columns.iter().any(select_item_has_aggregate)
    {
        return execute_limited_table_scan(statement, database, &base_entry);
    }
    if statement.limit.is_some()
        && statement.joins.len() == 1
        && statement.group_by.is_empty()
        && statement.having.is_none()
        && statement.order_by.is_none()
        && !statement.columns.iter().any(select_item_has_aggregate)
    {
        return execute_limited_join_scan(statement, database, &base_entry);
    }
    if statement.limit.is_some()
        && statement.joins.is_empty()
        && statement.order_by.is_some()
        && statement.group_by.is_empty()
        && statement.having.is_none()
        && !statement.columns.iter().any(select_item_has_aggregate)
    {
        return execute_limited_ordered_table_scan(statement, database, &base_entry);
    }

    let base_rows = read_base_rows(database, &base_entry)?;
    let base_qualifier = statement
        .from_alias
        .as_deref()
        .unwrap_or(&base_entry.schema.name)
        .to_string();
    let mut joined_schemas = vec![base_entry.schema.clone()];
    let mut combined_rows: Vec<Vec<(String, TableSchema, Row)>> = base_rows
        .into_iter()
        .map(|row| vec![(base_qualifier.clone(), base_entry.schema.clone(), row)])
        .collect();

    for join in &statement.joins {
        let join_entry = database
            .table(&join.table)
            .ok_or(StatementError::TableNotFound)?
            .clone();
        joined_schemas.push(join_entry.schema.clone());
        let join_qualifier = join
            .alias
            .as_deref()
            .unwrap_or(&join_entry.schema.name)
            .to_string();

        let join_rows = read_base_rows(database, &join_entry)?;
        let mut next_rows = Vec::new();

        for left in &combined_rows {
            let mut matched = false;

            for right_row in &join_rows {
                let mut combined = left.clone();
                combined.push((
                    join_qualifier.clone(),
                    join_entry.schema.clone(),
                    right_row.clone(),
                ));

                if evaluate_join_expression(&join.on, &combined)? == Value::Bool(true) {
                    next_rows.push(combined);
                    matched = true;
                }
            }

            if join.join_type == crate::sql_parser::JoinType::Left && !matched {
                let mut combined = left.clone();
                combined.push((
                    join_qualifier.clone(),
                    join_entry.schema.clone(),
                    null_row(&join_entry.schema),
                ));
                next_rows.push(combined);
            }
        }

        combined_rows = next_rows;
    }

    // SQL clause order: FROM/JOIN -> WHERE -> GROUP BY/HAVING -> ORDER BY -> LIMIT.
    if let Some(where_clause) = &statement.where_clause {
        let mut filtered = Vec::new();

        for combined in combined_rows {
            if evaluate_join_expression(where_clause, &combined)? == Value::Bool(true) {
                filtered.push(combined);
            }
        }

        combined_rows = filtered;
    }

    let mut validation_rows = combined_rows.clone();
    if validation_rows.is_empty() {
        validation_rows.push(
            std::iter::once((
                base_qualifier.clone(),
                base_entry.schema.clone(),
                null_row(&base_entry.schema),
            ))
            .chain(
                statement
                    .joins
                    .iter()
                    .zip(joined_schemas.iter().skip(1))
                    .map(|(join, schema)| {
                        (
                            join.alias.as_deref().unwrap_or(&schema.name).to_string(),
                            schema.clone(),
                            null_row(schema),
                        )
                    }),
            )
            .collect(),
        );
    }

    for row in &validation_rows {
        for item in &statement.columns {
            match item {
                SelectItem::Wildcard => {}
                SelectItem::Expr(expression)
                | SelectItem::AliasedExpr {
                    expr: expression, ..
                } => {
                    validate_expression_columns(expression, row)?;
                }
            }
        }
        if let Some(having) = &statement.having {
            validate_expression_columns(having, row)?;
        }
        if let Some(order_by) = &statement.order_by {
            validate_order_expression(&order_by.expression, row, &base_qualifier)?;
        }
    }

    for expression in &statement.group_by {
        validate_group_expression(expression)?;
        for combined in &combined_rows {
            evaluate_join_expression(expression, combined)?;
        }
    }

    let has_aggregate = statement.columns.iter().any(select_item_has_aggregate)
        || statement.having.as_ref().is_some_and(contains_aggregate)
        || statement
            .order_by
            .as_ref()
            .is_some_and(|order_by| contains_aggregate(&order_by.expression));

    if statement.having.is_some() && statement.group_by.is_empty() && !has_aggregate {
        return Err(StatementError::UnsupportedExpression.into());
    }

    if !statement.group_by.is_empty() || has_aggregate {
        validate_grouped_projection(statement, &validation_rows)?;
    }

    let mut groups: Vec<Vec<Vec<(String, TableSchema, Row)>>> = Vec::new();
    if statement.group_by.is_empty() {
        if has_aggregate {
            groups.push(combined_rows);
        } else {
            groups.extend(combined_rows.into_iter().map(|row| vec![row]));
        }
    } else {
        for combined in combined_rows {
            let key = statement
                .group_by
                .iter()
                .map(|expression| evaluate_join_expression(expression, &combined))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(group) = groups.iter_mut().find(|group| {
                group.first().is_some_and(|first| {
                    statement
                        .group_by
                        .iter()
                        .map(|expression| evaluate_join_expression(expression, first))
                        .collect::<Result<Vec<_>, _>>()
                        .is_ok_and(|group_key| group_key == key)
                })
            }) {
                group.push(combined);
            } else {
                groups.push(vec![combined]);
            }
        }
    }

    if let Some(having) = &statement.having {
        let mut filtered = Vec::new();
        for group in groups {
            if evaluate_group_expression(having, &group)? == Value::Bool(true) {
                filtered.push(group);
            }
        }
        groups = filtered;
    }

    if let Some(order_by) = &statement.order_by {
        for group in &groups {
            evaluate_order_expression(&order_by.expression, group, &base_qualifier)?;
        }
        groups.sort_by(|left, right| {
            let left_value = evaluate_order_expression(&order_by.expression, left, &base_qualifier);
            let right_value =
                evaluate_order_expression(&order_by.expression, right, &base_qualifier);
            let ordering = match (left_value, right_value) {
                (Ok(left), Ok(right)) => compare_projected_values(&left, &right),
                _ => Ordering::Equal,
            };
            if order_by.descending {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }

    if let Some(limit) = statement.limit {
        groups.truncate(limit);
    }

    let rows = groups
        .iter()
        .map(|group| project_grouped_row(statement, group))
        .collect::<Result<Vec<_>, _>>()?;

    let columns = output_column_names(statement, &joined_schemas)?;

    Ok(QueryResult { columns, rows })
}

fn execute_limited_table_scan(
    statement: &SelectStmt,
    database: &mut Database,
    entry: &TableEntry,
) -> Result<QueryResult, RustqlError> {
    let qualifier = statement
        .from_alias
        .as_deref()
        .unwrap_or(&entry.schema.name)
        .to_owned();
    let validation_row = vec![(
        qualifier.clone(),
        entry.schema.clone(),
        null_row(&entry.schema),
    )];

    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {}
            SelectItem::Expr(expression)
            | SelectItem::AliasedExpr {
                expr: expression, ..
            } => validate_expression_columns(expression, &validation_row)?,
        }
    }
    if let Some(condition) = &statement.where_clause {
        validate_expression_columns(condition, &validation_row)?;
    }

    let columns = output_column_names(statement, std::slice::from_ref(&entry.schema))?;
    let limit = statement.limit.unwrap_or_default();
    let mut rows = Vec::with_capacity(limit.min(1024));

    if limit > 0 {
        if let Some(key) = statement
            .where_clause
            .as_ref()
            .and_then(|condition| primary_key_equality(condition, &entry.schema))
        {
            let mut cursor = Cursor::find(&mut database.pager, entry.root_page_num, key)?;
            let found = if cursor.end_of_table {
                false
            } else {
                let page = cursor.pager.get_page(cursor.page_num)?;
                LeafNode::new(page.as_mut()).key(cursor.cell_num) == key
            };
            if found {
                let bytes = cursor.value()?.to_vec();
                let row = Row::from_bytes_var(&bytes, &entry.schema, cursor.pager)?;
                let combined = vec![(qualifier, entry.schema.clone(), row)];
                let matches = match &statement.where_clause {
                    Some(condition) => {
                        evaluate_join_expression(condition, &combined)? == Value::Bool(true)
                    }
                    None => true,
                };
                if matches {
                    rows.push(project_grouped_row(statement, &[combined])?);
                }
            }
            return Ok(QueryResult { columns, rows });
        }

        let mut cursor = Cursor::table_start(&mut database.pager, entry.root_page_num)?;

        while !cursor.end_of_table && rows.len() < limit {
            let bytes = cursor.value()?.to_vec();
            let row = Row::from_bytes_var(&bytes, &entry.schema, cursor.pager)?;
            let combined = vec![(qualifier.clone(), entry.schema.clone(), row)];

            let matches = match &statement.where_clause {
                Some(condition) => {
                    evaluate_join_expression(condition, &combined)? == Value::Bool(true)
                }
                None => true,
            };

            if matches {
                rows.push(project_grouped_row(statement, &[combined])?);
            }
            cursor.advance()?;
        }
    }

    Ok(QueryResult { columns, rows })
}

fn primary_key_equality(expression: &Expr, schema: &TableSchema) -> Option<u32> {
    let primary_key_index = schema.primary_key_index?;
    let primary_key_name = &schema.columns.get(primary_key_index)?.name;
    match expression {
        Expr::BinaryOp {
            left,
            op: crate::sql_parser::BinaryOperator::Eq,
            right,
        } => {
            let (column, literal) = match (&**left, &**right) {
                (Expr::Identifier(column), Expr::Literal(LiteralValue::Integer(value))) => {
                    (column, *value)
                }
                (Expr::Literal(LiteralValue::Integer(value)), Expr::Identifier(column)) => {
                    (column, *value)
                }
                _ => return None,
            };
            if column.eq_ignore_ascii_case(primary_key_name) {
                u32::try_from(literal).ok()
            } else {
                None
            }
        }
        Expr::BinaryOp {
            left,
            op: crate::sql_parser::BinaryOperator::And,
            right,
        } => primary_key_equality(left, schema).or_else(|| primary_key_equality(right, schema)),
        _ => None,
    }
}

fn execute_limited_join_scan(
    statement: &SelectStmt,
    database: &mut Database,
    left_entry: &TableEntry,
) -> Result<QueryResult, RustqlError> {
    let join = &statement.joins[0];
    let right_entry = database
        .table(&join.table)
        .ok_or(StatementError::TableNotFound)?
        .clone();
    let left_qualifier = statement
        .from_alias
        .as_deref()
        .unwrap_or(&left_entry.schema.name)
        .to_owned();
    let right_qualifier = join
        .alias
        .as_deref()
        .unwrap_or(&right_entry.schema.name)
        .to_owned();
    let validation_row = vec![
        (
            left_qualifier.clone(),
            left_entry.schema.clone(),
            null_row(&left_entry.schema),
        ),
        (
            right_qualifier.clone(),
            right_entry.schema.clone(),
            null_row(&right_entry.schema),
        ),
    ];

    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {}
            SelectItem::Expr(expression)
            | SelectItem::AliasedExpr {
                expr: expression, ..
            } => validate_expression_columns(expression, &validation_row)?,
        }
    }
    validate_expression_columns(&join.on, &validation_row)?;
    if let Some(condition) = &statement.where_clause {
        validate_expression_columns(condition, &validation_row)?;
    }

    let schemas = vec![left_entry.schema.clone(), right_entry.schema.clone()];
    let columns = output_column_names(statement, &schemas)?;
    let limit = statement.limit.unwrap_or_default();
    let mut rows = Vec::with_capacity(limit.min(1024));
    if limit == 0 {
        return Ok(QueryResult { columns, rows });
    }

    let mut left_cursor = Cursor::table_start(&mut database.pager, left_entry.root_page_num)?;
    while !left_cursor.end_of_table && rows.len() < limit {
        let left_page = left_cursor.page_num;
        let left_cell = left_cursor.cell_num;
        let left_bytes = left_cursor.value()?.to_vec();
        let left_row =
            Row::from_bytes_var(&left_bytes, &left_entry.schema, left_cursor.pager)?;
        drop(left_cursor);

        let mut matched = false;
        let mut right_cursor = Cursor::table_start(&mut database.pager, right_entry.root_page_num)?;
        while !right_cursor.end_of_table && rows.len() < limit {
            let right_bytes = right_cursor.value()?.to_vec();
            let right_row = Row::from_bytes_var(
                &right_bytes,
                &right_entry.schema,
                right_cursor.pager,
            )?;
            let combined = vec![
                (
                    left_qualifier.clone(),
                    left_entry.schema.clone(),
                    left_row.clone(),
                ),
                (
                    right_qualifier.clone(),
                    right_entry.schema.clone(),
                    right_row,
                ),
            ];
            if evaluate_join_expression(&join.on, &combined)? == Value::Bool(true) {
                matched = true;
                let passes_where = match &statement.where_clause {
                    Some(condition) => {
                        evaluate_join_expression(condition, &combined)? == Value::Bool(true)
                    }
                    None => true,
                };
                if passes_where {
                    rows.push(project_grouped_row(statement, &[combined])?);
                }
            }
            right_cursor.advance()?;
        }
        drop(right_cursor);

        if join.join_type == crate::sql_parser::JoinType::Left && !matched && rows.len() < limit {
            let combined = vec![
                (left_qualifier.clone(), left_entry.schema.clone(), left_row),
                (
                    right_qualifier.clone(),
                    right_entry.schema.clone(),
                    null_row(&right_entry.schema),
                ),
            ];
            let passes_where = match &statement.where_clause {
                Some(condition) => {
                    evaluate_join_expression(condition, &combined)? == Value::Bool(true)
                }
                None => true,
            };
            if passes_where {
                rows.push(project_grouped_row(statement, &[combined])?);
            }
        }

        left_cursor = Cursor {
            pager: &mut database.pager,
            page_num: left_page,
            cell_num: left_cell,
            end_of_table: false,
        };
        left_cursor.advance()?;
    }

    Ok(QueryResult { columns, rows })
}

fn execute_limited_ordered_table_scan(
    statement: &SelectStmt,
    database: &mut Database,
    entry: &TableEntry,
) -> Result<QueryResult, RustqlError> {
    let qualifier = statement
        .from_alias
        .as_deref()
        .unwrap_or(&entry.schema.name)
        .to_owned();
    let validation_row = vec![(
        qualifier.clone(),
        entry.schema.clone(),
        null_row(&entry.schema),
    )];
    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {}
            SelectItem::Expr(expression)
            | SelectItem::AliasedExpr {
                expr: expression, ..
            } => validate_expression_columns(expression, &validation_row)?,
        }
    }
    if let Some(condition) = &statement.where_clause {
        validate_expression_columns(condition, &validation_row)?;
    }
    let order_by = statement
        .order_by
        .as_ref()
        .ok_or(StatementError::UnsupportedExpression)?;
    validate_order_expression(&order_by.expression, &validation_row, &qualifier)?;

    let columns = output_column_names(statement, std::slice::from_ref(&entry.schema))?;
    let limit = statement.limit.unwrap_or_default();
    let mut ordered: Vec<(Value, Row)> = Vec::with_capacity(limit.min(1024));
    if limit == 0 {
        return Ok(QueryResult {
            columns,
            rows: Vec::new(),
        });
    }

    let mut cursor = Cursor::table_start(&mut database.pager, entry.root_page_num)?;
    while !cursor.end_of_table {
        let bytes = cursor.value()?.to_vec();
        let row = Row::from_bytes_var(&bytes, &entry.schema, cursor.pager)?;
        let combined = vec![(qualifier.clone(), entry.schema.clone(), row)];
        let matches = match &statement.where_clause {
            Some(condition) => evaluate_join_expression(condition, &combined)? == Value::Bool(true),
            None => true,
        };
        if matches {
            let key =
                evaluate_order_expression(&order_by.expression, &[combined.clone()], &qualifier)?;
            let projected = project_grouped_row(statement, &[combined])?;
            let insertion_index = ordered
                .binary_search_by(|(existing, _)| {
                    let ordering = compare_projected_values(existing, &key);
                    if order_by.descending {
                        ordering.reverse()
                    } else {
                        ordering
                    }
                })
                .unwrap_or_else(|index| index);
            ordered.insert(insertion_index, (key, projected));
            if ordered.len() > limit {
                ordered.pop();
            }
        }
        cursor.advance()?;
    }

    Ok(QueryResult {
        columns,
        rows: ordered.into_iter().map(|(_, row)| row).collect(),
    })
}

fn read_base_rows(database: &mut Database, entry: &TableEntry) -> Result<Vec<Row>, RustqlError> {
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

fn output_column_names(
    statement: &SelectStmt,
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
            SelectItem::Expr(Expr::QualifiedIdentifier { table, column }) => {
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
            let index = expressions::column_index(schema, column_name)?;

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
        Expr::Literal(LiteralValue::Integer(value)) => Ok(Value::Integer(*value)),
        Expr::Literal(LiteralValue::String(value)) => Ok(Value::Text(value.clone())),
        Expr::Literal(LiteralValue::Boolean(value)) => Ok(Value::Bool(*value)),
        Expr::Literal(LiteralValue::Null) => Ok(Value::Null),
        Expr::Identifier(name) => {
            let mut found = None;

            for (_table_name, schema, row) in combined {
                if let Ok(index) = expressions::column_index(schema, name) {
                    if found.is_some() {
                        return Err(StatementError::AmbiguousColumn(name.clone()).into());
                    }

                    found = Some(row.values[index].clone());
                }
            }

            found.ok_or(StatementError::ColumnNotFound.into())
        }
        Expr::QualifiedIdentifier { table, column } => joined_value(combined, table, column),
        Expr::UnaryOp { op, expr } => {
            let value = evaluate_join_expression(expr, combined)?;

            match op {
                crate::sql_parser::UnaryOperator::Not => match value {
                    Value::Bool(value) => Ok(Value::Bool(!value)),
                    Value::Null => Ok(Value::Null),
                    _ => Err(StatementError::UnsupportedExpression),
                },
                crate::sql_parser::UnaryOperator::Minus => match value {
                    Value::Integer(value) => value
                        .checked_neg()
                        .map(Value::Integer)
                        .ok_or(StatementError::UnsupportedExpression),
                    Value::Null => Ok(Value::Null),
                    _ => Err(StatementError::UnsupportedExpression),
                },
            }
        }
        Expr::BinaryOp { left, op, right } => {
            let left = evaluate_join_expression(left, combined)?;
            let right = evaluate_join_expression(right, combined)?;

            if left == Value::Null || right == Value::Null {
                return match op {
                    crate::sql_parser::BinaryOperator::Eq
                    | crate::sql_parser::BinaryOperator::NotEq => Ok(Value::Bool(false)),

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
                    | crate::sql_parser::BinaryOperator::Like
                    | crate::sql_parser::BinaryOperator::Plus
                    | crate::sql_parser::BinaryOperator::Minus
                    | crate::sql_parser::BinaryOperator::Star
                    | crate::sql_parser::BinaryOperator::Slash => Ok(Value::Null),
                };
            }

            match op {
                crate::sql_parser::BinaryOperator::And => match (left, right) {
                    (Value::Bool(left), Value::Bool(right)) => Ok(Value::Bool(left && right)),
                    _ => Err(StatementError::UnsupportedExpression),
                },
                crate::sql_parser::BinaryOperator::Or => match (left, right) {
                    (Value::Bool(left), Value::Bool(right)) => Ok(Value::Bool(left || right)),
                    _ => Err(StatementError::UnsupportedExpression),
                },
                crate::sql_parser::BinaryOperator::Eq => Ok(Value::Bool(left == right)),
                crate::sql_parser::BinaryOperator::NotEq => Ok(Value::Bool(left != right)),
                crate::sql_parser::BinaryOperator::Lt
                | crate::sql_parser::BinaryOperator::Gt
                | crate::sql_parser::BinaryOperator::LtEq
                | crate::sql_parser::BinaryOperator::GtEq => {
                    let Some(ordering) = compare_projected_values_optional(&left, &right)? else {
                        return Ok(Value::Null);
                    };

                    let result = match op {
                        crate::sql_parser::BinaryOperator::Lt => ordering == Ordering::Less,
                        crate::sql_parser::BinaryOperator::Gt => ordering == Ordering::Greater,
                        crate::sql_parser::BinaryOperator::LtEq => ordering != Ordering::Greater,
                        crate::sql_parser::BinaryOperator::GtEq => ordering != Ordering::Less,
                        _ => unreachable!(),
                    };

                    Ok(Value::Bool(result))
                }
                crate::sql_parser::BinaryOperator::Like => match (left, right) {
                    (Value::Text(value), Value::Text(pattern)) => {
                        Ok(Value::Bool(expressions::like_matches(&value, &pattern)))
                    }
                    (Value::Null, _) | (_, Value::Null) => Ok(Value::Null),
                    _ => Err(StatementError::UnsupportedExpression),
                },
                crate::sql_parser::BinaryOperator::Plus
                | crate::sql_parser::BinaryOperator::Minus
                | crate::sql_parser::BinaryOperator::Star
                | crate::sql_parser::BinaryOperator::Slash => {
                    let (Value::Integer(left), Value::Integer(right)) = (left, right) else {
                        return Err(StatementError::UnsupportedExpression);
                    };

                    let result = match op {
                        crate::sql_parser::BinaryOperator::Plus => left.checked_add(right),
                        crate::sql_parser::BinaryOperator::Minus => left.checked_sub(right),
                        crate::sql_parser::BinaryOperator::Star => left.checked_mul(right),
                        crate::sql_parser::BinaryOperator::Slash if right != 0 => {
                            left.checked_div(right)
                        }
                        crate::sql_parser::BinaryOperator::Slash => None,
                        _ => unreachable!(),
                    }
                    .ok_or(StatementError::UnsupportedExpression)?;

                    Ok(Value::Integer(result))
                }
            }
        }
        Expr::FunctionCall { name, args } => {
            let arguments = args
                .iter()
                .map(|argument| evaluate_join_expression(argument, combined))
                .collect::<Result<Vec<_>, _>>()?;
            crate::functions::invoke(name, &arguments)
        }
    }
}

fn compare_projected_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Greater,
        (_, Value::Null) => Ordering::Less,
        (Value::Integer(left), Value::Integer(right)) => left.cmp(right),
        (Value::Text(left), Value::Text(right)) => left.cmp(right),
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        _ => Ordering::Equal,
    }
}

fn compare_projected_values_optional(
    left: &Value,
    right: &Value,
) -> Result<Option<Ordering>, StatementError> {
    match (left, right) {
        (Value::Null, _) | (_, Value::Null) => Ok(None),
        (Value::Integer(left), Value::Integer(right)) => Ok(Some(left.cmp(right))),
        (Value::Text(left), Value::Text(right)) => Ok(Some(left.cmp(right))),
        (Value::Bool(left), Value::Bool(right)) => Ok(Some(left.cmp(right))),
        _ => Err(StatementError::UnsupportedExpression),
    }
}

fn project_grouped_row(
    statement: &SelectStmt,
    group: &[Vec<(String, TableSchema, Row)>],
) -> Result<Row, StatementError> {
    let mut projected_values = Vec::new();

    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {
                for (_, _, row) in group.first().ok_or(StatementError::UnsupportedExpression)? {
                    projected_values.extend(row.values.clone());
                }
            }
            SelectItem::Expr(expr) => {
                projected_values.push(evaluate_group_expression(expr, group)?);
            }
            SelectItem::AliasedExpr { expr, .. } => {
                projected_values.push(evaluate_group_expression(expr, group)?);
            }
        }
    }

    Ok(Row {
        values: projected_values,
    })
}

fn select_item_has_aggregate(item: &SelectItem) -> bool {
    match item {
        SelectItem::Wildcard => false,
        SelectItem::Expr(expression)
        | SelectItem::AliasedExpr {
            expr: expression, ..
        } => contains_aggregate(expression),
    }
}

fn contains_aggregate(expression: &Expr) -> bool {
    match expression {
        Expr::FunctionCall { name, args } => {
            is_aggregate_name(name) || args.iter().any(contains_aggregate)
        }
        Expr::UnaryOp { expr, .. } => contains_aggregate(expr),
        Expr::BinaryOp { left, right, .. } => contains_aggregate(left) || contains_aggregate(right),
        _ => false,
    }
}

fn is_aggregate_name(name: &str) -> bool {
    ["COUNT", "SUM", "AVG", "MIN", "MAX"]
        .iter()
        .any(|aggregate| name.eq_ignore_ascii_case(aggregate))
}

fn validate_group_expression(expression: &Expr) -> Result<(), StatementError> {
    if contains_aggregate(expression) {
        return Err(StatementError::UnsupportedExpression);
    }
    Ok(())
}

fn validate_grouped_projection(
    statement: &SelectStmt,
    rows: &[Vec<(String, TableSchema, Row)>],
) -> Result<(), StatementError> {
    let mut grouped_columns = Vec::new();
    for expression in &statement.group_by {
        collect_identifiers(expression, &mut grouped_columns);
    }

    for item in &statement.columns {
        match item {
            SelectItem::Wildcard => {
                return Err(StatementError::UnsupportedExpression);
            }
            SelectItem::Expr(expression)
            | SelectItem::AliasedExpr {
                expr: expression, ..
            } => {
                validate_grouped_expression(expression, &grouped_columns)?;
            }
        }
    }

    if let Some(having) = &statement.having {
        validate_grouped_expression(having, &grouped_columns)?;
    }
    if let Some(order_by) = &statement.order_by {
        validate_grouped_expression(&order_by.expression, &grouped_columns)?;
    }

    for row in rows {
        for item in &statement.columns {
            match item {
                SelectItem::Wildcard => {}
                SelectItem::Expr(expression)
                | SelectItem::AliasedExpr {
                    expr: expression, ..
                } => {
                    validate_expression_columns(expression, row)?;
                }
            }
        }
        if let Some(having) = &statement.having {
            validate_expression_columns(having, row)?;
        }
        if let Some(order_by) = &statement.order_by {
            validate_order_expression(&order_by.expression, row, &row[0].0)?;
        }
    }
    Ok(())
}

fn validate_order_expression(
    expression: &Expr,
    row: &[(String, TableSchema, Row)],
    base_table: &str,
) -> Result<(), StatementError> {
    if let Expr::Identifier(name) = expression {
        joined_value(row, base_table, name)?;
        Ok(())
    } else {
        validate_expression_columns(expression, row)
    }
}

fn evaluate_order_expression(
    expression: &Expr,
    group: &[Vec<(String, TableSchema, Row)>],
    base_table: &str,
) -> Result<Value, StatementError> {
    if let Expr::Identifier(name) = expression {
        return joined_value(
            group.first().ok_or(StatementError::ColumnNotFound)?,
            base_table,
            name,
        );
    }
    evaluate_group_expression(expression, group)
}

fn collect_identifiers(expression: &Expr, identifiers: &mut Vec<Expr>) {
    match expression {
        Expr::Identifier(_) | Expr::QualifiedIdentifier { .. } => {
            identifiers.push(expression.clone());
        }
        Expr::UnaryOp { expr, .. } => collect_identifiers(expr, identifiers),
        Expr::BinaryOp { left, right, .. } => {
            collect_identifiers(left, identifiers);
            collect_identifiers(right, identifiers);
        }
        Expr::FunctionCall { args, .. } => {
            for argument in args {
                collect_identifiers(argument, identifiers);
            }
        }
        Expr::Literal(_) => {}
    }
}

fn validate_grouped_expression(
    expression: &Expr,
    grouped_columns: &[Expr],
) -> Result<(), StatementError> {
    match expression {
        Expr::FunctionCall { name, args } if is_aggregate_name(name) => {
            if args.len() != 1
                || (matches!(args.first(), Some(Expr::Identifier(value)) if value == "*")
                    && !name.eq_ignore_ascii_case("COUNT"))
            {
                return Err(StatementError::UnsupportedExpression);
            }
        }
        Expr::FunctionCall { args, .. } => {
            for argument in args {
                validate_grouped_expression(argument, grouped_columns)?;
            }
        }
        Expr::Identifier(name) if name != "*" => {
            if !grouped_columns.contains(expression) {
                return Err(StatementError::UnsupportedExpression);
            }
        }
        Expr::QualifiedIdentifier { .. } => {
            if !grouped_columns.contains(expression) {
                return Err(StatementError::UnsupportedExpression);
            }
        }
        Expr::UnaryOp { expr, .. } => {
            validate_grouped_expression(expr, grouped_columns)?;
        }
        Expr::BinaryOp { left, right, .. } => {
            validate_grouped_expression(left, grouped_columns)?;
            validate_grouped_expression(right, grouped_columns)?;
        }
        Expr::Literal(_) | Expr::Identifier(_) => {}
    }
    Ok(())
}

fn validate_expression_columns(
    expression: &Expr,
    row: &[(String, TableSchema, Row)],
) -> Result<(), StatementError> {
    match expression {
        Expr::FunctionCall { name, args } if is_aggregate_name(name) => {
            for argument in args {
                if !matches!(argument, Expr::Identifier(value) if value == "*") {
                    evaluate_join_expression(argument, row)?;
                }
            }
        }
        Expr::FunctionCall { args, .. } => {
            for argument in args {
                if !matches!(argument, Expr::Identifier(value) if value == "*") {
                    validate_expression_columns(argument, row)?;
                }
            }
        }
        Expr::UnaryOp { expr, .. } => validate_expression_columns(expr, row)?,
        Expr::BinaryOp { left, right, .. } => {
            validate_expression_columns(left, row)?;
            validate_expression_columns(right, row)?;
        }
        Expr::Identifier(name) if name == "*" => {}
        Expr::Identifier(_) | Expr::QualifiedIdentifier { .. } => {
            evaluate_join_expression(expression, row)?;
        }
        Expr::Literal(_) => {}
    }
    Ok(())
}

fn evaluate_group_expression(
    expression: &Expr,
    group: &[Vec<(String, TableSchema, Row)>],
) -> Result<Value, StatementError> {
    match expression {
        Expr::FunctionCall { name, args } if is_aggregate_name(name) => {
            evaluate_aggregate(name, args, group)
        }
        Expr::FunctionCall { name, args } if contains_aggregate(expression) => {
            let values = args
                .iter()
                .map(|argument| evaluate_group_expression(argument, group))
                .collect::<Result<Vec<_>, _>>()?;
            crate::functions::invoke(name, &values)
        }
        Expr::BinaryOp { left, op, right } if contains_aggregate(expression) => {
            let left = evaluate_group_expression(left, group)?;
            let right = evaluate_group_expression(right, group)?;
            evaluate_binary_values(left, op, right)
        }
        Expr::UnaryOp { op, expr } if contains_aggregate(expression) => {
            match (op, evaluate_group_expression(expr, group)?) {
                (crate::sql_parser::UnaryOperator::Not, Value::Bool(value)) => {
                    Ok(Value::Bool(!value))
                }
                (crate::sql_parser::UnaryOperator::Not, Value::Null) => Ok(Value::Null),
                (crate::sql_parser::UnaryOperator::Minus, Value::Integer(value)) => value
                    .checked_neg()
                    .map(Value::Integer)
                    .ok_or(StatementError::UnsupportedExpression),
                _ => Err(StatementError::UnsupportedExpression),
            }
        }
        _ => match group.first() {
            Some(row) => evaluate_join_expression(expression, row),
            None => evaluate_constant_expression(expression),
        },
    }
}

fn evaluate_constant_expression(expression: &Expr) -> Result<Value, StatementError> {
    match expression {
        Expr::Literal(LiteralValue::Integer(value)) => Ok(Value::Integer(*value)),
        Expr::Literal(LiteralValue::String(value)) => Ok(Value::Text(value.clone())),
        Expr::Literal(LiteralValue::Boolean(value)) => Ok(Value::Bool(*value)),
        Expr::Literal(LiteralValue::Null) => Ok(Value::Null),
        Expr::UnaryOp { op, expr } => {
            let value = evaluate_constant_expression(expr)?;
            match (op, value) {
                (crate::sql_parser::UnaryOperator::Not, Value::Bool(value)) => {
                    Ok(Value::Bool(!value))
                }
                (crate::sql_parser::UnaryOperator::Not, Value::Null) => Ok(Value::Null),
                (crate::sql_parser::UnaryOperator::Minus, Value::Integer(value)) => value
                    .checked_neg()
                    .map(Value::Integer)
                    .ok_or(StatementError::UnsupportedExpression),
                _ => Err(StatementError::UnsupportedExpression),
            }
        }
        Expr::BinaryOp { left, op, right } => evaluate_binary_values(
            evaluate_constant_expression(left)?,
            op,
            evaluate_constant_expression(right)?,
        ),
        _ => Err(StatementError::UnsupportedExpression),
    }
}

fn evaluate_aggregate(
    name: &str,
    args: &[Expr],
    group: &[Vec<(String, TableSchema, Row)>],
) -> Result<Value, StatementError> {
    let is_count = name.eq_ignore_ascii_case("COUNT");
    if args.len() != 1 {
        return Err(StatementError::UnsupportedExpression);
    }
    let count_star = matches!(&args[0], Expr::Identifier(value) if value == "*");
    if count_star && !is_count {
        return Err(StatementError::UnsupportedExpression);
    }

    let mut values = Vec::new();
    if count_star {
        return i64::try_from(group.len())
            .map(Value::Integer)
            .map_err(|_| StatementError::UnsupportedExpression);
    }
    for row in group {
        let value = evaluate_join_expression(&args[0], row)?;
        if value != Value::Null {
            values.push(value);
        }
    }

    if is_count {
        return i64::try_from(values.len())
            .map(Value::Integer)
            .map_err(|_| StatementError::UnsupportedExpression);
    }
    if values.is_empty() {
        return Ok(Value::Null);
    }

    match name.to_ascii_uppercase().as_str() {
        "SUM" | "AVG" => {
            let sum = values
                .iter()
                .try_fold(0i64, |sum, value| match value {
                    Value::Integer(value) => sum.checked_add(*value),
                    _ => None,
                })
                .ok_or(StatementError::UnsupportedExpression)?;
            if name.eq_ignore_ascii_case("AVG") {
                Ok(Value::Integer(sum / values.len() as i64))
            } else {
                Ok(Value::Integer(sum))
            }
        }
        "MIN" | "MAX" => {
            let mut result = values[0].clone();
            for value in values.iter().skip(1) {
                let ordering = compare_projected_values_optional(&result, value)?
                    .ok_or(StatementError::UnsupportedExpression)?;
                if (name.eq_ignore_ascii_case("MIN") && ordering == Ordering::Greater)
                    || (name.eq_ignore_ascii_case("MAX") && ordering == Ordering::Less)
                {
                    result = value.clone();
                }
            }
            Ok(result)
        }
        _ => Err(StatementError::UnsupportedExpression),
    }
}

fn evaluate_binary_values(
    left: Value,
    op: &crate::sql_parser::BinaryOperator,
    right: Value,
) -> Result<Value, StatementError> {
    use crate::sql_parser::BinaryOperator as Op;
    if left == Value::Null || right == Value::Null {
        return match op {
            Op::And if left == Value::Bool(false) || right == Value::Bool(false) => {
                Ok(Value::Bool(false))
            }
            Op::Or if left == Value::Bool(true) || right == Value::Bool(true) => {
                Ok(Value::Bool(true))
            }
            Op::Eq | Op::NotEq => Ok(Value::Bool(false)),
            _ => Ok(Value::Null),
        };
    }
    match op {
        Op::And => match (left, right) {
            (Value::Bool(left), Value::Bool(right)) => Ok(Value::Bool(left && right)),
            _ => Err(StatementError::UnsupportedExpression),
        },
        Op::Or => match (left, right) {
            (Value::Bool(left), Value::Bool(right)) => Ok(Value::Bool(left || right)),
            _ => Err(StatementError::UnsupportedExpression),
        },
        Op::Eq => Ok(Value::Bool(left == right)),
        Op::NotEq => Ok(Value::Bool(left != right)),
        Op::Like => match (left, right) {
            (Value::Text(value), Value::Text(pattern)) => {
                Ok(Value::Bool(expressions::like_matches(&value, &pattern)))
            }
            _ => Err(StatementError::UnsupportedExpression),
        },
        Op::Lt | Op::Gt | Op::LtEq | Op::GtEq => {
            let ordering = compare_projected_values_optional(&left, &right)?
                .ok_or(StatementError::UnsupportedExpression)?;
            Ok(Value::Bool(match op {
                Op::Lt => ordering == Ordering::Less,
                Op::Gt => ordering == Ordering::Greater,
                Op::LtEq => ordering != Ordering::Greater,
                Op::GtEq => ordering != Ordering::Less,
                _ => unreachable!(),
            }))
        }
        Op::Plus | Op::Minus | Op::Star | Op::Slash => {
            let (Value::Integer(left), Value::Integer(right)) = (left, right) else {
                return Err(StatementError::UnsupportedExpression);
            };
            let value = match op {
                Op::Plus => left.checked_add(right),
                Op::Minus => left.checked_sub(right),
                Op::Star => left.checked_mul(right),
                Op::Slash if right != 0 => left.checked_div(right),
                Op::Slash => None,
                _ => unreachable!(),
            }
            .ok_or(StatementError::UnsupportedExpression)?;
            Ok(Value::Integer(value))
        }
    }
}
