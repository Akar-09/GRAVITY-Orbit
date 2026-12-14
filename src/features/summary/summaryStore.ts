import { create } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  clearAiApiKey,
  generateStorageSummary,
  getAiProviderStatus,
  previewAiSummaryPayload,
  saveAiApiKey,
  sendApprovedAiSummary,
} from "../../services/ipc/summaryApi";
import type { GravityIpcError } from "../../types/ipc";
import type {
  AiExplanationResult,
  AiPayloadApprovalSubmission,
  AiPayloadPreviewResponse,
  AiProviderStatusSnapshot,
  StorageSummaryReport,
  StorageSummaryRequest,
} from "../../types/summary";

export interface VolumeSummaryView {
  readonly lastRequest: StorageSummaryRequest;
  readonly report: StorageSummaryReport | null;
  readonly isLoadingSummary: boolean;
  readonly summaryError: GravityIpcError | null;
  readonly pendingPreview: AiPayloadPreviewResponse | null;
  readonly isBuildingPreview: boolean;
  readonly isSendingAi: boolean;
  readonly aiExplanation: AiExplanationResult | null;
  readonly aiError: GravityIpcError | null;
}

interface SummaryState {
  readonly viewsByVolume: Readonly<Record<string, VolumeSummaryView>>;
  readonly providerStatus: AiProviderStatusSnapshot | null;
  readonly isUpdatingKey: boolean;
  readonly keyStatusMessage: string | null;
  readonly keyError: GravityIpcError | null;
  loadSummaryForVolume: (request: StorageSummaryRequest) => Promise<void>;
  openAiPayloadPreview: (request: StorageSummaryRequest) => Promise<void>;
  closeAiPayloadPreview: (volumeId: string) => void;
  approveAndSendAiSummary: (volumeId: string) => Promise<void>;
  dismissAiError: (volumeId: string) => void;
  loadProviderStatus: () => Promise<void>;
  saveProviderApiKey: (rawKey: string) => Promise<boolean>;
  clearProviderApiKey: () => Promise<void>;
}

const DEFAULT_VIEW = (request: StorageSummaryRequest): VolumeSummaryView => ({
  lastRequest: request,
  report: null,
  isLoadingSummary: false,
  summaryError: null,
  pendingPreview: null,
  isBuildingPreview: false,
  isSendingAi: false,
  aiExplanation: null,
  aiError: null,
});

let summaryReqSeq = 0;

