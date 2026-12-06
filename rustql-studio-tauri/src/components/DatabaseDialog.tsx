import { useState } from "react";
import type { RecentDatabase } from "../types/database";
import { chooseDatabaseFile, chooseDatabaseSavePath } from "../services/databaseFiles";

type Props = {
  mode: "open" | "create";
  currentPath: string;
  recents: RecentDatabase[];
  busy: boolean;
  onClose: () => void;
  onOpen: (path: string) => Promise<void>;
  onCreate: () => void;
  onOpenPicker: () => void;
};

export function DatabaseDialog({ mode, currentPath, recents, busy, onClose, onOpen, onCreate, onOpenPicker }: Props) {
  const [selectedPath, setSelectedPath] = useState(mode === "open" ? currentPath : "");
  const [databaseName, setDatabaseName] = useState("inventory");
  const [error, setError] = useState("");

  async function browse() {
    try {
      const path = mode === "open"
        ? await chooseDatabaseFile()
        : await chooseDatabaseSavePath(`${databaseName || "database"}.rustql`);
      if (path) setSelectedPath(path);
    } catch (reason) {
      setError(String(reason));
    }
  }

  async function confirm() {
    if (!selectedPath.trim()) {
      setError("Choose a database file first.");
      return;
    }
    try {
      await onOpen(selectedPath.trim());
      onClose();
    } catch (reason) {
      setError(String(reason));
    }
  }

  return (
    <div className="modal-backdrop" onMouseDown={onClose}>
      <section className="studio-modal" onMouseDown={(event) => event.stopPropagation()}>
        <header className="modal-header">
          <div>
            <h2>{mode === "open" ? "Open database" : "Create database"}</h2>
            <p>{mode === "open"
              ? "Connect to an existing local RustQL database."
            : "Start a local database. No server or connection string needed."}</p>
          </div>
          <button className="modal-close" onClick={onClose} aria-label="Close dialog">×</button>
        </header>

        {mode === "open" ? (
      <>
        <div className="modal-tabs"><button className="active">Recent databases</button><button onClick={() => void browse()}>Browse local file</button></div>
        <label className="dialog-field"><span>File path</span><input value={selectedPath} onChange={(event) => setSelectedPath(event.target.value)} placeholder="Choose a .rustql file" /></label>
        <div className="browse-row"><span>Choose a RustQL file on your machine.</span><button className="button" onClick={() => void browse()}>Browse files...</button></div>
        <div className="recent-heading">RECENT DATABASES</div>
        <div className="recent-list">
          {recents.length ? recents.map((database) => (
        <button key={database.path} className={`recent-item ${selectedPath === database.path ? "selected" : ""}`} onClick={() => setSelectedPath(database.path)}>
          <span className="database-icon">▣</span>
          <span className="recent-copy"><strong>{database.name}</strong><small>{database.path}</small></span>
          {selectedPath === database.path && <span className="selected-label">Selected</span>}
        </button>
      )) : <p className="dialog-empty">No recent databases yet. Browse for a local file.</p>}
        </div>
      </>
    ) : (
      <>
        <label className="dialog-field"><span>Database name</span><input value={databaseName} onChange={(event) => setDatabaseName(event.target.value)} placeholder="inventory" /><small>Choose the database file name.</small></label>
        <label className="dialog-field"><span>Database file</span><div className="location-row"><input value={selectedPath} onChange={(event) => setSelectedPath(event.target.value)} placeholder={`${databaseName || "database"}.rustql`} /><button className="button" onClick={() => void browse()}>Choose file...</button></div></label>
        <div className="workspace-note"><strong>Local by default</strong><span>RustQL creates the database file when it is opened. Nothing is created until you confirm.</span></div>
      </>
    )}

        {error && <div className="dialog-error">{error}</div>}
        <footer className="modal-footer">
          <span>{mode === "open" ? "Opens in this workspace" : "Creates and opens the database"}</span>
          <div className="modal-footer-actions">
            {mode === "open" ? (
              <button className="button" onClick={onCreate}>Create database…</button>
            ) : (
              <button className="button" onClick={onOpenPicker}>Recent / Open…</button>
            )}
            <button className="button" onClick={onClose}>Cancel</button>
            <button className="button orange-button" disabled={busy || (mode === "create" && !databaseName.trim())} onClick={() => void confirm()}>
              {busy ? "Opening..." : mode === "open" ? "Open database" : "Create database"}
            </button>
          </div>
        </footer>
      </section>
    </div>
  );
}
