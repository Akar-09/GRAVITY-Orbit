import type { DiffConfidence } from "./detective";
import type { AiProviderFormat, AiSummaryMode } from "./settings";

export type SummaryQuestionIntent =
  | "since_baseline"
  | "selected_comparison"
  | "recent_drops"
  | "runway_outlook";

export interface StorageSummaryRequest {
  readonly volumeId: string;
  readonly questionIntent?: SummaryQuestionIntent | undefined;
  readonly userQuestion?: string | undefined;
  readonly fromSnapshotId?: string | undefined;
  readonly toSnapshotId?: string | undefined;
}

export interface SummaryEvidenceFact {
  readonly label: string;
  readonly value: string;
  readonly sourceNote: string;
}

export interface SummaryLocalHotspotRef {
  readonly displayPath: string;
  readonly relativePath: string;
  readonly allocatedDeltaBytes: number;
  readonly filesCountDelta: number;
  readonly confidence: DiffConfidence;
}

export type SummaryUncertaintyKind =
  | "coverage_changed"
  | "skipped_paths"
  | "grouped_files"
  | "sparse_history"
  | "single_baseline_only"
  | "no_baseline_yet"
  | "partition_resized"
  | "read_only_scope_note";

export interface SummaryUncertaintyNotice {
  readonly kind: SummaryUncertaintyKind;
  readonly title: string;
  readonly detail: string;
}

export interface BuiltInStorageSummary {
  readonly volumeId: string;
  readonly driveDisplayName: string;
  readonly mountPoint: string;
  readonly resolvedIntent: SummaryQuestionIntent;
  readonly interpretedQuestion: string;
  readonly generatedAt: string;
  readonly fromTimestamp: string | null;
  readonly fromLabel: string | null;
  readonly toTimestamp: string | null;
  readonly toLabel: string | null;
  readonly liveMeasuredAt: string;
  readonly headline: string;
  readonly answerParagraphs: readonly string[];
  readonly evidenceFacts: readonly SummaryEvidenceFact[];
  readonly localHotspots: readonly SummaryLocalHotspotRef[];
  readonly uncertainties: readonly SummaryUncertaintyNotice[];
  readonly suggestedNextSteps: readonly string[];
}

export interface StorageSummaryReport {
  readonly builtInSummary: BuiltInStorageSummary;
  readonly aiMode: AiSummaryMode;
  readonly aiAvailableForApproval: boolean;
}

export interface AiPayloadPreviewResponse {
  readonly approvalToken: string;
  readonly mode: AiSummaryMode;
  readonly providerFormat: AiProviderFormat;
  readonly endpointUrl: string;
  readonly endpointOrigin: string;
  readonly modelName: string;
  readonly hasSavedApiKey: boolean;
  readonly systemPrompt: string;
  readonly exactPayloadJson: string;
  readonly payloadBytes: number;
  readonly exclusionGuarantees: readonly string[];
}

export interface AiPayloadApprovalSubmission {
  readonly approvalToken: string;
  readonly endpointUrl: string;
  readonly providerFormat: AiProviderFormat;
  readonly modelName: string;
  readonly approvedPayloadJson: string;
}

export interface AiExplanationResult {
  readonly requestId: string;
  readonly generatedAt: string;
  readonly providerMode: AiSummaryMode;
  readonly providerFormat: AiProviderFormat;
  readonly endpointOrigin: string;
  readonly modelName: string;
  readonly payloadBytes: number;
  readonly explanationParagraphs: readonly string[];
}

export interface AiAuditLogEntry {
  readonly requestId: string;
  readonly createdAt: string;
  readonly providerMode: AiSummaryMode;
  readonly providerFormat: AiProviderFormat;
  readonly endpointOrigin: string;
  readonly modelName: string;
  readonly questionIntent: SummaryQuestionIntent;
  readonly payloadBytes: number;
  readonly succeeded: boolean;
  readonly httpStatus: number | null;
  readonly errorCode: string | null;
}

export interface AiProviderStatusSnapshot {
  readonly mode: AiSummaryMode;
  readonly providerFormat: AiProviderFormat;
  readonly endpointUrl: string;
  readonly modelName: string;
  readonly hasSavedApiKey: boolean;
  readonly maskedKeyHint: string | null;
  readonly totalRecordedRequests: number;
  readonly recentAuditEntries: readonly AiAuditLogEntry[];
}
