import { useMemo, useRef, useState } from "react";
import type { ColumnInfo } from "../types/database";
import { formatSql } from "../services/database";

type Props = {
  sql: string;
  busy: boolean;
  error: string;
  tableNames: string[];
  columns: ColumnInfo[];
  onSql: (sql: string) => void;
  onRun: () => void;
  onClearError: () => void;
};

const KEYWORDS = new Set([
  "SELECT", "FROM", "WHERE", "LIMIT", "INSERT", "INTO", "VALUES",
  "CREATE", "TABLE", "IF", "EXISTS", "PRIMARY", "KEY", "INT",
  "INTEGER", "TEXT", "VARCHAR", "BOOL", "BOOLEAN", "UPDATE", "SET",
  "DELETE", "DROP", "AS", "AND", "OR", "NOT", "TRUE", "FALSE",
  "NULL", "ORDER", "BY", "ASC", "DESC", "UNIQUE", "REFERENCES",
  "INNER", "LEFT", "JOIN", "ON", "BEGIN", "COMMIT", "ROLLBACK",
  "TRANSACTION", "RETURNING",
]);

function tokenClass(token: string, knownNames: Set<string>): string | undefined {
  if (token.startsWith("--")) return "sql-token-comment";
  if (token.startsWith("'")) return "sql-token-string";
  if (/^\d/.test(token)) return "sql-token-number";
  if (/^[A-Za-z_]/.test(token)) {
    if (KEYWORDS.has(token.toUpperCase())) return "sql-token-keyword";
    if (knownNames.has(token.toLowerCase())) return "sql-token-schema";
  }
  return undefined;
}

export function SqlEditor({
  sql,
  busy,
  error,
  tableNames,
  columns,
  onSql,
  onRun,
  onClearError,
}: Props) {
  const editorRef = useRef<HTMLTextAreaElement>(null);
  const highlightRef = useRef<HTMLPreElement>(null);
  const [activeSuggestion, setActiveSuggestion] = useState(0);
  const [caretPosition, setCaretPosition] = useState(sql.length);
  const names = useMemo(
    () => new Set([...tableNames, ...columns.map(({ name }) => name)].map((name) => name.toLowerCase())),
    [tableNames, columns],
  );
  const highlightedSql = useMemo(
    () =>
      sql.split(/(--[^\n]*|'(?:''|[^'])*'|\b[A-Za-z_][A-Za-z0-9_]*\b|\b\d+(?:\.\d+)?\b)/g)
        .map((token, index) => {
          const className = tokenClass(token, names);
          return className
            ? <span className={className} key={`${index}-${token}`}>{token}</span>
            : token;
        }),
    [sql, names],
  );
  const suggestions = useMemo(() => {
    const beforeCaret = sql.slice(0, Math.min(caretPosition, sql.length));
    const match = beforeCaret.match(/[A-Za-z_][A-Za-z0-9_]*$/);
    if (!match) return [];
    const prefix = match[0].toLowerCase();
    return [...new Set([...KEYWORDS, ...tableNames, ...columns.map(({ name }) => name)])]
      .filter((name) => name.toLowerCase().startsWith(prefix) && name.toLowerCase() !== prefix)
      .slice(0, 8);
  }, [sql, caretPosition, tableNames, columns]);

  function applySuggestion(suggestion: string) {
    const textarea = editorRef.current;
    if (!textarea) return;
    const caret = textarea.selectionStart;
    const before = sql.slice(0, caret);
    const match = before.match(/[A-Za-z_][A-Za-z0-9_]*$/);
    const start = match ? caret - match[0].length : caret;
    const next = `${sql.slice(0, start)}${suggestion}${sql.slice(textarea.selectionEnd)}`;
    onSql(next);
    setCaretPosition(start + suggestion.length);
    setActiveSuggestion(0);
    requestAnimationFrame(() => {
      textarea.focus();
      textarea.setSelectionRange(start + suggestion.length, start + suggestion.length);
    });
  }

  return (
    <div className="query-editor">
      <div className="sql-toolbar">
        <button className="run-button" disabled={busy} onClick={onRun}>
          ▶　Run statement
        </button>
        <span className="shortcut">Ctrl ↵</span>
        <div className="sql-toolbar-spacer" />
        <span className="muted">Tx: Auto</span>
        <button
          className="quiet-button"
          onClick={() => {
            onSql(formatSql(sql));
            onClearError();
          }}
        >
          Format
        </button>
      </div>
      <div className="editor-wrap">
        <div className="line-numbers">
          {Array.from(
            { length: Math.max(12, sql.split("\n").length) },
            (_, index) => (
              <span key={index}>{index + 1}</span>
            ),
          )}
        </div>
        <div className="editor-code-area">
          <pre className="sql-highlight" ref={highlightRef} aria-hidden="true">
            <code>{highlightedSql}{sql.endsWith("\n") ? " " : "\n"}</code>
          </pre>
          <textarea
            ref={editorRef}
            className="sql-editor"
            spellCheck={false}
            value={sql}
            onChange={(event) => {
              onSql(event.target.value);
              setCaretPosition(event.target.selectionStart);
              onClearError();
              setActiveSuggestion(0);
            }}
            onClick={(event) => setCaretPosition(event.currentTarget.selectionStart)}
            onKeyUp={(event) => setCaretPosition(event.currentTarget.selectionStart)}
            onScroll={(event) => {
              if (highlightRef.current) {
                highlightRef.current.scrollTop = event.currentTarget.scrollTop;
                highlightRef.current.scrollLeft = event.currentTarget.scrollLeft;
              }
            }}
            onKeyDown={(event) => {
              if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
                event.preventDefault();
                onRun();
                return;
              }
              if (suggestions.length && event.key === "ArrowDown") {
                event.preventDefault();
                setActiveSuggestion((index) => (index + 1) % suggestions.length);
              } else if (suggestions.length && event.key === "ArrowUp") {
                event.preventDefault();
                setActiveSuggestion((index) => (index + suggestions.length - 1) % suggestions.length);
              } else if (suggestions.length && (event.key === "Tab" || event.key === "Enter")) {
                event.preventDefault();
                applySuggestion(suggestions[activeSuggestion] ?? suggestions[0]);
              }
            }}
            placeholder="-- Write a SQL statement"
          />
          {suggestions.length > 0 && (
            <div className="sql-suggestions" role="listbox" aria-label="SQL suggestions">
              {suggestions.map((suggestion, index) => (
                <button
                  type="button"
                  role="option"
                  aria-selected={index === activeSuggestion}
                  className={index === activeSuggestion ? "active" : ""}
                  key={suggestion}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => applySuggestion(suggestion)}
                >
                  <span>{suggestion}</span>
                  <small>{KEYWORDS.has(suggestion.toUpperCase()) ? "keyword" : names.has(suggestion.toLowerCase()) ? "schema" : "column"}</small>
                </button>
              ))}
            </div>
          )}
        </div>
      </div>
      <div className="editor-status">
        <span className={`status-dot ${error ? "error" : ""}`} />
        <span>{error || "SQL ready"}</span>
        <span className="editor-status-right">
          {tableNames.length} tables · {columns.length} columns available
        </span>
      </div>
    </div>
  );
}
