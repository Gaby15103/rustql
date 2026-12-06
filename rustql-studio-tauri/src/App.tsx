import { useCallback, useEffect, useRef, useState } from "react";
import type { PointerEvent } from "react";
import "./App.css";
import "./Studio.css";
import { AppHeader } from "./components/AppHeader";
import { DataGrid } from "./components/DataGrid";
import { DatabaseDialog } from "./components/DatabaseDialog";
import { Explorer } from "./components/Explorer";
import { SqlEditor } from "./components/SqlEditor";
import { QueryResults } from "./components/QueryResults";
import { SqlExtensionsDialog } from "./components/SqlExtensionsDialog";
import { databaseApi, insertRowsInTransaction } from "./services/database";
import {
  readRecentDatabases,
  rememberDatabase,
} from "./services/databaseFiles";
import type {
  CellValue,
  QueryOutput,
  RecentDatabase,
  TableInfo,
  TablePage,
} from "./types/database";
import {
  readSqlFunctions,
  saveSqlFunction,
  type SqlFunctionConfig,
} from "./services/sqlExtensions";

const PAGE_SIZE = 50;
type DialogMode = "open" | "create" | null;
type QueryTabState = {
  id: string;
  title: string;
  sql: string;
  result: QueryOutput | null;
  error: string;
};

