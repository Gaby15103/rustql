use crate::error::RustqlError;
use crate::sql_parser::Statement;
use crate::storage::Database;

pub mod dml;
pub mod select;

mod constraints;
mod expressions;

#[derive(Debug)]
pub enum StatementResult {
    Query(QueryResult),
    Command { rows_affected: usize },
}

#[derive(Debug)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<crate::storage::Row>,
}

pub fn execute_statement(
    statement: &Statement,
    database: &mut Database,
) -> Result<StatementResult, RustqlError> {
    match statement {
        Statement::CreateTable(statement) => {
            dml::execute_create_table(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::Insert(statement) => {
            dml::execute_insert(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 1 })
        }
        Statement::Select(statement) => {
            Ok(StatementResult::Query(
                select::execute_select(statement, database)?,
            ))
        }
        Statement::Update(statement) => {
            dml::execute_update(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::Delete(statement) => {
            dml::execute_delete(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::DropTable(statement) => {
            dml::execute_drop_table(statement, database)?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::Begin => {
            database.begin()?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::Commit => {
            database.commit()?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
        Statement::Rollback => {
            database.rollback()?;
            Ok(StatementResult::Command { rows_affected: 0 })
        }
    }
}