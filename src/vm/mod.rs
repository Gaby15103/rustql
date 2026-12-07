use crate::error::RustqlError;
use crate::sql_parser::Statement;
use crate::storage::Database;

pub mod dml;
pub mod select;

mod constraints;
mod expressions;

#[derive(Debug)]
pub enum StatementResult {
    /// A SELECT statement result.
    Query(QueryResult),
    /// A non-query statement and its affected-row count.
    Command { rows_affected: usize },
}

/// The projected columns and rows returned by a SELECT statement.
#[derive(Debug)]
pub struct QueryResult {
    /// Names corresponding to each value in returned rows.
    pub columns: Vec<String>,
    /// Materialized result rows.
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
        Statement::AlterTable(statement) => {
            let affected_row = dml::execute_alter_table(statement, database)?;
            Ok(StatementResult::Command { rows_affected: affected_row  })
        }
        Statement::Insert(statement) => {
            let rows_affected = dml::execute_insert(statement, database)?;
            Ok(StatementResult::Command { rows_affected })
        }
        Statement::Select(statement) => Ok(StatementResult::Query(select::execute_select(
            statement, database,
        )?)),
        Statement::Update(statement) => {
            let rows_affected = dml::execute_update(statement, database)?;
            Ok(StatementResult::Command { rows_affected })
        }
        Statement::Delete(statement) => {
            let rows_affected = dml::execute_delete(statement, database)?;
            Ok(StatementResult::Command { rows_affected })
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
