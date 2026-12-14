import { invoke } from "@tauri-apps/api/core";
import {
  type AppErrorCode,
  type AppErrorPayload,
  GravityIpcError,
} from "../../types/ipc";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && typeof window.__TAURI_INTERNALS__ !== "undefined";
}

function isErrorPayload(val: unknown): val is AppErrorPayload {
  if (typeof val !== "object" || val === null) {
    return false;
  }
  const candidate = val as Record<string, unknown>;
  return (
    typeof candidate["code"] === "string" &&
    typeof candidate["message"] === "string" &&
    typeof candidate["recoverable"] === "boolean"
  );
}

export function normalizeIpcError(err: unknown, fallbackCode: AppErrorCode = "INTERNAL_ERROR"): GravityIpcError {
  if (err instanceof GravityIpcError) {
    return err;
  }

  if (isErrorPayload(err)) {
    return new GravityIpcError(err);
  }

  if (typeof err === "string") {
    try {
      const parsed: unknown = JSON.parse(err);
      if (isErrorPayload(parsed)) {
        return new GravityIpcError(parsed);
      }
    } catch {
      // Not JSON; use plain message below
    }
    return new GravityIpcError({
      code: fallbackCode,
      message: err,
      recoverable: true,
      details: null,
    });
  }

  if (err instanceof Error) {
    return new GravityIpcError({
      code: fallbackCode,
      message: err.message,
      recoverable: true,
      details: null,
    });
  }

  return new GravityIpcError({
    code: fallbackCode,
    message: "An unexpected communication error occurred with the native backend.",
    recoverable: true,
    details: null,
  });
}

export async function invokeCommand<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (!isTauriRuntime()) {
    throw new GravityIpcError({
      code: "PLATFORM_UNSUPPORTED",
      message:
        "Native Windows IPC is unavailable in a standalone browser tab. Launch GRAVITY through the native Tauri desktop window.",
      recoverable: false,
      details: `Attempted command: ${command}`,
    });
  }

  try {
    return await invoke<T>(command, args);
  } catch (err: unknown) {
    throw normalizeIpcError(err);
  }
}
