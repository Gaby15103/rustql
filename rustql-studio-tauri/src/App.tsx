import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import "./App.css";

type TableInfo = { name: string };

type ColumnInfo = {
  name: string;
  dataType: string;
  maxLength: number | null;
  nullable: boolean;
  unique: boolean;
  primaryKey: boolean;
  foreignKey: string | null;
};

type CellValue = {
  kind: "integer" | "text" | "bool" | "null";
  text: string;
};

type TablePage = {
  table: string;
  columns: ColumnInfo[];
  rows: CellValue[][];
  offset: number;
  hasMore: boolean;
};

type QueryOutput = {
  columns: string[];
  rows: CellValue[][];
  message: string;
};

const PAGE_SIZE = 50;

type RecentDatabase = {
  name: string;
  path: string;
  location: string;
  selected?: boolean;
};

function displayType(column: ColumnInfo) {
  return column.maxLength == null
    ? column.dataType
    : `${column.dataType}(${column.maxLength})`;
}

function sqlIdentifier(value: string) {
  return `"${value.replaceAll('"', '""')}"`;
}

function sqlLiteral(value: CellValue) {
  switch (value.kind) {
    case "null":
      return "NULL";
    case "integer":
      return value.text;
    case "bool":
      return value.text.toUpperCase();
    case "text":
      return `'${value.text.replaceAll("'", "''")}'`;
  }
}

function generatedUpdate(
  table: string,
  columns: ColumnInfo[],
  row: CellValue[],
) {
  const assignments = columns
    .map((column, index) => {
      return `  ${sqlIdentifier(column.name)} = ${sqlLiteral(row[index])}`;
    })
    .join(",\n");

  const primaryKeyIndex = columns.findIndex((column) => column.primaryKey);

  const where =
    primaryKeyIndex >= 0
    ? `WHERE ${sqlIdentifier(columns[primaryKeyIndex].name)} = ${sqlLiteral(row[primaryKeyIndex])}`
    : "-- Add a safe WHERE clause before running this update";

  return [
    "-- Review changes before running.",
    `UPDATE ${sqlIdentifier(table)}`,
    "SET",
    assignments,
    where + ";",
  ].join("\n");
}

