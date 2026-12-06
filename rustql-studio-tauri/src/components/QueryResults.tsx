import type { CellValue, QueryOutput } from "../types/database";

type Props = {
  result: QueryOutput | null;
  error: string;
  running: boolean;
};

function ResultCell({ value }: { value: CellValue }) {
  return (
    <span className={value.kind === "null" ? "null-cell" : undefined}>
      {value.text}
    </span>
  );
}

export function QueryResults({ result, error, running }: Props) {
  const hasGrid = Boolean(result?.columns.length);

  return (
    <section className="query-output">
      <header className="query-output-heading">
        <strong>{hasGrid ? "Results" : "Console output"}</strong>
        <span className={error ? "query-failed" : result ? "query-succeeded" : ""}>
          {running ? "Running…" : error ? "Failed" : result?.message ?? "Not run"}
        </span>
      </header>
      {hasGrid && result ? (
        <div className="query-result-grid">
          <table className="data-grid query-data-grid">
            <thead>
              <tr>
                <th className="row-number">#</th>
                {result.columns.map((column) => <th key={column}>{column}</th>)}
              </tr>
            </thead>
            <tbody>
              {result.rows.map((row, rowIndex) => (
                <tr key={rowIndex}>
                  <td className="row-number">{rowIndex + 1}</td>
                  {row.map((cell, cellIndex) => (
                    <td key={`${rowIndex}-${cellIndex}`}><ResultCell value={cell} /></td>
                  ))}
                </tr>
              ))}
              {result.rows.length === 0 && (
                <tr><td colSpan={result.columns.length + 1} className="query-no-rows">Query returned no rows.</td></tr>
              )}
            </tbody>
          </table>
        </div>
      ) : (
        <div className={`query-console ${error ? "has-error" : ""}`}>
          <span className="console-prompt">{error ? "!" : result ? "✓" : "›"}</span>
          <pre>{error || result?.message || (running ? "Executing statement…" : "Run a statement to see its response here.")}</pre>
        </div>
      )}
    </section>
  );
}
