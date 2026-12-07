pub mod btree;
pub mod compiler;
pub mod error;
pub mod functions;
pub mod meta;
pub mod query;
pub mod repl;
pub mod sql_parser;
pub mod storage;
pub mod vm;
pub use error::*;
pub use functions::register_scalar_function;
pub use query::{Comparison, Filter, OrderBy, Query, SortDirection};

pub fn execute_sql(
    database: &mut storage::Database,
    sql: &str,
) -> Result<Vec<vm::StatementResult>, RustqlError> {
    let tokens = sql_parser::Lexer::new(sql)
        .tokenize()
        .map_err(ParseError::Lex)?;
    execute_tokens(database, tokens)
}

pub fn execute_sql_with_params(
    database: &mut storage::Database,
    sql: &str,
    parameters: &[storage::Value],
) -> Result<Vec<vm::StatementResult>, RustqlError> {
    let mut tokens = sql_parser::Lexer::new(sql)
        .tokenize()
        .map_err(ParseError::Lex)?;

    let expected = tokens
        .iter()
        .filter(|token| matches!(token, sql_parser::Token::Parameter(_)))
        .count();
    if expected != parameters.len() {
        return Err(StatementError::ParameterCountMismatch {
            expected,
            actual: parameters.len(),
        }
        .into());
    }

    for token in &mut tokens {
        let sql_parser::Token::Parameter(index) = token else {
            continue;
        };
        *token = match &parameters[*index] {
            storage::Value::Integer(value) => sql_parser::Token::Number(*value),
            storage::Value::Text(value) => sql_parser::Token::StringLiteral(value.clone()),
            storage::Value::Bool(true) => sql_parser::Token::Keyword(sql_parser::Keyword::True),
            storage::Value::Bool(false) => sql_parser::Token::Keyword(sql_parser::Keyword::False),
            storage::Value::Null => sql_parser::Token::Keyword(sql_parser::Keyword::Null),
        };
    }

    execute_tokens(database, tokens)
}

fn execute_tokens(
    database: &mut storage::Database,
    tokens: Vec<sql_parser::Token>,
) -> Result<Vec<vm::StatementResult>, RustqlError> {
    let statements = sql_parser::Parser::new(tokens)
        .parse_statements()
        .map_err(ParseError::Syntax)?;

    let mut results = Vec::with_capacity(statements.len());

    for statement in &statements {
        database.ensure_recovered()?;
        let savepoint = database.transaction_savepoint();
        let implicit_transaction = statement.is_write() && !database.is_transaction_active();

        if implicit_transaction {
            database.begin()?;
        }

        match vm::execute_statement(statement, database) {
            Ok(result) => {
                results.push(result);
                if implicit_transaction {
                    if let Err(error) = database.commit() {
                        if !database.recovery_required && database.is_transaction_active() {
                            database.rollback()?;
                        }
                        return Err(error);
                    }
                }
            }
            Err(error) => {
                if implicit_transaction {
                    database.rollback()?;
                } else if !statement.is_transaction_control() {
                    database.restore_savepoint(savepoint);
                }
                return Err(error);
            }
        }
    }

    Ok(results)
}
