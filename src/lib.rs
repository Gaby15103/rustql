// src/lib.rs
pub mod btree;
pub mod compiler;
pub mod meta;
pub mod repl;
pub mod sql_parser;
pub mod storage;
pub mod vm;
pub mod error;
pub use error::*;

pub fn execute_sql(database: &mut storage::Database, sql: &str) -> Result<Vec<vm::StatementResult>, RustqlError> {
    let tokens = sql_parser::Lexer::new(sql)
        .tokenize()
        .map_err(ParseError::Lex)?;

    let statements = sql_parser::Parser::new(tokens)
        .parse_statements()
        .map_err(ParseError::Syntax)?;

    let mut results = Vec::with_capacity(statements.len());

    for statement in &statements {
        let savepoint = database.transaction_savepoint();

        match vm::execute_statement(statement, database) {
            Ok(result) => results.push(result),
            Err(error) => {
                database.restore_savepoint(savepoint);
                return Err(error);
            }
        }
    }

    Ok(results)
}