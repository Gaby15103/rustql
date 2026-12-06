pub mod btree;
pub mod compiler;
pub mod error;
pub mod functions;
pub mod meta;
pub mod repl;
pub mod sql_parser;
pub mod storage;
pub mod vm;
pub use error::*;
pub use functions::register_scalar_function;

pub fn execute_sql(
    database: &mut storage::Database,
    sql: &str,
) -> Result<Vec<vm::StatementResult>, RustqlError> {
    let tokens = sql_parser::Lexer::new(sql)
        .tokenize()
        .map_err(ParseError::Lex)?;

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
                    database.commit()?;
                }
            },
            Err(error) => {
                if implicit_transaction {
                    database.rollback()?;
                }else{
                    database.restore_savepoint(savepoint);
                }
                return Err(error);
            }
        }
    }

    Ok(results)
}
