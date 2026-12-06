import { invoke } from "@tauri-apps/api/core";
import type { QueryOutput, TableInfo, TablePage } from "../types/database";

export const databaseApi = {
  open: (filePath: string) => invoke<string>("open_database", { filePath }),
  close: () => invoke<void>("close_database"),
  currentPath: () => invoke<string | null>("current_database_path"),
  listTables: () => invoke<TableInfo[]>("list_tables"),
  readPage: (table: string, offset: number, limit: number) =>
    invoke<TablePage>("read_table_page", { table, offset, limit }),
  execute: (sql: string) => invoke<QueryOutput>("execute_sql", { sql }),
  configureFunction: (name: string, operation: string) =>
    invoke<{ name: string; operation: string }>("configure_sql_function", {
      name,
      operation,
    }),
};

const RUSTQL_KEYWORDS = new Set([
  "SELECT", "FROM", "WHERE", "LIMIT", "INSERT", "INTO", "VALUES",
  "CREATE", "TABLE", "IF", "EXISTS", "PRIMARY", "KEY", "INT",
  "INTEGER", "TEXT", "VARCHAR", "BOOL", "BOOLEAN", "UPDATE", "SET",
  "DELETE", "DROP", "AS", "AND", "OR", "NOT", "TRUE", "FALSE",
  "NULL", "ORDER", "BY", "ASC", "DESC", "UNIQUE", "REFERENCES",
  "INNER", "LEFT", "JOIN", "ON", "BEGIN", "COMMIT", "ROLLBACK",
  "TRANSACTION",
]);

function rustqlIdentifier(value: string): string {
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(value)) {
    throw new Error(`Not a valid RustQL identifier: ${value}`);
  }

  if (RUSTQL_KEYWORDS.has(value.toUpperCase())) {
    throw new Error(`RustQL reserves this identifier: ${value}`);
  }

  // RustQL's lexer does not support quoted identifiers, so return it bare.
  return value;
}
export function toSqlLiteral(value: { kind: string; text: string }): string {
  switch (value.kind) {
    case "null":
      return "NULL";
    case "integer":
      return value.text;
    case "bool":
      return value.text.toUpperCase();
    case "text":
      return `'${value.text.replaceAll("'", "''")}'`;
    default:
      throw new Error(`Unsupported value kind: ${value.kind}`);
  }
}
export function makeUpdateSql(
  table: string,
  columns: TablePage["columns"],
  row: TablePage["rows"][number],
): string {
  const assignments = columns
    .map(
      (column, index) =>
        `  ${rustqlIdentifier(column.name)} = ${toSqlLiteral(row[index])}`,
    )
    .join(",\n");

  const keyIndex = columns.findIndex((column) => column.primaryKey);

  if (keyIndex < 0) {
    throw new Error("Cannot safely generate UPDATE: this table has no primary key.");
  }

  const where =
    `WHERE ${rustqlIdentifier(columns[keyIndex].name)} = ` +
    toSqlLiteral(row[keyIndex]);

  return [
    "-- Review changes before running.",
    `UPDATE ${rustqlIdentifier(table)}`,
    "SET",
    assignments,
    `${where};`,
  ].join("\n");
}



export function displayValue(value: { kind: string; text: string }): string {
  return value.text;
}

export function displayColumnType(column: { dataType: string; maxLength: number | null }): string {
  return column.maxLength == null
    ? column.dataType
    : `${column.dataType}(${column.maxLength})`;
}

export function makeInsertSql(
  table: string,
  columns: TablePage["columns"],
  row: TablePage["rows"][number],
): string {
  if (columns.length !== row.length) {
    throw new Error("Provide a value for every column.");
  }

  const names = columns
    .map((column) => rustqlIdentifier(column.name))
    .join(", ");

  const literals = row.map(toSqlLiteral).join(", ");

  return `INSERT INTO ${rustqlIdentifier(table)} (${names}) VALUES (${literals});`;
}

export function makeSelectSql(table: string): string {
  return `SELECT * FROM ${rustqlIdentifier(table)};`;
}

export function formatSql(sql: string): string {
  const keywords = new Set([
    "SELECT", "FROM", "WHERE", "ORDER", "BY", "LIMIT", "INSERT", "INTO",
    "VALUES", "UPDATE", "SET", "DELETE", "CREATE", "TABLE", "DROP", "JOIN",
    "LEFT", "ON", "AND", "OR", "RETURNING",
  ]);
  const normalized = sql.replace(/\s+/g, " ").replace(/\s*,\s*/g, ", ").trim();
  return normalized
    .replace(/\b[A-Za-z_]+\b/g, (word) => keywords.has(word.toUpperCase()) ? word.toUpperCase() : word)
    .replace(/\s+(FROM|WHERE|SET|VALUES|RETURNING|ORDER BY|LIMIT)\b/gi, "\n$1");
}

export function rowsToCsv(columns: string[], rows: TablePage["rows"]): string {
  const quote = (value: string) => `"${value.replaceAll('"', '""')}"`;
  return [columns, ...rows.map((row) => row.map((cell) => cell.text))]
    .map((row) => row.map(quote).join(","))
    .join("\r\n");
}
export async function insertRowsInTransaction(
  table: string,
  columns: TablePage["columns"],
  rows: TablePage["rows"],
): Promise<void> {
  if (rows.length === 0) return;

  const statements = rows.map((row) =>
    makeInsertSql(table, columns, row),
  );

  try {
    await databaseApi.execute(
      ["BEGIN;", ...statements, "COMMIT;"].join("\n"),
    );
  } catch (error) {
    // The RustQL transaction may still be open if an INSERT failed.
    try {
      await databaseApi.execute("ROLLBACK;");
    } catch {
      // Preserve and report the original insert/commit error.
    }
    throw error;
  }
}
