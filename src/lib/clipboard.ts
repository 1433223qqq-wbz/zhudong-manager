import { invoke } from "@tauri-apps/api/core";
import { isLinux } from "@/lib/platform";

async function copyViaNative(text: string): Promise<void> {
  await invoke("copy_text_to_clipboard", { text });
}

async function copyViaWeb(text: string): Promise<void> {
  await navigator.clipboard.writeText(text);
}

// Linux 上先走 WebView 的剪贴板：arboard 写完即释放剪贴板所有权，
// 没有剪贴板管理器接手时（如 KDE Wayland）会“提示成功、剪贴板为空”，
// 而且后端不报错，前端也就不会回落。GTK 会一直持有 WebView 写入的内容（#9384）。
// macOS / Windows 仍先走后端，WebView 剪贴板在失去焦点等情况下会被拒绝。
export async function copyText(text: string): Promise<void> {
  const [first, second] = isLinux()
    ? [copyViaWeb, copyViaNative]
    : [copyViaNative, copyViaWeb];
  try {
    await first(text);
    return;
  } catch (firstError) {
    try {
      await second(text);
      return;
    } catch (secondError) {
      throw secondError instanceof Error
        ? secondError
        : firstError instanceof Error
          ? firstError
          : new Error(String(secondError || firstError));
    }
  }
}

let pendingSecretClearTimer: ReturnType<typeof setTimeout> | null = null;
let pendingSecretValue: string | null = null;

export function cancelPendingSecretClipboardClear(): void {
  if (pendingSecretClearTimer !== null) {
    clearTimeout(pendingSecretClearTimer);
    pendingSecretClearTimer = null;
  }
  pendingSecretValue = null;
}

/**
 * Immediately clears the clipboard if a pending secret copy matches the
 * current clipboard contents (e.g., on account logout/switch).
 */
export function flushPendingSecretClipboardClear(): void {
  const expected = pendingSecretValue;
  cancelPendingSecretClipboardClear();
  if (!expected) return;
  const readText = navigator.clipboard?.readText;
  if (typeof readText !== "function") return;
  void readText
    .call(navigator.clipboard)
    .then((current) => {
      if (current === expected) {
        return copyText("").catch(() => undefined);
      }
      return undefined;
    })
    .catch(() => undefined);
}

/**
 * Copy a sensitive secret (such as an `sk-` API Key) to the clipboard and
 * schedule a best-effort auto-clear after `clearAfterMs` (default 60s).
 * Only clears the clipboard if `navigator.clipboard.readText()` confirms the
 * clipboard still holds the exact copied secret, so unrelated user clipboard
 * data is never overwritten.
 */
export async function copySecretText(
  text: string,
  clearAfterMs = 60_000,
): Promise<void> {
  await copyText(text);
  cancelPendingSecretClipboardClear();
  if (!text || clearAfterMs <= 0) {
    return;
  }
  pendingSecretValue = text;
  pendingSecretClearTimer = setTimeout(() => {
    const expected = pendingSecretValue;
    pendingSecretClearTimer = null;
    pendingSecretValue = null;
    if (!expected) return;
    const readText = navigator.clipboard?.readText;
    if (typeof readText !== "function") return;
    void readText
      .call(navigator.clipboard)
      .then((current) => {
        if (current === expected) {
          return copyText("").catch(() => undefined);
        }
        return undefined;
      })
      .catch(() => undefined);
  }, clearAfterMs);
}
