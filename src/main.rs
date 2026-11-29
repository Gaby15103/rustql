mod btree;
mod compiler;
mod meta;
mod repl;
mod sql_parser;
mod storage;
mod vm;

use compiler::{PrepareError, prepare_statement};
use meta::{MetaAction, MetaError, do_meta_command};
use repl::{print_prompt, read_input};
use std::{env, io, io::Write, process};
use vm::{ExecuteError, execute_statement};

use crate::sql_parser::{Lexer, Parser};
use crate::storage::Database;

fn main() {
    let filename = env::args().nth(1).unwrap_or_else(|| {
        println!("Must supply a database filename.");
        process::exit(1);
    });
    let mut db = Database::open(&filename);

    let mut input_buffer = String::new();

    loop {
        print_prompt();
        read_input(&mut input_buffer);

        if input_buffer.is_empty() {
            continue;
        }

        if input_buffer.starts_with('.') {
            match do_meta_command(&input_buffer, &mut db) {
                Ok(MetaAction::Continue) => continue,
                Ok(MetaAction::Exit) => break,
                Err(MetaError::UnrecognizedCommand) => {
                    println!("Unrecognized command '{}'", input_buffer);
                    continue;
                }
                Err(MetaError::TableNotFound(name)) => {
                    println!("Error: table '{name}' not found");
                    continue;
                }
                Err(MetaError::InvalidArguments(message)) => {
                    println!("Error: {message}");
                    continue;
                }
            }
        }

        use sql_parser::{Lexer, Parser};

        let mut sql_input = input_buffer.clone();

        if !sql_input.trim_end().ends_with(';') && sql_is_incomplete(&sql_input) {
            loop {
                print!("   -> ");
                io::stdout().flush().unwrap();

                let mut continuation = String::new();
                read_input(&mut continuation);

                if continuation.is_empty() {
                    break;
                }

                sql_input.push('\n');
                sql_input.push_str(&continuation);

                if sql_input.trim_end().ends_with(';') {
                    break;
                }
            }
        }

        let tokens = Lexer::new(&sql_input)
            .tokenize()
            .map_err(|error| format!("SQL error: {error}"));

        let tokens = match tokens {
            Ok(tokens) => tokens,
            Err(error) => {
                println!("{error}");
                continue;
            }
        };

        let mut parser = Parser::new(tokens);
        let statements = match parser.parse_statements() {
            Ok(statements) => statements,
            Err(error) => {
                println!("SQL error: {error}");
                continue;
            }
        };

        let statement = match statements.as_slice() {
            [statement] => statement,
            [] => continue,
            _ => {
                println!("Error: enter one SQL statement at a time.");
                continue;
            }
        };

        match execute_statement(&statement, &mut db) {
            Ok(()) => println!("Executed."),
            Err(ExecuteError::TableFull) => println!("Error: Table full."),
            Err(ExecuteError::DuplicateKey) => println!("Error: Duplicate key."),
            Err(ExecuteError::InvalidRow) => println!("Error: Invalid row."),
            Err(ExecuteError::UnsupportedStatement) => println!("Error: Invalid Statement."),
            Err(ExecuteError::TableNotFound) => println!("Error: Table not found."),
            Err(ExecuteError::ColumnNotFound) => println!("Error: Column not found."),
            Err(ExecuteError::TableAlreadyExists) => println!("Error: Table already exists."),
            Err(ExecuteError::UnsupportedExpression) => println!("Error: unsupported expression."),
            Err(ExecuteError::NotNullViolation) => {
                println!("Error: NOT NULL constraint failed.");
            }
            Err(ExecuteError::PrimaryKeyRequired) => {
                println!("Error: every table must have an integer primary key.");
            }
            Err(ExecuteError::PrimaryKeyMustBeInteger) => {
                println!("Error: the primary key must have type INT.");
            }
            Err(ExecuteError::DuplicateColumn) => {
                println!("Error: duplicate column name.");
            }
            Err(ExecuteError::UniqueViolation) => {
                println!("Error: UNIQUE constraint failed.");
            }
            Err(ExecuteError::ForeignKeyViolation(message)) => {
                println!("Error: {message}");
            }
        }
    }
}

fn sql_is_incomplete(sql: &str) -> bool {
    let Ok(tokens) = Lexer::new(sql).tokenize() else {
        return false;
    };

    let mut parser = Parser::new(tokens);
    matches!(parser.parse_statements(), Err(error) if error.contains("Eof"))
}