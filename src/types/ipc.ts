export type AppErrorCode =
  | "PLATFORM_UNSUPPORTED"
  | "VOLUME_NOT_FOUND"
  | "DRIVE_QUERY_FAILED"
  | "SCAN_ALREADY_RUNNING"
  | "SCAN_NOT_FOUND"
  | "TREE_UNAVAILABLE_FOR_SCAN"
  | "EXPLORER_NODE_NOT_FOUND"
  | "SNAPSHOT_NOT_FOUND"
  | "INCOMPATIBLE_SNAPSHOT"
  | "CLEANUP_BUSY"
  | "AI_PROVIDER_FAILED"
  | "DATABASE_ERROR"
  | "VALIDATION_ERROR"
  | "INTERNAL_ERROR";

export interface AppErrorPayload {
  readonly code: AppErrorCode;
  readonly message: string;
  readonly recoverable: boolean;
  readonly details?: string | null;
}

export class GravityIpcError extends Error {
  public readonly code: AppErrorCode;
  public readonly recoverable: boolean;
  public readonly details: string | null;

  public constructor(payload: AppErrorPayload) {
    super(payload.message);
    this.name = "GravityIpcError";
    this.code = payload.code;
    this.recoverable = payload.recoverable;
    this.details = payload.details ?? null;
  }
}