export default function App() {
  const [path, setPath] = useState("");
  const [tables, setTables] = useState<TableInfo[]>([]);
  const [selectedTable, setSelectedTable] = useState("");
  const [page, setPage] = useState<TablePage | null>(null);
  const [offset, setOffset] = useState(0);
  const [selectedRow, setSelectedRow] = useState<number | null>(null);
  const [queryTabs, setQueryTabs] = useState<QueryTabState[]>([]);
  const [activeQueryId, setActiveQueryId] = useState<string | null>(null);
  const queryCounter = useRef(0);
  const [filter, setFilter] = useState("");
  const [tableFilter, setTableFilter] = useState("");
  const [status, setStatus] = useState(
    "Open a RustQL database to get started.",
  );
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<DialogMode>(null);
  const [recents, setRecents] = useState<RecentDatabase[]>(() =>
    readRecentDatabases(),
  );
  const [sqlFunctions, setSqlFunctions] = useState<SqlFunctionConfig[]>([]);
  const [showSqlExtensions, setShowSqlExtensions] = useState(false);
  const [sqlExtensionsReady, setSqlExtensionsReady] = useState(false);
  const [explorerWidth, setExplorerWidth] = useState(252);
  const resizeStart = useRef<{
    pointerX: number;
    explorerWidth: number;
  } | null>(null);

  function startResize(event: PointerEvent<HTMLDivElement>) {
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    resizeStart.current = {
      pointerX: event.clientX,
      explorerWidth,
    };
  }

  function moveResize(event: PointerEvent<HTMLDivElement>) {
    const start = resizeStart.current;
    if (!start) return;
    const delta = event.clientX - start.pointerX;
    setExplorerWidth(Math.max(180, Math.min(start.explorerWidth + delta, window.innerWidth - 420)));
  }

  function endResize() {
    resizeStart.current = null;
  }

  const loadPage = useCallback(async (table: string, nextOffset: number) => {
    if (!table) return;
    const nextPage = await databaseApi.readPage(table, nextOffset, PAGE_SIZE);
    setSelectedTable(table);
    setPage(nextPage);
    setOffset(nextOffset);
    setSelectedRow(null);
    setFilter("");
  }, []);

  async function refreshTables() {
    try {
      const nextTables = await databaseApi.listTables();
      setTables(nextTables);
      if (
        selectedTable &&
        !nextTables.some((table) => table.name === selectedTable)
      ) {
        setSelectedTable("");
        setPage(null);
      }
      setStatus(`Loaded ${nextTables.length} table(s).`);
    } catch (reason) {
      setError(String(reason));
    }
  }

  async function selectTable(table: string, nextOffset = 0) {
    setBusy(true);
    setError("");
    try {
      await loadPage(table, nextOffset);
      setStatus(`Loaded table ${table}.`);
    } catch (reason) {
      setError(String(reason));
      setStatus(`Could not load table ${table}.`);
    } finally {
      setBusy(false);
    }
  }

  async function openDatabase(filePath: string) {
    setBusy(true);
    setError("");
    try {
      const openedPath = await databaseApi.open(filePath);
      setPath(openedPath);
      setSelectedTable("");
      setPage(null);
      setActiveQueryId(null);
      setQueryTabs((current) => current.map((tab) => ({ ...tab, result: null, error: "" })));
      setOffset(0);
      setRecents(rememberDatabase(openedPath));
      const nextTables = await databaseApi.listTables();
      setTables(nextTables);
      if (nextTables.length > 0) await loadPage(nextTables[0].name, 0);
      setStatus(`Connected · ${openedPath}`);
    } catch (reason) {
      setError(String(reason));
      setStatus("Could not open database.");
      throw reason;
    } finally {
      setBusy(false);
    }
  }

  async function closeDatabase() {
    setBusy(true);
    try {
      await databaseApi.close();
      setPath("");
      setTables([]);
      setSelectedTable("");
      setPage(null);
      setActiveQueryId(null);
      setQueryTabs((current) => current.map((tab) => ({ ...tab, result: null, error: "" })));
      setStatus("Database closed.");
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  async function runSql() {
    if (!activeQueryId) return;
    const activeTab = queryTabs.find(({ id }) => id === activeQueryId);
    if (!activeTab) return;
    setBusy(true);
    setError("");
    setQueryTabs((current) =>
      current.map((tab) => tab.id === activeQueryId ? { ...tab, error: "" } : tab),
    );
    try {
      const result = await databaseApi.execute(activeTab.sql);
      setQueryTabs((current) =>
        current.map((tab) => tab.id === activeQueryId ? { ...tab, result, error: "" } : tab),
      );
      setStatus(result.message);
      const nextTables = await databaseApi.listTables();
      setTables(nextTables);
      if (
        selectedTable &&
        nextTables.some((table) => table.name === selectedTable)
      ) {
        await loadPage(selectedTable, offset);
      }
    } catch (reason) {
      const message = String(reason);
      setQueryTabs((current) =>
        current.map((tab) => tab.id === activeQueryId ? { ...tab, error: message } : tab),
      );
      setStatus("SQL execution failed.");
    } finally {
      setBusy(false);
    }
  }

  async function saveRows(rows: CellValue[][]) {
    if (!page || !selectedTable) {
      throw new Error("Select a table before adding a row.");
    }

    setBusy(true);
    setError("");
    try {
      try {
        await insertRowsInTransaction(selectedTable, page.columns, rows);
      } catch (reason) {
        setError(String(reason));
        setStatus("Could not save the new row.");
        throw reason;
      }

      try {
        await loadPage(selectedTable, offset);
        setStatus(`Inserted ${rows.length} row(s).`);
      } catch (reason) {
        setError(String(reason));
        setStatus("Row inserted, but the table could not be refreshed.");
      }
    } finally {
      setBusy(false);
    }
  }

  function newQuery() {
    queryCounter.current += 1;
    const id = `query-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const nextTitle = `Query ${queryCounter.current}`;
    setQueryTabs((current) => [...current, {
      id,
      title: nextTitle,
      sql: "",
      result: null,
      error: "",
    }]);
    setActiveQueryId(id);
    setError("");
    setStatus("New query ready.");
  }

  function openQueryWithSql(sql: string) {
    queryCounter.current += 1;
    const id = `query-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    setQueryTabs((current) => [...current, {
      id,
      title: `Query ${queryCounter.current}`,
      sql,
      result: null,
      error: "",
    }]);
    setActiveQueryId(id);
    setError("");
    setStatus("SQL statement ready for review.");
  }

  function closeQuery(id: string) {
    const index = queryTabs.findIndex((tab) => tab.id === id);
    const remaining = queryTabs.filter((tab) => tab.id !== id);
    setQueryTabs(remaining);
    if (activeQueryId === id) {
      setActiveQueryId(remaining[Math.max(0, index - 1)]?.id ?? null);
    }
  }

  useEffect(() => {
    const handler = () => newQuery();
    window.addEventListener("rustql:new-query", handler);
    void (async () => {
      await Promise.resolve();
      const savedFunctions = readSqlFunctions();
      setSqlFunctions(savedFunctions);
      try {
        for (const fn of savedFunctions) {
          await databaseApi.configureFunction(fn.name, fn.operation);
        }
      } catch (reason) {
        setError(`Could not restore SQL extensions: ${String(reason)}`);
      }
    })()
      .catch((reason) => {
        setError(`Could not read SQL extension settings: ${String(reason)}`);
      })
      .finally(() => setSqlExtensionsReady(true));
    void databaseApi
      .currentPath()
      .then(async (currentPath) => {
        if (!currentPath) return;
        setPath(currentPath);
        setRecents(rememberDatabase(currentPath));
        const nextTables = await databaseApi.listTables();
        setTables(nextTables);
        if (nextTables.length > 0) await loadPage(nextTables[0].name, 0);
      })
      .catch(() => undefined);

    return () => window.removeEventListener("rustql:new-query", handler);
  }, [loadPage]);

  async function configureSqlFunction(name: string, operation: string) {
    const savedConfig = { name, operation };
    const configured = await databaseApi.configureFunction(name, operation);
    try {
      const next = saveSqlFunction(savedConfig);
      setSqlFunctions(next);
    } catch (reason) {
      setSqlFunctions((current) => [...current, configured]);
      throw new Error(
        `Function registered for this session, but could not save its setting: ${String(reason)}`,
        { cause: reason },
      );
    }
    setStatus(`Registered SQL function ${configured.name}().`);
  }

  const fileName = path.split(/[\\/]/).pop() || "No database";

  return (
    <main className="studio">
      <AppHeader
        fileName={fileName}
        connected={Boolean(path)}
        busy={busy}
        onOpenDatabase={() => setDialog("open")}
        onCreateDatabase={() => setDialog("create")}
        onCloseDatabase={() => void closeDatabase()}
        onNewQuery={newQuery}
        onConfigureSql={() => setShowSqlExtensions(true)}
      />

      <div
        className="workarea"
        style={{ gridTemplateColumns: `${explorerWidth}px 5px minmax(320px, 1fr)` }}
      >
        <Explorer
          path={path}
          tables={tables}
          selectedTable={selectedTable}
          selectedRow={selectedRow}
          page={page}
          search={tableFilter}
          onSearch={setTableFilter}
          onSelect={(table) => {
            setActiveQueryId(null);
            void selectTable(table, 0);
          }}
          onRefreshTable={(table) => void selectTable(table, selectedTable === table ? offset : 0)}
          onRefresh={() => void refreshTables()}
          onOpenDatabase={() => setDialog("open")}
          onCreateDatabase={() => setDialog("create")}
          onNewQuery={newQuery}
          onEditSql={openQueryWithSql}
        />
        <div
          className="pane-splitter"
          role="separator"
          aria-label="Resize explorer"
          aria-orientation="vertical"
          onPointerDown={startResize}
          onPointerMove={moveResize}
          onPointerUp={endResize}
          onLostPointerCapture={endResize}
        />
        <section className="center-pane">
          <div className="tabbar">
            <button
              className={`tab ${activeQueryId === null ? "active" : ""}`}
              onClick={() => setActiveQueryId(null)}
            >
              ▤ {selectedTable || "Table"}
            </button>
            {queryTabs.map((tab) => (
              <button
                key={tab.id}
                className={`tab query-tab ${activeQueryId === tab.id ? "active" : ""}`}
                onClick={() => setActiveQueryId(tab.id)}
              >
                ›_ {tab.title}
                <span
                  className="tab-close"
                  role="button"
                  tabIndex={0}
                  aria-label={`Close ${tab.title}`}
                  onClick={(event) => { event.stopPropagation(); closeQuery(tab.id); }}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === " ") {
                      event.preventDefault();
                      event.stopPropagation();
                      closeQuery(tab.id);
                    }
                  }}
                >
                  ×
                </span>
              </button>
            ))}
            <button className="tab-tool" title="New query" onClick={newQuery}>＋</button>
            <div className="tab-spacer" />
            <button
              className="tab-tool"
              title="Refresh tables"
              onClick={() => void refreshTables()}
            >
              ↻
            </button>
          </div>
          {activeQueryId === null ? (
            <>
              {error && <div className="error-banner">{error}</div>}
              <DataGrid
                key={selectedTable}
                page={page}
                busy={busy || !sqlExtensionsReady}
                offset={offset}
                filter={filter}
                selectedRow={selectedRow}
                onFilter={setFilter}
                onSelectRow={setSelectedRow}
                onRefresh={() => void selectTable(selectedTable, offset)}
                onPage={(nextOffset) => void selectTable(selectedTable, nextOffset)}
                onEditSql={openQueryWithSql}
                onStatus={setStatus}
                onSaveRows={saveRows}
              />
            </>
          ) : (
            (() => {
              const activeTab = queryTabs.find(({ id }) => id === activeQueryId);
              if (!activeTab) return null;
              return (
                <div className="query-workspace">
                  <SqlEditor
                    sql={activeTab.sql}
                    busy={busy}
                    error={activeTab.error}
                    tableNames={tables.map(({ name }) => name)}
                    columns={page?.columns ?? []}
                    onSql={(sql) => setQueryTabs((current) =>
                      current.map((tab) => tab.id === activeTab.id ? { ...tab, sql, error: "" } : tab),
                    )}
                    onRun={() => void runSql()}
                    onClearError={() => setQueryTabs((current) =>
                      current.map((tab) => tab.id === activeTab.id ? { ...tab, error: "" } : tab),
                    )}
                  />
                  <div
                    className="query-result-splitter"
                    role="separator"
                    aria-label="Resize query output"
                    aria-orientation="horizontal"
                    onPointerDown={(event) => {
                      event.preventDefault();
                      event.currentTarget.setPointerCapture(event.pointerId);
                      event.currentTarget.dataset.startY = String(event.clientY);
                      event.currentTarget.dataset.startHeight = String(
                        event.currentTarget.parentElement?.querySelector(".query-editor")?.getBoundingClientRect().height ?? 260,
                      );
                    }}
                    onPointerMove={(event) => {
                      if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
                      const startY = Number(event.currentTarget.dataset.startY);
                      const startHeight = Number(event.currentTarget.dataset.startHeight);
                      const editor = event.currentTarget.parentElement?.querySelector<HTMLElement>(".query-editor");
                      if (editor) editor.style.flex = `0 0 ${Math.max(120, Math.min(startHeight + event.clientY - startY, window.innerHeight - 260))}px`;
                    }}
                    onPointerUp={(event) => event.currentTarget.releasePointerCapture(event.pointerId)}
                  />
                  <QueryResults result={activeTab.result} error={activeTab.error} running={busy} />
                </div>
              );
            })()
          )}
        </section>
      </div>

      <footer className="statusbar">
        <span className={path ? "connected" : "disconnected"}>
          ● {path ? "Connected" : "Disconnected"}
        </span>
        <span>{fileName}</span>
        <span>Read / write</span>
        <div className="statusbar-spacer" />
        <span>{busy ? "Working…" : status}</span>
        <span>Manual refresh</span>
        <span>RustQL engine</span>
      </footer>

      {dialog && (
        <DatabaseDialog
          key={dialog}
          mode={dialog}
          currentPath={path}
          recents={recents}
          busy={busy}
          onClose={() => setDialog(null)}
          onOpen={openDatabase}
          onCreate={() => setDialog("create")}
          onOpenPicker={() => setDialog("open")}
        />
      )}
      {showSqlExtensions && (
        <SqlExtensionsDialog
          functions={sqlFunctions}
          busy={busy}
          onClose={() => setShowSqlExtensions(false)}
          onRegister={configureSqlFunction}
        />
      )}
    </main>
  );
}
