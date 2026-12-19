import { beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
const isLinuxMock = vi.fn(() => false);

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock("@/lib/platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/platform")>()),
  isLinux: () => isLinuxMock(),
}));

import {
  cancelPendingSecretClipboardClear,
  copySecretText,
  copyText,
  flushPendingSecretClipboardClear,
} from "@/lib/clipboard";

const writeTextMock = vi.fn();
const readTextMock = vi.fn();

beforeEach(() => {
  cancelPendingSecretClipboardClear();
  invokeMock.mockReset().mockResolvedValue(true);
  writeTextMock.mockReset().mockResolvedValue(undefined);
  readTextMock.mockReset().mockResolvedValue("");
  isLinuxMock.mockReset().mockReturnValue(false);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText: writeTextMock, readText: readTextMock },
  });
});

describe("copyText", () => {
  it("uses the native clipboard command first off Linux", async () => {
    await copyText("hello");
    expect(invokeMock).toHaveBeenCalledWith("copy_text_to_clipboard", {
      text: "hello",
    });
    expect(writeTextMock).not.toHaveBeenCalled();
  });

  it("falls back to the web clipboard when the native command fails", async () => {
    invokeMock.mockRejectedValue(new Error("native failed"));
    await copyText("hello");
    expect(writeTextMock).toHaveBeenCalledWith("hello");
  });

  it("uses the web clipboard first on Linux (#9384)", async () => {
    isLinuxMock.mockReturnValue(true);
    await copyText("code");
    expect(writeTextMock).toHaveBeenCalledWith("code");
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("falls back to the native command on Linux when the web clipboard fails", async () => {
    isLinuxMock.mockReturnValue(true);
    writeTextMock.mockRejectedValue(new Error("denied"));
    await copyText("code");
    expect(invokeMock).toHaveBeenCalledWith("copy_text_to_clipboard", {
      text: "code",
    });
  });

  it("throws when both paths fail", async () => {
    invokeMock.mockRejectedValue(new Error("native failed"));
    writeTextMock.mockRejectedValue(new Error("web failed"));
    await expect(copyText("x")).rejects.toThrow("web failed");
  });
});

describe("copySecretText", () => {
  it("auto-clears the clipboard after timeout only if it still holds the copied secret", async () => {
    vi.useFakeTimers();
    try {
      readTextMock.mockResolvedValueOnce("sk-secret-key-123456");
      await copySecretText("sk-secret-key-123456", 5_000);
      expect(invokeMock).toHaveBeenCalledWith("copy_text_to_clipboard", {
        text: "sk-secret-key-123456",
      });

      await vi.advanceTimersByTimeAsync(5_000);
      expect(invokeMock).toHaveBeenCalledWith("copy_text_to_clipboard", {
        text: "",
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not clobber unrelated clipboard content when clearing", async () => {
    vi.useFakeTimers();
    try {
      readTextMock.mockResolvedValueOnce("user-copied-something-else");
      await copySecretText("sk-secret-key-999999", 5_000);
      invokeMock.mockClear();

      await vi.advanceTimersByTimeAsync(5_000);
      expect(invokeMock).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("clears matching secret immediately when flushed on logout", async () => {
    readTextMock.mockResolvedValueOnce("sk-secret-logout-12345");
    await copySecretText("sk-secret-logout-12345", 60_000);
    invokeMock.mockClear();

    flushPendingSecretClipboardClear();
    await Promise.resolve();
    await Promise.resolve();
    expect(invokeMock).toHaveBeenCalledWith("copy_text_to_clipboard", {
      text: "",
    });
  });
});
