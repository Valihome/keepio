/**
 * Runtime helpers for Keepio Desktop (Tauri v2).
 *
 * All `@tauri-apps/*` imports are strictly dynamic and guarded behind
 * `isTauriRuntime()`, keeping the Web/Docker bundle and runtime 100% free
 * of any Tauri dependency when running in a standard browser.
 */

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

/**
 * Resolves the local embedded backend origin (e.g. `http://127.0.0.1:54321`)
 * via the Tauri command `get_api_base_url`. Returns `null` in Web/Docker mode.
 */
export async function resolveTauriApiOrigin(): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  const { invoke } = await import('@tauri-apps/api/core');
  const url = await invoke<string>('get_api_base_url');
  const trimmed = url.trim().replace(/\/+$/, '');
  return trimmed.length > 0 ? trimmed : null;
}

/**
 * Opens the native OS folder selection dialog via `@tauri-apps/plugin-dialog`.
 * Returns the selected folder path, or `null` if cancelled or not running in Tauri.
 */
export async function pickNativeFolder(
  defaultPath?: string,
  title?: string,
): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  const { open } = await import('@tauri-apps/plugin-dialog');
  const trimmedDefault = defaultPath?.trim();
  const selected = await open({
    directory: true,
    multiple: false,
    defaultPath: trimmedDefault && trimmedDefault.length > 0 ? trimmedDefault : undefined,
    title,
  });

  return typeof selected === 'string' && selected.length > 0 ? selected : null;
}

/**
 * Opens the native OS file manager with the target file selected
 * via the Tauri command `reveal_in_explorer`. No-op outside Tauri.
 */
export async function revealInExplorer(path: string): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  const { invoke } = await import('@tauri-apps/api/core');
  await invoke<void>('reveal_in_explorer', { path });
}
