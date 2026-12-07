use std::collections::HashSet;
use std::sync::Mutex;

use rustql::btree::Cursor;
use rustql::storage::{Database, Row, TableSchema, Value};
use rustql::vm::StatementResult;
use serde::Serialize;
use tauri::State;

#[derive(Default)]
struct StudioState {
  session: Mutex<Option<Session>>,
  configured_functions: Mutex<HashSet<String>>,
}

struct Session {
  path: String,
  database: Database,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TableInfo {
  name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ColumnInfo {
  name: String,
  data_type: String,
  max_length: Option<usize>,
  nullable: bool,
  unique: bool,
  primary_key: bool,
  auto_increment: bool,
  foreign_key: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TablePage {
  table: String,
  columns: Vec<ColumnInfo>,
  rows: Vec<Vec<CellValue>>,
  offset: usize,
  has_more: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CellValue {
  kind: &'static str,
  text: String,
}

impl From<&Value> for CellValue {
  fn from(value: &Value) -> Self {
    match value {
      Value::Integer(value) => Self {
        kind: "integer",
        text: value.to_string(),
      },
      Value::Text(value) => Self {
        kind: "text",
        text: value.clone(),
      },
      Value::Bool(value) => Self {
        kind: "bool",
        text: value.to_string(),
      },
      Value::Null => Self {
        kind: "null",
        text: "NULL".to_owned(),
      },
    }
  }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QueryOutput {
  columns: Vec<String>,
  rows: Vec<Vec<CellValue>>,
  message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FunctionInfo {
  name: String,
  operation: String,
}

fn configured_scalar(
  operation: &str,
  arguments: &[Value],
) -> Result<Value, String> {
  match operation {
    "email_domain" => match arguments {
      [Value::Text(email)] => email
        .rsplit_once('@')
        .map(|(_, domain)| Value::Text(domain.to_owned()))
        .ok_or_else(|| "expected an email address".to_owned()),
      [Value::Null] => Ok(Value::Null),
      _ => Err("expected one text argument".to_owned()),
    },
    "lower" | "upper" | "trim" | "reverse" => match arguments {
      [Value::Text(value)] => Ok(Value::Text(match operation {
        "lower" => value.to_lowercase(),
        "upper" => value.to_uppercase(),
        "trim" => value.trim().to_owned(),
        "reverse" => value.chars().rev().collect(),
        _ => unreachable!(),
      })),
      [Value::Null] => Ok(Value::Null),
      _ => Err("expected one text argument".to_owned()),
    },
    "concat" => {
      let [Value::Text(left), Value::Text(right)] = arguments else {
        return Err("expected two non-NULL text arguments".to_owned());
      };
      Ok(Value::Text(format!("{left}{right}")))
    }
    _ => Err("unsupported configured function operation".to_owned()),
  }
}

#[tauri::command]
fn configure_sql_function(
  state: State<'_, StudioState>,
  name: String,
  operation: String,
) -> Result<FunctionInfo, String> {
  let name = name.trim().to_ascii_uppercase();
  if !matches!(
    operation.as_str(),
    "email_domain" | "lower" | "upper" | "trim" | "reverse" | "concat"
  ) {
    return Err("Choose a supported function template.".to_owned());
  }
  let mut configured = state
    .configured_functions
    .lock()
    .map_err(|_| "SQL function configuration lock was poisoned.".to_owned())?;
  if configured.contains(&name) {
    return Err(format!("SQL function `{name}` is already configured."));
  }

  let function_operation = operation.clone();
  rustql::register_scalar_function(&name, move |arguments| {
    configured_scalar(&function_operation, arguments)
  })?;
  configured.insert(name.clone());

  Ok(FunctionInfo { name, operation })
}

fn schema_columns(schema: &TableSchema) -> Vec<ColumnInfo> {
  schema
  .columns
  .iter()
  .enumerate()
  .map(|(index, column)| ColumnInfo {
    name: column.name.clone(),
    data_type: format!("{:?}", column.value_type),
    max_length: column.max_length,
    nullable: column.nullable,
    unique: column.unique,
    primary_key: schema.primary_key_index == Some(index),
    auto_increment: column.auto_increment,
    foreign_key: column
    .foreign_key
    .as_ref()
    .map(|key| format!("{}.{}", key.table, key.column)),
  })
  .collect()
}

#[tauri::command]
fn open_database(
  state: State<'_, StudioState>,
  file_path: String,
) -> Result<String, String> {
  // Open the new database before replacing the current session. If opening
  // fails, the existing database remains available.
  let database = Database::open(&file_path).map_err(|error| error.to_string())?;

  let mut slot = state
    .session
    .lock()
    .map_err(|_| "Database session lock was poisoned.".to_owned())?;

  if let Some(mut old_session) = slot.take() {
    old_session
      .database
      .close()
      .map_err(|error| format!("Could not close the old database: {error}"))?;
  }

  *slot = Some(Session {
    path: file_path.clone(),
    database,
  });

  Ok(file_path)
}

#[tauri::command]
fn close_database(state: State<'_, StudioState>) -> Result<(), String> {
  let mut slot = state
    .session
    .lock()
    .map_err(|_| "Database session lock was poisoned.".to_owned())?;

  if let Some(mut session) = slot.take() {
    session
      .database
      .close()
      .map_err(|error| error.to_string())?;
  }

  Ok(())
}

#[tauri::command]
fn list_tables(state: State<'_, StudioState>) -> Result<Vec<TableInfo>, String> {
  let slot = state
    .session
    .lock()
    .map_err(|_| "Database session lock was poisoned.".to_owned())?;

  let session = slot
    .as_ref()
    .ok_or_else(|| "No database is open.".to_owned())?;

  Ok(session
     .database
     .table_names()
     .into_iter()
     .map(|name| TableInfo { name })
     .collect())
}

#[tauri::command]
fn current_database_path(
  state: State<'_, StudioState>,
) -> Result<Option<String>, String> {
  let slot = state
    .session
    .lock()
    .map_err(|_| "Database session lock was poisoned.".to_owned())?;

  Ok(slot.as_ref().map(|session| session.path.clone()))
}

#[tauri::command]
fn read_table_page(
  state: State<'_, StudioState>,
  table: String,
  offset: usize,
  limit: usize,
) -> Result<TablePage, String> {
  let mut slot = state
    .session
    .lock()
    .map_err(|_| "Database session lock was poisoned.".to_owned())?;

  let session = slot
    .as_mut()
    .ok_or_else(|| "No database is open.".to_owned())?;

  let entry = session
    .database
    .table(&table)
    .cloned()
    .ok_or_else(|| format!("Table `{table}` was not found."))?;

  let schema = entry.schema.clone();
  let mut cursor =
    Cursor::table_start(&mut session.database.pager, entry.root_page_num)
    .map_err(|error| error.to_string())?;

  for _ in 0..offset {
    if cursor.end_of_table {
      break;
    }
    cursor.advance().map_err(|error| error.to_string())?;
  }

  let limit = limit.clamp(1, 200);
  let mut rows = Vec::with_capacity(limit + 1);

  while !cursor.end_of_table && rows.len() <= limit {
    let bytes = cursor.value().map_err(|error| error.to_string())?.to_vec();
    let row: Row = Row::from_bytes_var(&bytes, &schema, cursor.pager)
      .map_err(|error| error.to_string())?;

    rows.push(
      row.values
      .iter()
      .map(CellValue::from)
      .collect::<Vec<_>>(),
    );

    cursor.advance().map_err(|error| error.to_string())?;
  }

  let has_more = rows.len() > limit;
  rows.truncate(limit);

  Ok(TablePage {
    table: schema.name.clone(),
    columns: schema_columns(&schema),
    rows,
    offset,
    has_more,
  })
}

#[tauri::command]
fn execute_sql(
  state: State<'_, StudioState>,
  sql: String,
) -> Result<QueryOutput, String> {
  let mut slot = state
    .session
    .lock()
    .map_err(|_| "Database session lock was poisoned.".to_owned())?;

  let session = slot
    .as_mut()
    .ok_or_else(|| "No database is open.".to_owned())?;

  let results = session
    .database
    .execute(&sql)
    .map_err(|error| error.to_string())?;

  let mut last_query: Option<(Vec<String>, Vec<Vec<CellValue>>)> = None;
  let mut commands = 0usize;

  for result in results {
    match result {
      StatementResult::Query(query) => {
        let rows = query
          .rows
          .iter()
          .map(|row| row.values.iter().map(CellValue::from).collect())
          .collect();

        last_query = Some((query.columns, rows));
      }
      StatementResult::Command { .. } => commands += 1,
    }
  }

  if let Some((columns, rows)) = last_query {
    let message = format!("Query returned {} row(s).", rows.len());

    Ok(QueryOutput {
      columns,
      rows,
      message,
    })
  } else {
    Ok(QueryOutput {
      columns: Vec::new(),
      rows: Vec::new(),
      message: format!("Executed {commands} command(s)."),
    })
  }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    .plugin(tauri_plugin_dialog::init())
    .manage(StudioState::default())
    .invoke_handler(tauri::generate_handler![
      open_database,
      close_database,
      current_database_path,
      list_tables,
      read_table_page,
      execute_sql,
      configure_sql_function,
    ])
    .run(tauri::generate_context!())
    .expect("error while running RustQL Studio");
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn configured_function_templates_apply_expected_operations() {
    assert_eq!(
      configured_scalar("email_domain", &[Value::Text("a@example.test".into())])
        .unwrap(),
      Value::Text("example.test".into())
    );
    assert_eq!(
      configured_scalar(
        "concat",
        &[Value::Text("rust".into()), Value::Text("ql".into())]
      )
      .unwrap(),
      Value::Text("rustql".into())
    );
    assert!(configured_scalar("concat", &[Value::Text("only one".into())]).is_err());
  }
}
