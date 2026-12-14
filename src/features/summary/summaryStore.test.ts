import { beforeEach, describe, expect, it, vi } from "vitest";
import * as summaryApi from "../../services/ipc/summaryApi";
import { GravityIpcError } from "../../types/ipc";
import type {
  AiPayloadPreviewResponse,
  StorageSummaryReport,
} from "../../types/summary";
import { useSummaryStore } from "./summaryStore";

const SAMPLE_REPORT: StorageSummaryReport = {
  aiMode: "local_loopback",
  aiAvailableForApproval: true,
  builtInSummary: {
    volumeId: "vol:{c-test}",
    driveDisplayName: "System (C:)",
    mountPoint: "C:\\",
    resolvedIntent: "since_baseline",
    interpretedQuestion: "What changed on System (C:) since my baseline?",
    generatedAt: "2026-12-05T23:50:00.000Z",
    fromTimestamp: "2026-12-01T10:00:00.000Z",
    fromLabel: "Pinned Baseline",
    toTimestamp: "2026-12-05T14:20:00.000Z",
    toLabel: "Saved Snapshot",
    liveMeasuredAt: "2026-12-05T23:50:00.000Z",
    headline:
      "System (C:): Windows used space +4.00 GB · Scanned folders +3.00 GB",
    answerParagraphs: [
      "Between 2026-12-01 10:00 UTC and 2026-12-05 14:20 UTC on System (C:), Windows used space increased by +4.00 GB while scanned folders grew by +3.00 GB, leaving a +1.00 GB difference between measurements.",
    ],
    evidenceFacts: [
      {
        label: "Difference Between Measurements",
        value: "+1.00 GB",
        sourceNote:
          "Windows volume-wide usage delta minus user-readable scanned folder delta.",
      },
    ],
    localHotspots: [
      {
        displayPath: "C:\\ProjectAlpha",
        relativePath: "ProjectAlpha",
        allocatedDeltaBytes: 3 * 1024 * 1024 * 1024,
        filesCountDelta: 12,
        confidence: "verified",
      },
    ],
    uncertainties: [
      {
        kind: "coverage_changed",
        title: "Uncertain · 1 Newly Unreadable Folder",
        detail:
          "1 folder (40.00 MB in the earlier snapshot) became unreadable in the newer scan.",
      },
    ],
    suggestedNextSteps: [],
  },
};

const SAMPLE_PREVIEW: AiPayloadPreviewResponse = {
  approvalToken: "apr-1765057383000-1-0123456789abcdef",
  mode: "local_loopback",
  providerFormat: "ollama_chat",
  endpointUrl: "http://127.0.0.1:11434/api/chat",
  endpointOrigin: "http://127.0.0.1:11434",
  modelName: "llama3.2",
  hasSavedApiKey: false,
  systemPrompt: "Explain only recorded measurements.",
  exactPayloadJson: JSON.stringify(
    {
      schemaVersion: "gravity.summary.v1",
      drive: { driveDesignator: "Drive C:" },
    },
    null,
    2,
  ),
  payloadBytes: 98,
  exclusionGuarantees: [
    "Zero file contents or document text",
    "Zero full or relative folder/file paths",
    "One-time approval only; automatic HTTP redirects disabled",
  ],
};

describe("useSummaryStore", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    useSummaryStore.setState({
      viewsByVolume: {},
      providerStatus: null,
      isUpdatingKey: false,
      keyStatusMessage: null,
      keyError: null,
    });
  });

  it("consumes one-time approval atomically under concurrent/repeated calls and preserves offline summary on redirect error", async () => {
    vi.spyOn(summaryApi, "generateStorageSummary").mockResolvedValue(
      SAMPLE_REPORT,
    );
    vi.spyOn(summaryApi, "previewAiSummaryPayload").mockResolvedValue(
      SAMPLE_PREVIEW,
    );
    const sendSpy = vi
      .spyOn(summaryApi, "sendApprovedAiSummary")
      .mockImplementation(async () => {
        await new Promise((resolve) => setTimeout(resolve, 25));
        throw new GravityIpcError({
          code: "AI_PROVIDER_FAILED",
          message:
            "The AI endpoint returned HTTP 307 (redirect). Automatic redirects are disabled so approved measurements and credentials are never forwarded. GRAVITY's built-in offline summary remains available.",
          recoverable: true,
          details: null,
        });
      });
    vi.spyOn(summaryApi, "getAiProviderStatus").mockResolvedValue({
      mode: "local_loopback",
      providerFormat: "ollama_chat",
      endpointUrl: "http://127.0.0.1:11434/api/chat",
      modelName: "llama3.2",
      hasSavedApiKey: false,
      maskedKeyHint: null,
      totalRecordedRequests: 1,
      recentAuditEntries: [],
    });

    await useSummaryStore.getState().loadSummaryForVolume({
      volumeId: "vol:{c-test}",
    });

    let view = useSummaryStore.getState().viewsByVolume["vol:{c-test}"];
    expect(view?.report?.builtInSummary.headline).toContain("+4.00 GB");

    await useSummaryStore.getState().openAiPayloadPreview({
      volumeId: "vol:{c-test}",
    });
    view = useSummaryStore.getState().viewsByVolume["vol:{c-test}"];
    expect(view?.pendingPreview?.exactPayloadJson).toContain('"Drive C:"');
    expect(view?.pendingPreview?.exactPayloadJson).not.toContain(
      "ProjectAlpha",
    );

    // Fire 3 concurrent approve calls + 1 sequential replay with the single preview
    await Promise.all([
      useSummaryStore.getState().approveAndSendAiSummary("vol:{c-test}"),
      useSummaryStore.getState().approveAndSendAiSummary("vol:{c-test}"),
      useSummaryStore.getState().approveAndSendAiSummary("vol:{c-test}"),
    ]);
    await useSummaryStore.getState().approveAndSendAiSummary("vol:{c-test}");

    expect(sendSpy).toHaveBeenCalledTimes(1);
    expect(sendSpy).toHaveBeenCalledWith(
      { volumeId: "vol:{c-test}" },
      {
        approvalToken: SAMPLE_PREVIEW.approvalToken,
        endpointUrl: SAMPLE_PREVIEW.endpointUrl,
        providerFormat: SAMPLE_PREVIEW.providerFormat,
        modelName: SAMPLE_PREVIEW.modelName,
        approvedPayloadJson: SAMPLE_PREVIEW.exactPayloadJson,
      },
    );

    view = useSummaryStore.getState().viewsByVolume["vol:{c-test}"];
    // Offline summary MUST remain completely intact after redirect provider failure!
    expect(view?.report?.builtInSummary.headline).toContain("+4.00 GB");
    expect(view?.pendingPreview).toBeNull();
    expect(view?.aiError?.code).toBe("AI_PROVIDER_FAILED");
    expect(view?.aiError?.message).toContain("HTTP 307 (redirect)");
  });
});
