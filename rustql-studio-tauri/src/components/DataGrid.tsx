import type { CellValue, TablePage } from "../types/database";
import {
  displayColumnType,
  makeSelectSql,
  makeUpdateSql,
  rowsToCsv,
} from "../services/database";
import { useState } from "react";

type DataGridProps = {
  page: TablePage | null;
  busy: boolean;
  offset: number;
  filter: string;
  selectedRow: number | null;
  onFilter: (filter: string) => void;
  onSelectRow: (index: number | null) => void;
  onRefresh: () => void;
  onPage: (offset: number) => void;
  onEditSql: (sql: string) => void;
  onStatus: (message: string) => void;
  onSaveRows: (rows: CellValue[][]) => Promise<void>;
};
type DraftCell = {
  value: string;
  isNull: boolean;
};
type RowMenu = { x: number; y: number; index: number } | null;
function emptyDraft(page: TablePage): DraftCell[] {
  return page.columns.map((column) => ({
    value:
      column.dataType.toLowerCase() === "bool" ||
      column.dataType.toLowerCase() === "boolean"
        ? "false"
        : "",
    isNull: false,
  }));
}

function validateDraft(page: TablePage, draft: DraftCell[]): CellValue[] {
  if (draft.length !== page.columns.length) {
    throw new Error("Provide a value for every column.");
  }

  return page.columns.map((column, index) => {
    const field = draft[index];

    if (field.isNull) {
      if (!column.nullable) {
        throw new Error(`${column.name} cannot be NULL.`);
      }
      return { kind: "null", text: "NULL" };
    }

    switch (column.dataType.toLowerCase()) {
      case "integer":
      case "int": {
        const value = Number(field.value);

        if (
          !/^\d+$/.test(field.value.trim()) ||
          !Number.isInteger(value) ||
          value < 0 ||
          value > 4_294_967_295
        ) {
          throw new Error(
            `${column.name} must be an integer from 0 to 4294967295.`,
          );
        }

        return { kind: "integer", text: String(value) };
      }

      case "bool":
      case "boolean":
        return {
          kind: "bool",
          text: field.value === "true" ? "true" : "false",
        };

      default:
        return { kind: "text", text: field.value };
    }
  });
}



function exportCsv(page: TablePage) {
  const csv = rowsToCsv(
    page.columns.map((column) => column.name),
    page.rows,
  );
  const url = URL.createObjectURL(
    new Blob([csv], { type: "text/csv;charset=utf-8" }),
  );
  const link = document.createElement("a");
  link.href = url;
  link.download = `${page.table}-${page.offset + 1}.csv`;
  link.click();
  URL.revokeObjectURL(url);
}

