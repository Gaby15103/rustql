type Props = {
  fileName: string;
  connected: boolean;
  busy: boolean;
  onOpenDatabase: () => void;
  onCreateDatabase: () => void;
  onCloseDatabase: () => void;
  onNewQuery: () => void;
  onConfigureSql: () => void;
};

export function AppHeader({
  fileName,
  connected,
  busy,
  onOpenDatabase,
  onCreateDatabase,
  onCloseDatabase,
  onNewQuery,
  onConfigureSql,
}: Props) {
  return (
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
        <button onClick={onOpenDatabase}>Open database</button>
        <button onClick={onCreateDatabase}>Create database</button>
        {connected && (
          <button disabled={busy} onClick={onCloseDatabase}>Close</button>
        )}
        <button onClick={onNewQuery}>＋ New query</button>
        <button onClick={onConfigureSql}>SQL extensions</button>
      </div>
    </header>
  );
}
