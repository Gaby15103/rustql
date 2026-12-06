use crate::error::StatementError;
use crate::sql_parser::{
    BinaryOperator, Expr, LiteralValue, UnaryOperator,
};
use crate::storage::{Row, TableSchema, Value};
use std::cmp::Ordering;

pub(crate) fn column_index(
    schema: &TableSchema,
    name: &str,
) -> Result<usize, StatementError> {
    schema
        .columns
        .iter()
        .position(|column| {
            column.name.eq_ignore_ascii_case(name)
        })
        .ok_or(StatementError::ColumnNotFound)
}

pub(crate) fn validate_select_expr(
    expression: &Expr,
    schema: &TableSchema,
) -> Result<(), StatementError> {
    match expression {
        Expr::Identifier(name) => {
            column_index(schema, name)?;
        }
        Expr::QualifiedIdentifier { table, column } => {
            if !schema.name.eq_ignore_ascii_case(table) {
                return Err(StatementError::TableNotFound);
            }

            column_index(schema, column)?;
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

pub(crate) fn evaluate_condition(
    expression: &Expr,
    row: &Row,
    schema: &TableSchema,
) -> Result<bool, StatementError> {
    match evaluate_value(expression, row, schema)? {
        Value::Bool(value) => Ok(value),
        Value::Null => Ok(false),
        _ => Err(StatementError::UnsupportedExpression),
    }
}

pub(crate) fn evaluate_value(
    expression: &Expr,
    row: &Row,
    schema: &TableSchema,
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
            let index = column_index(schema, name)?;
            Ok(row.values[index].clone())
        }
        Expr::QualifiedIdentifier { table, column } => {
            if !schema.name.eq_ignore_ascii_case(table) {
                return Err(StatementError::TableNotFound);
            }

            let index = column_index(schema, column)?;
            Ok(row.values[index].clone())
        }
        Expr::UnaryOp { op, expr } => {
            let value = evaluate_value(expr, row, schema)?;

            match (op, value) {
                (UnaryOperator::Not, Value::Bool(value)) => {
                    Ok(Value::Bool(!value))
                }
                (UnaryOperator::Not, Value::Null) => Ok(Value::Null),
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
                BinaryOperator::And => {
                    match (left, right) {
                        (Value::Bool(left), Value::Bool(right)) => {
                            Ok(Value::Bool(left && right))
                        }
                        _ => Err(StatementError::UnsupportedExpression),
                    }
                }
                BinaryOperator::Or => {
                    match (left, right) {
                        (Value::Bool(left), Value::Bool(right)) => {
                            Ok(Value::Bool(left || right))
                        }
                        _ => Err(StatementError::UnsupportedExpression),
                    }
                }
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
                        return Ok(Value::Null);
                    };

                    let result = match op {
                        BinaryOperator::Lt => {
                            ordering == Ordering::Less
                        }
                        BinaryOperator::Gt => {
                            ordering == Ordering::Greater
                        }
                        BinaryOperator::LtEq => {
                            ordering != Ordering::Greater
                        }
                        BinaryOperator::GtEq => {
                            ordering != Ordering::Less
                        }
                        _ => unreachable!(),
                    };

                    Ok(Value::Bool(result))
                }
                BinaryOperator::Like => match (left, right) {
                    (Value::Text(value), Value::Text(pattern)) => {
                        Ok(Value::Bool(like_matches(&value, &pattern)))
                    }
                    (Value::Null, _) | (_, Value::Null) => Ok(Value::Null),
                    _ => Err(StatementError::UnsupportedExpression),
                },
                BinaryOperator::Plus
                | BinaryOperator::Minus
                | BinaryOperator::Star
                | BinaryOperator::Slash => {
                    let (Value::Integer(left), Value::Integer(right)) =
                        (left, right)
                    else {
                        return Err(
                            StatementError::UnsupportedExpression
                        );
                    };

                    let result = match op {
                        BinaryOperator::Plus => {
                            left.checked_add(right)
                        }
                        BinaryOperator::Minus => {
                            left.checked_sub(right)
                        }
                        BinaryOperator::Star => {
                            left.checked_mul(right)
                        }
                        BinaryOperator::Slash if right != 0 => {
                            left.checked_div(right)
                        }
                        BinaryOperator::Slash => None,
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
                .map(|argument| evaluate_value(argument, row, schema))
                .collect::<Result<Vec<_>, _>>()?;
            crate::functions::invoke(name, &arguments)
        }
    }
}

pub(crate) fn like_matches(value: &str, pattern: &str) -> bool {
    let value = value.chars().collect::<Vec<_>>();
    let pattern = pattern.chars().collect::<Vec<_>>();
    let mut previous = vec![false; value.len() + 1];
    previous[0] = true;

    for token in pattern {
        let mut current = vec![false; value.len() + 1];
        match token {
            '%' => {
                current[0] = previous[0];
                for index in 1..=value.len() {
                    current[index] = previous[index] || current[index - 1];
                }
            }
            '_' => {
                for index in 1..=value.len() {
                    current[index] = previous[index - 1];
                }
            }
            literal => {
                for index in 1..=value.len() {
                    current[index] =
                        previous[index - 1] && value[index - 1] == literal;
                }
            }
        }
        previous = current;
    }

    previous[value.len()]
}

pub(crate) fn compare_values(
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

pub(crate) fn compare_for_order(
    left: &Value,
    right: &Value,
) -> Ordering {
    match compare_values(left, right) {
        Ok(Some(ordering)) => ordering,
        Ok(None) => match (left, right) {
            (Value::Null, Value::Null) => Ordering::Equal,
            (Value::Null, _) => Ordering::Greater,
            (_, Value::Null) => Ordering::Less,
            _ => Ordering::Equal,
        },
        Err(_) => Ordering::Equal,
    }
}