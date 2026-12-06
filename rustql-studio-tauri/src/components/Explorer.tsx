import { useState } from "react";
import type { ColumnInfo, TableInfo, TablePage } from "../types/database";
import {
  displayColumnType,
  makeSelectSql,
  makeUpdateSql,
} from "../services/database";

type Props = {
  path: string;
  tables: TableInfo[];
  selectedTable: string;
  selectedRow: number | null;
  page: TablePage | null;
  search: string;
  onSearch: (value: string) => void;
  onSelect: (table: string) => void;
  onRefreshTable: (table: string) => void;
  onRefresh: () => void;
  onOpenDatabase: () => void;
  onCreateDatabase: () => void;
  onNewQuery: () => void;
  onEditSql: (sql: string) => void;
};

function ColumnsTree({ columns }: { columns: ColumnInfo[] }) {
  return (
    <details>
      <summary>▤　Columns</summary>
      <div className="tree-children metadata">
        {columns.map((column) => (
      <div className="column-node" key={column.name}>
        <span>{column.primaryKey ? "⚿" : "▤"}</span>
        <span>{column.name}</span>
        <small>{displayColumnType(column)}{column.primaryKey ? " · PK" : ""}</small>
      </div>
    ))}
      </div>
    </details>
  );
}

export function Explorer(props: Props) {
  const { path, tables, selectedTable, selectedRow, page, search, onSearch, onSelect, onRefreshTable, onRefresh, onOpenDatabase, onCreateDatabase, onNewQuery, onEditSql } = props;
  const fileName = path.split(/[\\/]/).pop() || "No database";
  const visibleTables = tables.filter(({ name }) => name.toLowerCase().includes(search.trim().toLowerCase()));
  const [contextTable, setContextTable] = useState<string | null>(null);

  return (
    <aside className="explorer">
      <div className="section-title">
        <span>EXPLORER</span>
        <div className="icon-actions">
          <button title="Refresh tables" disabled={!path} onClick={onRefresh}>↻</button>
          <button title="New query" onClick={onNewQuery}>＋</button>
        </div>
      </div>
      <div className="explorer-database">
        <button className="database-switcher" onClick={onOpenDatabase} title="Open recent or choose a database">
          <span className="database-icon">▣</span>
          <span><strong>{fileName}</strong><small>{path ? "Local database · RustQL" : "No database connected"}</small></span>
          <span className="database-chevron">⌄</span>
        </button>
        <div className="database-actions">
          <button onClick={onOpenDatabase}>Open…</button>
          <button onClick={onCreateDatabase}>Create…</button>
        </div>
      </div>
      <input className="object-search" placeholder="⌕  Find an object..." value={search} onChange={(event) => onSearch(event.target.value)} />
      <div className="tree">
        {path ? (
      <>
        <div className="tree-root">▾　▣　{fileName}</div>
        <details open>
          <summary>▦　Tables <span>{tables.length}</span></summary>
          <div className="tree-children">
            {visibleTables.map(({ name }) => (
        <details key={name} open={selectedTable === name}>
          <summary
            className={selectedTable === name ? "selected" : ""}
            onDoubleClick={() => onSelect(name)}
            onContextMenu={(event) => {
              event.preventDefault();
              setContextTable(name);
            }}
          >
            ▤　{name}
          </summary>
          {contextTable === name && (
            <div className="tree-context-menu" onMouseLeave={() => setContextTable(null)}>
              <button onClick={() => { onSelect(name); setContextTable(null); }}>Browse data</button>
              <button onClick={() => { onRefreshTable(name); setContextTable(null); }}>↻　Refresh table data</button>
              <button onClick={() => { onEditSql(makeSelectSql(name)); setContextTable(null); }}>Select all in SQL</button>
              <button
                disabled={
                  selectedTable !== name ||
                  selectedRow == null ||
                  !page ||
                  !page.columns.some((column) => column.primaryKey)
                }
                onClick={() => {
                  if (page && selectedTable === name && selectedRow != null) {
                    onEditSql(makeUpdateSql(name, page.columns, page.rows[selectedRow]));
                  }
                  setContextTable(null);
                }}
              >
                Edit selected row in SQL
              </button>
            </div>
          )}
          {selectedTable === name && page && (
          <div className="tree-children metadata">
            <button className="browse-data-link" onClick={() => onSelect(name)}>Browse data</button>
            <ColumnsTree columns={page.columns} />
            <details><summary>⚿　Keys</summary><div className="tree-note">Key constraints are displayed with column details.</div></details>
            <details><summary>ϟ　Indexes</summary><div className="tree-note">Index metadata is not exposed yet.</div></details>
          </div>
        )}
        </details>
      ))}
          </div>
        </details>
        <details><summary>▧　Views</summary><div className="tree-note">Views are not exposed by RustQL yet.</div></details>
        <details><summary>ƒ　Internal functions <span className="feature-badge">Unavailable</span></summary><div className="feature-note"><strong>Function catalog</strong><span>RustQL does not expose function metadata to Studio yet.</span></div></details>
        <details><summary>◇　Custom types <span className="feature-badge">Unavailable</span></summary><div className="feature-note"><strong>Type catalog</strong><span>Custom types are not supported by the current schema API.</span></div></details>
      </>
    ) : <div className="empty-explorer">Open a database to browse its tables.</div>}
      </div>
      <div className="explorer-footer">
        <div className="path-label" title={path}>◉　{path || "No database open"}</div>
      </div>
    </aside>
  );
}