export const useSummaryStore = create<SummaryState>((set, get) => ({
  viewsByVolume: {},
  providerStatus: null,
  isUpdatingKey: false,
  keyStatusMessage: null,
  keyError: null,

  loadSummaryForVolume: async (request: StorageSummaryRequest) => {
    const seq = ++summaryReqSeq;
    const volumeId = request.volumeId;
    const prev = get().viewsByVolume[volumeId] ?? DEFAULT_VIEW(request);

    set((state) => ({
      viewsByVolume: {
        ...state.viewsByVolume,
        [volumeId]: {
          ...prev,
          lastRequest: request,
          isLoadingSummary: true,
          summaryError: null,
          pendingPreview: null,
          aiExplanation: null,
          aiError: null,
        },
      },
    }));

    try {
      const report = await generateStorageSummary(request);
      if (seq !== summaryReqSeq) {
        return;
      }
      set((state) => {
        const cur = state.viewsByVolume[volumeId] ?? DEFAULT_VIEW(request);
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              lastRequest: request,
              report,
              isLoadingSummary: false,
              summaryError: null,
            },
          },
        };
      });
    } catch (err: unknown) {
      if (seq !== summaryReqSeq) {
        return;
      }
      const ipcErr = normalizeIpcError(err);
      set((state) => {
        const cur = state.viewsByVolume[volumeId] ?? DEFAULT_VIEW(request);
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              isLoadingSummary: false,
              summaryError: ipcErr,
            },
          },
        };
      });
    }
  },

  openAiPayloadPreview: async (request: StorageSummaryRequest) => {
    const volumeId = request.volumeId;
    const prev = get().viewsByVolume[volumeId] ?? DEFAULT_VIEW(request);

    set((state) => ({
      viewsByVolume: {
        ...state.viewsByVolume,
        [volumeId]: {
          ...prev,
          lastRequest: request,
          isBuildingPreview: true,
          aiError: null,
        },
      },
    }));

    try {
      const preview = await previewAiSummaryPayload(request);
      set((state) => {
        const cur = state.viewsByVolume[volumeId] ?? DEFAULT_VIEW(request);
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              lastRequest: request,
              pendingPreview: preview,
              isBuildingPreview: false,
              aiError: null,
            },
          },
        };
      });
    } catch (err: unknown) {
      const ipcErr = normalizeIpcError(err);
      set((state) => {
        const cur = state.viewsByVolume[volumeId] ?? DEFAULT_VIEW(request);
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              pendingPreview: null,
              isBuildingPreview: false,
              aiError: ipcErr,
            },
          },
        };
      });
    }
  },

  closeAiPayloadPreview: (volumeId: string) => {
    const cur = get().viewsByVolume[volumeId];
    if (!cur) return;
    set((state) => ({
      viewsByVolume: {
        ...state.viewsByVolume,
        [volumeId]: {
          ...cur,
          pendingPreview: null,
          isBuildingPreview: false,
        },
      },
    }));
  },

  approveAndSendAiSummary: async (volumeId: string) => {
    const cur = get().viewsByVolume[volumeId];
    if (!cur || !cur.pendingPreview || cur.isSendingAi) {
      return;
    }
    const approval: AiPayloadApprovalSubmission = {
      approvalToken: cur.pendingPreview.approvalToken,
      endpointUrl: cur.pendingPreview.endpointUrl,
      providerFormat: cur.pendingPreview.providerFormat,
      modelName: cur.pendingPreview.modelName,
      approvedPayloadJson: cur.pendingPreview.exactPayloadJson,
    };
    const req = cur.lastRequest;

    // Consume the pending preview synchronously before dispatching IPC so concurrent or repeated
    // UI triggers cannot submit the same approval more than once.
    set((state) => ({
      viewsByVolume: {
        ...state.viewsByVolume,
        [volumeId]: {
          ...cur,
          pendingPreview: null,
          isSendingAi: true,
          aiError: null,
        },
      },
    }));

    try {
      const result = await sendApprovedAiSummary(req, approval);
      set((state) => {
        const latest = state.viewsByVolume[volumeId] ?? cur;
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...latest,
              pendingPreview: null,
              isSendingAi: false,
              aiExplanation: result,
              aiError: null,
            },
          },
        };
      });
      void get().loadProviderStatus();
    } catch (err: unknown) {
      const ipcErr = normalizeIpcError(err);
      // Preserve `report` (Built-In Offline Summary) completely intact while surfacing the fallback error!
      set((state) => {
        const latest = state.viewsByVolume[volumeId] ?? cur;
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...latest,
              pendingPreview: null,
              isSendingAi: false,
              aiError: ipcErr,
            },
          },
        };
      });
      void get().loadProviderStatus();
    }
  },

  dismissAiError: (volumeId: string) => {
    const cur = get().viewsByVolume[volumeId];
    if (!cur) return;
    set((state) => ({
      viewsByVolume: {
        ...state.viewsByVolume,
        [volumeId]: {
          ...cur,
          aiError: null,
        },
      },
    }));
  },

  loadProviderStatus: async () => {
    try {
      const status = await getAiProviderStatus();
      set({ providerStatus: status });
    } catch {
      // Non-fatal in standalone non-Tauri browser tests unless explicitly mocked
    }
  },

  saveProviderApiKey: async (rawKey: string) => {
    set({ isUpdatingKey: true, keyError: null, keyStatusMessage: null });
    try {
      const status = await saveAiApiKey(rawKey);
      set({
        providerStatus: status,
        isUpdatingKey: false,
        keyStatusMessage:
          "API key encrypted locally with Windows DPAPI (never stored in SQLite or logs).",
      });
      return true;
    } catch (err: unknown) {
      set({
        isUpdatingKey: false,
        keyError: normalizeIpcError(err),
      });
      return false;
    }
  },

  clearProviderApiKey: async () => {
    set({ isUpdatingKey: true, keyError: null, keyStatusMessage: null });
    try {
      const status = await clearAiApiKey();
      set({
        providerStatus: status,
        isUpdatingKey: false,
        keyStatusMessage: "Removed saved optional AI provider API key.",
      });
    } catch (err: unknown) {
      set({
        isUpdatingKey: false,
        keyError: normalizeIpcError(err),
      });
    }
  },
}));
