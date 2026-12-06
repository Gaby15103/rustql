import { open, save } from "@tauri-apps/plugin-dialog";
import type { RecentDatabase } from "../types/database";

const STORAGE_KEY = "rustql.recentDatabases";

export function readRecentDatabases(): RecentDatabase[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]");
    if (!Array.isArray(value)) return [];
    return value.filter((item): item is RecentDatabase =>
      typeof item?.name === "string" &&
      typeof item?.path === "string" &&
      typeof item?.lastOpened === "string",
                       ).slice(0, 10);
  } catch {
    return [];
  }
}

export function rememberDatabase(filePath: string): RecentDatabase[] {
  const name = filePath.split(/[\\/]/).pop() || filePath;
  const updated = [
    { name, path: filePath, lastOpened: new Date().toISOString() },
    ...readRecentDatabases().filter((item) => item.path !== filePath),
  ].slice(0, 10);
  localStorage.setItem(STORAGE_KEY, JSON.stringify(updated));
  return updated;
}

export async function chooseDatabaseFile(): Promise<string | null> {
  const result = await open({
    multiple: false,
    filters: [{ name: "RustQL database", extensions: ["rustql", "db", "sqlite", "sqlite3"] }],
  });
  return typeof result === "string" ? result : null;
}

export async function chooseDatabaseSavePath(defaultName: string): Promise<string | null> {
  return await save({
    defaultPath: defaultName,
    filters: [{ name: "RustQL database", extensions: ["rustql", "db"] }],
  });
}