export default function App() {
  const [path, setPath] = useState("");
  const [tables, setTables] = useState<TableInfo[]>([]);
  const [selectedTable, setSelectedTable] = useState("");
  const [page, setPage] = useState<TablePage | null>(null);
  const [selectedRow, setSelectedRow] = useState<number | null>(null);
  const [offset, setOffset] = useState(0);

  const [sql, setSql] = useState("");
  const [query, setQuery] = useState<QueryOutput | null>(null);
  const [filter, setFilter] = useState("");
  const [tableFilter, setTableFilter] = useState("");

  const [status, setStatus] = useState("Open a RustQL database to get started.");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const [openDialog, setOpenDialog] = useState(false);
  const [createDialog, setCreateDialog] = useState(false);
  const [recentDatabases, setRecentDatabases] = useState<RecentDatabase[]>(
    () => [
      { name: "analytics.rustql", path: "/dev/analytics.rustql", location: "Local file" },
      { name: "sandbox.rustql", path: "/dev/sandbox.rustql", location: "Opened yesterday" },
    ],
  );

  const [openPath, setOpenPath] = useState("");
  const [selectedRecent, setSelectedRecent] = useState("");

  const [databaseName, setDatabaseName] = useState("inventory");
  const [databaseLocation, setDatabaseLocation] =
    useState("~/dev/inventory.rustql");

  async function loadTables(selectFirst = false) {
    const nextTables = await invoke<TableInfo[]>("list_tables");
    setTables(nextTables);

    if (selectFirst && nextTables.length > 0) {
      await selectTable(nextTables[0].name, 0);
    }
  }

  async function selectTable(table: string, nextOffset = 0) {
    setBusy(true);
    setError("");

    try {
      const result = await invoke<TablePage>("read_table_page", {
        table,
        offset: nextOffset,
        limit: PAGE_SIZE,
      });

      setSelectedTable(table);
      setPage(result);
      setOffset(nextOffset);
      setSelectedRow(null);
      setFilter("");
      setStatus(`Loaded ${result.rows.length} row(s) from ${table}.`);
    } catch (reason) {
      setError(String(reason));
      setStatus("Could not load table.");
    } finally {
      setBusy(false);
    }
  }

  async function browseDatabase() {
    const selected = await open({
      multiple: false,
      filters: [{
        name: "RustQL database",
        extensions: ["rustql", "db", "sqlite", "sqlite3"],
      }],
    });

    if (typeof selected === "string") {
      setOpenPath(selected);
    }
  }

  async function browseCreateLocation() {
    const selected = await save({
      defaultPath: `${databaseName || "database"}.rustql`,
    });

    if (selected) {
      setDatabaseLocation(selected);
    }
  }

  async function confirmOpenDatabase() {
    const selectedPath = openPath || selectedRecent;
    if (!selectedPath) return;

    await openDatabase(selectedPath);
    setOpenDialog(false);
  }

  async function confirmCreateDatabase() {
    await openDatabase(databaseLocation);
    setCreateDialog(false);
  }

  async function openDatabase(filePath: string) {
    setBusy(true);
    setError("");

    try {
      const openedPath = await invoke<string>("open_database", {
        filePath,
      });
      setPath(openedPath);
      setSelectedTable("");
      setPage(null);
      setQuery(null);
      await loadTables(true);
      setStatus(`Connected · ${openedPath}`);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  async function createDatabase() {
    const selected = await save({
      defaultPath: "database.rustql",
      filters: [
        {
          name: "RustQL database",
          extensions: ["rustql", "db"],
        },
      ],
    });

    if (selected) {
      await openDatabase(selected);
    }
  }

  async function runSql() {
    setBusy(true);
    setError("");

    try {
      const result = await invoke<QueryOutput>("execute_sql", { sql });
      setQuery(result);
      setStatus(result.message);

      const nextTables = await invoke<TableInfo[]>("list_tables");
      setTables(nextTables);

      if (selectedTable && nextTables.some((table) => table.name === selectedTable)) {
        await selectTable(selectedTable, offset);
      }
    } catch (reason) {
      setError(String(reason));
      setStatus("SQL execution failed.");
    } finally {
      setBusy(false);
    }
  }

  async function closeDatabase() {
    try {
      await invoke("close_database");
      setPath("");
      setTables([]);
      setSelectedTable("");
      setPage(null);
      setQuery(null);
      setStatus("Database closed.");
    } catch (reason) {
      setError(String(reason));
    }
  }

  useEffect(() => {
    void invoke<string | null>("current_database_path")
      .then(async (currentPath) => {
        if (currentPath) {
          setPath(currentPath);
          await loadTables(true);
        }
      })
      .catch(() => {
        // There is no open database when Studio first starts.
      });
    // The Rust state begins empty on launch; this is only an initial check.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const visibleRows = useMemo(() => {
    if (!page) return [];

    const normalized = filter.trim().toLowerCase();
    if (!normalized) {
      return page.rows.map((row, index) => ({ row, index }));
    }

    return page.rows
      .map((row, index) => ({ row, index }))
      .filter(({ row }) =>
        row.some((cell) => cell.text.toLowerCase().includes(normalized)),
             );
  }, [page, filter]);

  function editSelectedRow() {
    if (!page || selectedRow == null) {
      setStatus("Select a row first.");
      return;
    }

    setSql(
      generatedUpdate(
        page.table,
        page.columns,
        page.rows[selectedRow],
      ),
    );
  }

  const fileName = path.split(/[\\/]/).pop() || "No database";

  return (
    <main className="studio">
      <header className="topbar">
        <div className="brand">
          <div className="brand-mark">R_</div>
          <strong>RustQL</strong>
          <span className="muted">Studio</span>
          <span className="slash">/</span>
          <span className="database-name">{fileName}</span>
          <span className="muted workspace-label">Local workspace</span>
        </div>

        <div className="top-actions">
          <button onClick={() => setSql("")}>＋ New query</button>
          <button title="Split editor">◫ Split editor</button>
          <button title="Settings">☷</button>
        </div>
      </header>

      <div className="workarea">
        <aside className="explorer">
          <div className="section-title">
            <span>EXPLORER</span>
            <div className="icon-actions">
              <button
                title="Refresh object list"
                onClick={() => void loadTables()}
                disabled={!path}
                >
                ↻
              </button>
              <button title="New query" onClick={() => setSql("")}>＋</button>
            </div>
          </div>

          <input
            className="object-search"
            placeholder="⌕  Find an object..."
            value={tableFilter}
            onChange={(event) => setTableFilter(event.target.value)}
            />

          <div className="tree">
            {path ? (
      <>
        <div className="tree-root">▾　▣　{fileName}</div>
        <details open>
          <summary>▦　Tables <span>{tables.length}</span></summary>
          <div className="tree-children">
            {tables
              .filter((table) =>
                table.name.toLowerCase().includes(tableFilter.toLowerCase()),
                     )
              .map((table) => (
                <details
                  key={table.name}
                  open={selectedTable === table.name}
                  >
                  <summary
                    className={selectedTable === table.name ? "selected" : ""}
                    onClick={(event) => {
                      event.preventDefault();
                      if (selectedTable !== table.name) {
                        void selectTable(table.name, 0);
                      } else {
                        event.currentTarget.parentElement?.toggleAttribute("open");
                      }
                    }}
                    >
                    ▤　{table.name}
                  </summary>

                  {selectedTable === table.name && page && (
                    <div className="tree-children metadata">
                      <div className="tree-heading">Columns</div>
                      {page.columns.map((column) => (
                      <div className="column-node" key={column.name}>
                        <span>{column.primaryKey ? "⚿" : "▤"}</span>
                        <span>{column.name}</span>
                        <small>
                          {displayType(column)}
                          {column.primaryKey ? " · PK" : ""}
                        </small>
                      </div>
                    ))}
                      <details>
                        <summary>⚿　Keys</summary>
                        <div className="tree-note">Key metadata</div>
                      </details>
                      <details>
                        <summary>ϟ　Indexes</summary>
                        <div className="tree-note">Index metadata</div>
                      </details>
                    </div>
                  )}
                </details>
              ))}
          </div>
        </details>

        <details>
          <summary>▧　Views</summary>
          <div className="tree-note">Not exposed by RustQL yet</div>
        </details>
        <details>
          <summary>ƒ　Internal functions</summary>
          <div className="tree-note">Not exposed by RustQL yet</div>
        </details>
      </>
    ) : (
      <div className="empty-explorer">
        Open a database to browse its tables.
      </div>
    )}
          </div>

          <div className="explorer-footer" title={path}>
            ◉　{path || "No database open"}
            <button
              className="database-menu-action"
              onClick={() => {
                setOpenPath(path);
                setOpenDialog(true);
              }}
              >
              <span>Open database...</span>
              <kbd>⌘ O</kbd>
            </button>

            <button
              className="database-menu-action"
              onClick={() => setCreateDialog(true)}
              >
              <span>Create database...</span>
              <kbd>⌘ N</kbd>
            </button>
          </div>
        </aside>

        <section className="center-pane">
          <div className="tabbar">
            <button
              className={`tab ${page ? "active" : ""}`}
              onClick={() => setQuery(null)}
              >
              ▤　{selectedTable || "Table"}
              {selectedTable && <span className="tab-close">×</span>}
            </button>
            <button
              className={`tab ${query ? "active" : ""}`}
              onClick={() => setQuery(query)}
              >
              ›_　Query results
            </button>
            <div className="tab-spacer" />
            <button className="tab-tool" title="Split view">＋</button>
            <button className="tab-tool" title="Split view">◫</button>
          </div>

          <div className="table-toolbar">
            <div className="crumbs">
              <span>{fileName}</span>
              <span>/</span>
              <strong>{selectedTable || "No table selected"}</strong>
            </div>
            <div className="toolbar-right">
              <span>{page ? `${page.rows.length} loaded` : ""}</span>
              <button
                className="button"
                disabled={!selectedTable || busy}
                onClick={() => void selectTable(selectedTable, offset)}
                >
                ↻　Refresh data
              </button>
            </div>
          </div>

          <div className="table-actions">
            <button
              className="button"
              onClick={() => setStatus("Use SQL to insert rows in this first version.")}
              >
              ＋　Add row
            </button>
            <button className="button accent-outline" onClick={editSelectedRow}>
              ✎　Edit in SQL
            </button>
            <span className="snapshot">
              ◌　Snapshot · manual refresh
            </span>
            <div className="table-action-spacer" />
            <input
              className="filter-input"
              placeholder="⌕  Filter loaded rows..."
              value={filter}
              onChange={(event) => setFilter(event.target.value)}
              />
          </div>

          {error && <div className="error-banner">{error}</div>}

          <div className="grid-scroll">
            {page ? (
      <table className="data-grid">
        <thead>
          <tr>
            <th className="row-number">#</th>
            {page.columns.map((column) => (
        <th key={column.name}>
          <span>{column.primaryKey && <i>⚿ </i>}{column.name}</span>
          <small>{displayType(column)}</small>
        </th>
      ))}
          </tr>
        </thead>
        <tbody>
          {visibleRows.map(({ row, index }) => (
        <tr
          key={`${page.table}-${offset}-${index}`}
          className={selectedRow === index ? "row-selected" : ""}
          onClick={() => setSelectedRow(index)}
          >
          <td className="row-number">{offset + index + 1}</td>
          {row.map((cell, cellIndex) => (
            <td
              key={`${page.table}-${index}-${cellIndex}`}
              className={cell.kind === "null" ? "null-cell" : ""}
              >
              {cell.kind === "bool" ? (
                <span className={`value-pill ${cell.text}`}>
                  ●　{cell.text}
                </span>
              ) : (
                cell.text
              )}
            </td>
          ))}
        </tr>
      ))}
        </tbody>
      </table>
    ) : (
      <div className="empty-state">
        <div className="empty-icon">▤</div>
        <strong>Select a table to browse its data</strong>
        <span>Rows are loaded on demand, not polled in the background.</span>
      </div>
    )}
          </div>

          <div className="grid-footer">
            <span>
              {page
              ? `${offset + (page.rows.length ? 1 : 0)}–${offset + page.rows.length} rows`
              : "No table loaded"}
              {selectedRow != null ? " · 1 selected" : ""}
            </span>

            <div className="pagination">
              <button
                disabled={!page || offset === 0 || busy}
                onClick={() => void selectTable(selectedTable, Math.max(0, offset - PAGE_SIZE))}
                >
                ‹
              </button>
              <span>{Math.floor(offset / PAGE_SIZE) + 1}</span>
              <button
                disabled={!page?.hasMore || busy}
                onClick={() => void selectTable(selectedTable, offset + PAGE_SIZE)}
                >
                ›
              </button>
            </div>
          </div>

          <div className="record-panel">
            <div className="record-heading">
              <strong>SELECTED RECORD</strong>
              <span>
                {page && selectedRow != null
                ? `${page.table} / row ${offset + selectedRow + 1}`
                : "Select a row"}
              </span>
              <small>{page?.columns.length || 0} fields</small>
            </div>

            {page && selectedRow != null && (
      <div className="record-fields">
        {page.columns.map((column, index) => (
        <div className="record-field" key={column.name}>
          <small>{column.name}</small>
          <span>{page.rows[selectedRow][index]?.text}</span>
        </div>
      ))}
      </div>
    )}

            <div className="record-hint">
              ✎　Edit in SQL creates a prefilled UPDATE for review.
            </div>
          </div>
        </section>

        <aside className="sql-pane">
          <div className="sql-tabs">
            <span className="sql-tab active">›_　SQL editor</span>
            <span className="sql-tab">ƒ　Functions</span>
          </div>

          <div className="sql-title">
            <strong>›_　SQL editor</strong>
            <span>{fileName}</span>
          </div>

          <div className="sql-toolbar">
            <button className="run-button" disabled={!path || busy} onClick={() => void runSql()}>
              ▶　Run statement
            </button>
            <span className="shortcut">⌘ ↵</span>
            <div className="sql-toolbar-spacer" />
            <span className="muted">Tx: Auto</span>
            <button className="quiet-button">Format</button>
          </div>

          <div className="editor-wrap">
            <div className="line-numbers">
              {Array.from({ length: Math.max(12, sql.split("\n").length) }, (_, index) => (
      <span key={index}>{index + 1}</span>
    ))}
            </div>
            <textarea
              className="sql-editor"
              spellCheck={false}
              value={sql}
              onChange={(event) => setSql(event.target.value)}
              onKeyDown={(event) => {
                if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
                  event.preventDefault();
                  void runSql();
                }
              }}
              placeholder="-- Write a SQL statement"
              />
          </div>

          <div className="editor-status">
            <span className={error ? "status-dot error" : "status-dot"} />
            <span>{error ? "SQL error" : "SQL ready"}</span>
            <span className="editor-status-right">RustQL</span>
          </div>

          <div className="query-results">
            <div className="query-results-heading">
              <strong>Query results</strong>
              <span>{query?.message || "Not executed"}</span>
            </div>

            {query && query.columns.length > 0 ? (
      <div className="query-table-wrap">
        <table className="query-table">
          <thead>
            <tr>{query.columns.map((column) => <th key={column}>{column}</th>)}</tr>
          </thead>
          <tbody>
            {query.rows.slice(0, 30).map((row, rowIndex) => (
        <tr key={rowIndex}>
          {row.map((cell, cellIndex) => (
          <td key={cellIndex}>{cell.text}</td>
        ))}
        </tr>
      ))}
          </tbody>
        </table>
      </div>
    ) : (
      <div className="query-empty">
        {query?.message || "Run a query to see results here."}
      </div>
    )}
          </div>

          <div className="no-polling">
            <div className="no-polling-heading">
              <span>◌　Your data stays put.</span>
              <strong>NO POLLING</strong>
            </div>
            <p>
              Queries run on demand. After an update, use Refresh data to load
              a new snapshot in the table.
            </p>
            {path && (
      <button className="quiet-button" onClick={() => void closeDatabase()}>
        Close database
      </button>
    )}
          </div>
        </aside>
      </div>

      <footer className="statusbar">
        <span className={path ? "connected" : "disconnected"}>●　{path ? "Connected" : "Disconnected"}</span>
        <span>{fileName}</span>
        <span>Read / write</span>
        <div className="statusbar-spacer" />
        <span>{busy ? "Working…" : status}</span>
        <span>Manual refresh</span>
        <span>RustQL engine</span>
      </footer>
    </main>
  );

  {openDialog && (
    <div className="modal-backdrop" onMouseDown={() => setOpenDialog(false)}>
      <section
        className="studio-modal open-modal"
        onMouseDown={(event) => event.stopPropagation()}
        >
        <header className="modal-header">
          <div>
            <h2>Open database</h2>
            <p>Connect to an existing local RustQL database.</p>
          </div>
          <button
            className="modal-close"
            onClick={() => setOpenDialog(false)}
            >
            ×
          </button>
        </header>

        <div className="modal-tabs">
          <button className="active">Recent databases</button>
          <button onClick={browseDatabase}>Browse local file</button>
        </div>

        <label className="dialog-field">
          <span>File path</span>
          <input
            value={openPath}
            onChange={(event) => setOpenPath(event.target.value)}
            placeholder="/dev/analytics.rustql"
            />
        </label>

        <div className="browse-row">
          <span>Choose a .rustql file on your machine.</span>
          <button className="button" onClick={browseDatabase}>
            Browse files...
          </button>
        </div>

        <div className="recent-heading">RECENT DATABASES</div>

        <div className="recent-list">
          {recentDatabases.map((database) => {
          const isSelected =
            selectedRecent === database.path ||
            (!selectedRecent && openPath === database.path);

          return (
            <button
              key={database.path}
              className={`recent-item ${isSelected ? "selected" : ""}`}
              onClick={() => {
                setSelectedRecent(database.path);
                setOpenPath(database.path);
              }}
              >
              <span className="database-icon">▣</span>
              <span className="recent-copy">
                <strong>{database.name}</strong>
                <small>{database.path} · {database.location}</small>
              </span>
              {isSelected && <span className="selected-label">Selected</span>}
            </button>
          );
        })}
        </div>

        <footer className="modal-footer">
          <span>Opens in this workspace</span>
          <div className="modal-footer-actions">
            <button className="button" onClick={() => setOpenDialog(false)}>
              Cancel
            </button>
            <button
              className="button orange-button"
              disabled={!openPath && !selectedRecent}
              onClick={confirmOpenDatabase}
              >
              Open database
            </button>
          </div>
        </footer>
      </section>
    </div>
  )}

  {createDialog && (
    <div className="modal-backdrop" onMouseDown={() => setCreateDialog(false)}>
      <section
        className="studio-modal create-modal"
        onMouseDown={(event) => event.stopPropagation()}
        >
        <header className="modal-header">
          <div>
            <h2>Create database</h2>
            <p>Start a local database. No server or connection string needed.</p>
          </div>
          <button
            className="modal-close"
            onClick={() => setCreateDialog(false)}
            >
            ×
          </button>
        </header>

        <label className="dialog-field">
          <span>Database name</span>
          <input
            value={databaseName}
            onChange={(event) => {
              setDatabaseName(event.target.value);

              const fileName =
                event.target.value.trim() || "database";
              setDatabaseLocation(`~/dev/${fileName}.rustql`);
            }}
            placeholder="inventory"
            />
          <small>Your file will be saved as inventory.rustql.</small>
        </label>

        <label className="dialog-field">
          <span>Save location</span>
          <div className="location-row">
            <input
              value={databaseLocation}
              onChange={(event) => setDatabaseLocation(event.target.value)}
              />
            <button className="button" onClick={browseCreateLocation}>
              Choose folder...
            </button>
          </div>
        </label>

        <label className="dialog-field">
          <span>Initial schema</span>
          <select defaultValue="main">
            <option value="main">main</option>
          </select>
          <small>A schema groups tables, views, and functions.</small>
        </label>

        <label className="checkbox-row">
          <input type="checkbox" />
          Include example tables and sample data
        </label>

        <label className="checkbox-row">
          <input type="checkbox" defaultChecked />
          Open database after creating
        </label>

        <div className="workspace-note">
          <strong>Local by default</strong>
          <span>
            Creates <code>~/dev/inventory.rustql</code>. You can add tables or
            import data next.
          </span>
        </div>

        <footer className="modal-footer">
          <span>Nothing is created until you confirm.</span>
          <div className="modal-footer-actions">
            <button className="button" onClick={() => setCreateDialog(false)}>
              Cancel
            </button>
            <button
              className="button orange-button"
              disabled={!databaseName.trim() || !databaseLocation.trim()}
              onClick={confirmCreateDatabase}
              >
              Create database
            </button>
          </div>
        </footer>
      </section>
    </div>
  )}
}
