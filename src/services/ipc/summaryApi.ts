import { invokeCommand } from "./client";
import type {
  AiExplanationResult,
  AiPayloadApprovalSubmission,
  AiPayloadPreviewResponse,
  AiProviderStatusSnapshot,
  StorageSummaryReport,
  StorageSummaryRequest,
} from "../../types/summary";

export function generateStorageSummary(
  request: StorageSummaryRequest,
): Promise<StorageSummaryReport> {
  return invokeCommand<StorageSummaryReport>("generate_storage_summary", {
    request,
  });
}

export function previewAiSummaryPayload(
  request: StorageSummaryRequest,
): Promise<AiPayloadPreviewResponse> {
  return invokeCommand<AiPayloadPreviewResponse>("preview_ai_summary_payload", {
    request,
  });
}

export function sendApprovedAiSummary(
  request: StorageSummaryRequest,
  approval: AiPayloadApprovalSubmission,
): Promise<AiExplanationResult> {
  return invokeCommand<AiExplanationResult>("send_approved_ai_summary", {
    request,
    approval,
  });
}

export function getAiProviderStatus(): Promise<AiProviderStatusSnapshot> {
  return invokeCommand<AiProviderStatusSnapshot>("get_ai_provider_status");
}

export function saveAiApiKey(apiKey: string): Promise<AiProviderStatusSnapshot> {
  return invokeCommand<AiProviderStatusSnapshot>("save_ai_api_key", {
    apiKey,
  });
}

export function clearAiApiKey(): Promise<AiProviderStatusSnapshot> {
  return invokeCommand<AiProviderStatusSnapshot>("clear_ai_api_key");
}