export function DataGrid(props: DataGridProps) {
  const [draft, setDraft] = useState<DraftCell[] | null>(null);
  const [draftError, setDraftError] = useState("");
  const [savingDraft, setSavingDraft] = useState(false);
  const [filterColumn, setFilterColumn] = useState("");
  const [filterOperator, setFilterOperator] = useState("contains");
  const [sortColumn, setSortColumn] = useState("");
  const [sortDescending, setSortDescending] = useState(false);
  const [rowMenu, setRowMenu] = useState<RowMenu>(null);

  const page = props.page;
  if (!page) {
    return (
      <div className="empty-state">
        <div className="empty-icon">▤</div>
        <strong>Select a table to browse its data</strong>
        <span>Rows are loaded on demand, not polled in the background.</span>
      </div>
    );
  }

  const selectedFilterColumn = page.columns.find(
    (column) => column.name === filterColumn,
  );
  const filterType = selectedFilterColumn?.dataType.toLowerCase() ?? "";
  const filterOperators =
    filterType === "integer" || filterType === "int"
      ? ["equals", "not equals", "greater than", "less than", "is NULL", "is not NULL"]
      : filterType === "bool" || filterType === "boolean"
        ? ["equals", "not equals", "is NULL", "is not NULL"]
        : ["contains", "starts with", "equals", "not equals", "is NULL", "is not NULL"];

  const filteredRows = page.rows
    .map((row, index) => ({ row, index }))
    .filter(({ row }) => {
      if (!props.filter.trim() && !filterOperator.includes("NULL")) return true;
      const filterValue = props.filter.trim().toLocaleLowerCase();
      const columnIndex = page.columns.findIndex(
        (column) => column.name === filterColumn,
      );
      const cells =
        columnIndex >= 0
          ? [{ cell: row[columnIndex], column: page.columns[columnIndex] }]
          : row.map((cell, index) => ({ cell, column: page.columns[index] }));

      return cells.some(({ cell }) => {
        if (!cell) return false;
        if (filterOperator === "is NULL") return cell.kind === "null";
        if (filterOperator === "is not NULL") return cell.kind !== "null";
        if (cell.kind === "null") return false;
        const candidate = cell.text.toLocaleLowerCase();
        if (filterOperator === "starts with") return candidate.startsWith(filterValue);
        if (filterOperator === "equals") return candidate === filterValue;
        if (filterOperator === "not equals") return candidate !== filterValue;
        if (filterOperator === "greater than" || filterOperator === "less than") {
          const left = Number(cell.text);
          const right = Number(props.filter);
          if (!Number.isFinite(left) || !Number.isFinite(right)) return false;
          return filterOperator === "greater than" ? left > right : left < right;
        }
        return candidate.includes(filterValue);
      });
    });

  if (sortColumn) {
    const sortIndex = page.columns.findIndex(
      (column) => column.name === sortColumn,
    );
    if (sortIndex >= 0) {
      const sortType = page.columns[sortIndex].dataType.toLowerCase();
      filteredRows.sort((left, right) => {
        const a = left.row[sortIndex];
        const b = right.row[sortIndex];
        let comparison: number;
        if (a.kind === "null" || b.kind === "null") {
          comparison = a.kind === b.kind ? 0 : a.kind === "null" ? 1 : -1;
        } else if (sortType === "integer" || sortType === "int") {
          comparison = Number(a.text) - Number(b.text);
        } else if (sortType === "bool" || sortType === "boolean") {
          comparison = Number(a.text === "true") - Number(b.text === "true");
        } else {
          comparison = a.text.localeCompare(b.text, undefined, {
            numeric: true,
            sensitivity: "base",
          });
        }
        return sortDescending ? -comparison : comparison;
      });
    }
  }
  const selected: CellValue[] | null =
    props.selectedRow == null ? null : (page.rows[props.selectedRow] ?? null);

  function updateDraft(index: number, update: Partial<DraftCell>) {
    setDraft((current) =>
      current?.map((field, fieldIndex) =>
        fieldIndex === index ? { ...field, ...update } : field,
      ) ?? null,
    );
    setDraftError("");
  }

  async function saveDraft() {
    if (!draft || !page) return;

    setSavingDraft(true);
    setDraftError("");
    try {
      await props.onSaveRows([validateDraft(page, draft)]);
      setDraft(null);
      props.onSelectRow(null);
    } catch (reason) {
      setDraftError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSavingDraft(false);
    }
  }

  return (
    <>
      <div className="table-toolbar">
        <div className="crumbs">
          <span>{page.table}</span>
          <span>/</span>
          <strong>{page.table}</strong>
        </div>
        <div className="toolbar-right">
          <span>{page.rows.length} loaded</span>
          <button className="button" disabled={props.busy} onClick={props.onRefresh}>
            ↻　Refresh data
          </button>
        </div>
      </div>
      <div className="table-actions">
        <button
          className="grid-action-icon"
          title="Add row"
          aria-label="Add row"
          disabled={props.busy || draft !== null}
          onClick={() => {
            setDraft(emptyDraft(page));
            setDraftError("");
            props.onSelectRow(null);
          }}
        >
          ＋
        </button>
        <button
          className="grid-action-icon"
          aria-label="Edit selected row in SQL"
          disabled={
            props.selectedRow == null ||
            !page.columns.some((column) => column.primaryKey)
          }
          title={
            page.columns.some((column) => column.primaryKey)
              ? "Generate an UPDATE for the selected row"
              : "This table has no primary key, so an UPDATE cannot be targeted safely"
          }
          onClick={() => {
            if (selected) {
              props.onEditSql(makeUpdateSql(page.table, page.columns, selected));
              props.onStatus(
                "Generated an UPDATE statement. Review it before running.",
              );
            }
          }}
        >
          ✎
        </button>
        <button className="grid-action-icon" title="Refresh data" aria-label="Refresh data" disabled={props.busy} onClick={props.onRefresh}>↻</button>
        <button className="grid-action-icon" title="Export CSV" aria-label="Export CSV" onClick={() => exportCsv(page)}>⇩</button>
        <span className="snapshot">Tx: Auto</span>
        <div className="table-action-spacer" />
        <button className="button" onClick={() => props.onEditSql(makeSelectSql(page.table))}>SQL</button>
      </div>
      <div className="grid-filterbar">
        <span className="filterbar-heading">▼　WHERE</span>
        <select
          className="grid-select"
          aria-label="Filter column"
          value={filterColumn}
          onChange={(event) => {
            const name = event.target.value;
            const column = page.columns.find((item) => item.name === name);
            setFilterColumn(name);
            setFilterOperator(
              column &&
                (column.dataType.toLowerCase() === "integer" ||
                  column.dataType.toLowerCase() === "int" ||
                  column.dataType.toLowerCase() === "bool" ||
                  column.dataType.toLowerCase() === "boolean")
                ? "equals"
                : "contains",
            );
          }}
        >
          <option value="">All columns</option>
          {page.columns.map((column) => (
            <option key={column.name} value={column.name}>{column.name}</option>
          ))}
        </select>
        <select
          className="grid-select"
          aria-label="Filter operation"
          value={filterOperator}
          onChange={(event) => setFilterOperator(event.target.value)}
        >
          {filterOperators.map((operator) => (
            <option key={operator} value={operator}>{operator}</option>
          ))}
        </select>
        {!filterOperator.includes("NULL") &&
          (filterType === "bool" || filterType === "boolean" ? (
            <select
              id="grid-filter-value"
              className="grid-select"
              value={props.filter}
              onChange={(event) => props.onFilter(event.target.value)}
            >
              <option value="">Any</option>
              <option value="true">true</option>
              <option value="false">false</option>
            </select>
          ) : (
        <input
          id="grid-filter-value"
          className="filter-input"
          type={filterType === "integer" || filterType === "int" ? "number" : "text"}
          placeholder={filterColumn ? "Filter value…" : "Search all columns…"}
          value={props.filter}
          onChange={(event) => props.onFilter(event.target.value)}
        />
          ))}
        <div className="grid-filter-spacer" />
        <span className="filterbar-heading">☷　ORDER BY</span>
        <select
          id="grid-sort-column"
          className="grid-select"
          value={sortColumn}
          onChange={(event) => setSortColumn(event.target.value)}
        >
          <option value="">Unsorted</option>
          {page.columns.map((column) => (
            <option key={column.name} value={column.name}>{column.name}</option>
          ))}
        </select>
        <button
          className="button sort-direction"
          disabled={!sortColumn}
          onClick={() => setSortDescending((descending) => !descending)}
          title={sortDescending ? "Descending order" : "Ascending order"}
        >
          {sortDescending ? "↓ DESC" : "↑ ASC"}
        </button>
      </div>
      <div className="grid-scroll">
        <table className="data-grid">
          <thead>
            <tr>
              <th className="row-number">#</th>
              {page.columns.map((column) => (
                <th key={column.name} title={`${displayColumnType(column)}${column.nullable ? " · nullable" : ""}`}>
                  <button
                    className="column-heading"
                    onClick={() => {
                      if (sortColumn === column.name) setSortDescending((descending) => !descending);
                      else {
                        setSortColumn(column.name);
                        setSortDescending(false);
                      }
                    }}
                  >
                    <span className="column-type-icon">{column.primaryKey ? "⚿" : "▯"}</span>
                    {column.name}
                    <span className="column-sort-indicator">
                      {sortColumn === column.name ? (sortDescending ? "⌄" : "⌃") : "↕"}
                    </span>
                  </button>
                </th>
              ))}
              {draft && <th>Actions</th>}
            </tr>
          </thead>
          <tbody>
            {filteredRows.map(({ row, index }) => (
              <tr
                key={`${page.table}-${props.offset}-${index}`}
                className={props.selectedRow === index ? "row-selected" : ""}
                onClick={() => props.onSelectRow(index)}
                onContextMenu={(event) => {
                  event.preventDefault();
                  props.onSelectRow(index);
                  setRowMenu({
                    x: Math.min(event.clientX, window.innerWidth - 220),
                    y: Math.min(event.clientY, window.innerHeight - 100),
                    index,
                  });
                }}
              >
                <td className="row-number">{props.offset + index + 1}</td>
                {row.map((cell, cellIndex) => (
                  <td
                    key={`${index}-${cellIndex}`}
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
                {draft && <td />}
              </tr>
            ))}
            {draft && (
              <tr className="draft-row">
                <td className="row-number">New</td>
                {page.columns.map((column, index) => {
                  const field = draft[index];
                  const dataType = column.dataType.toLowerCase();

                  return (
                    <td key={column.name}>
                      {column.nullable && (
                        <label className="draft-null">
                          <input
                            type="checkbox"
                            aria-label={`Set ${column.name} to NULL`}
                            checked={field.isNull}
                            disabled={savingDraft || props.busy}
                            onChange={(event) =>
                              updateDraft(index, { isNull: event.target.checked })
                            }
                          />
                          NULL
                        </label>
                      )}
                      {!field.isNull &&
                        (dataType === "bool" || dataType === "boolean" ? (
                          <select
                            className="draft-input"
                            aria-label={column.name}
                            value={field.value}
                            disabled={savingDraft || props.busy}
                            onChange={(event) =>
                              updateDraft(index, { value: event.target.value })
                            }
                          >
                            <option value="true">true</option>
                            <option value="false">false</option>
                          </select>
                        ) : (
                          <input
                            className="draft-input"
                            aria-label={column.name}
                            type={
                              dataType === "integer" || dataType === "int"
                                ? "number"
                                : "text"
                            }
                            min={
                              dataType === "integer" || dataType === "int"
                                ? 0
                                : undefined
                            }
                            max={
                              dataType === "integer" || dataType === "int"
                                ? 4_294_967_295
                                : undefined
                            }
                            step={
                              dataType === "integer" || dataType === "int"
                                ? 1
                                : undefined
                            }
                            value={field.value}
                            disabled={savingDraft || props.busy}
                            onChange={(event) =>
                              updateDraft(index, { value: event.target.value })
                            }
                          />
                        ))}
                    </td>
                  );
                })}
                <td className="draft-actions">
                  <button
                    className="button"
                    disabled={savingDraft || props.busy}
                    onClick={() => void saveDraft()}
                  >
                    Save
                  </button>
                  <button
                    className="button"
                    disabled={savingDraft || props.busy}
                    onClick={() => {
                      setDraft(null);
                      setDraftError("");
                    }}
                  >
                    Cancel
                  </button>
                  {draftError && (
                    <span className="draft-error" role="alert">
                      {draftError}
                    </span>
                  )}
                </td>
              </tr>
            )}
          </tbody>
        </table>
        {filteredRows.length === 0 && !draft && (
          <div className="grid-empty">No loaded rows match this filter.</div>
        )}
        {rowMenu && (
          <div
            className="grid-context-menu"
            style={{ left: rowMenu.x, top: rowMenu.y }}
            onMouseLeave={() => setRowMenu(null)}
          >
            <button
              disabled={!page.columns.some((column) => column.primaryKey)}
              title={
                page.columns.some((column) => column.primaryKey)
                  ? undefined
                  : "This table has no primary key, so an UPDATE cannot be targeted safely"
              }
              onClick={() => {
                const row = page.rows[rowMenu.index];
                if (row && page.columns.some((column) => column.primaryKey)) {
                  props.onEditSql(makeUpdateSql(page.table, page.columns, row));
                  props.onStatus("Generated an UPDATE statement. Review it before running.");
                }
                setRowMenu(null);
              }}
            >
              ✎　Edit row in SQL
            </button>
            <button onClick={() => { props.onRefresh(); setRowMenu(null); }}>↻　Refresh data</button>
          </div>
        )}
      </div>
      <div className="grid-footer">
        <span>
          {props.offset + (page.rows.length ? 1 : 0)}–{props.offset + page.rows.length} rows
          {selected ? " · 1 selected" : ""}
        </span>
        <div className="pagination">
          <button
            disabled={props.offset === 0 || props.busy}
            onClick={() => props.onPage(Math.max(0, props.offset - 50))}
          >
            ‹
          </button>
          <span>{Math.floor(props.offset / 50) + 1}</span>
          <button
            disabled={!page.hasMore || props.busy}
            onClick={() => props.onPage(props.offset + 50)}
          >
            ›
          </button>
        </div>
      </div>
      <div className="record-panel">
        <div className="record-heading">
          <strong>SELECTED RECORD</strong>
          <span>
            {selected
              ? `${page.table} / row ${props.offset + (props.selectedRow ?? 0) + 1}`
              : "Select a row"}
          </span>
          <small>{selected?.length ?? page.columns.length} fields</small>
        </div>
        {selected && (
          <div className="record-fields">
            {page.columns.map((column, index) => (
              <div className="record-field" key={column.name}>
                <small>{column.name}</small>
                <span>{selected[index]?.text}</span>
              </div>
            ))}
          </div>
        )}
        <div className="record-hint">
          ✎　Edit in SQL opens a prefilled statement for review.
        </div>
      </div>
    </>
  );
}
