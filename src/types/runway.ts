export type RunwayStatus =
  | "depleting"
  | "stable"
  | "growing"
  | "insufficient_history"
  | "capacity_changed_reset"
  | "volume_unavailable";

export type RunwayConfidence = "high" | "moderate" | "low";

export interface RunwayForecast {
  readonly volumeId: string;
  readonly displayName: string;
  readonly status: RunwayStatus;
  readonly currentFreeBytes: number | null;
  readonly currentTotalBytes: number | null;
  readonly lowSpaceWarningThresholdBytes: number | null;
  readonly alreadyBelowLowSpaceWarning: boolean;
  readonly netDailyFreeChangeBytes: number | null;
  readonly daysToLowSpaceWarning: number | null;
  readonly estimatedLowSpaceAt: string | null;
  readonly daysToFullDepletion: number | null;
  readonly estimatedDepletionAt: string | null;
  readonly confidence: RunwayConfidence | null;
  readonly observationsInEpochCount: number;
  readonly populatedBucketsCount: number;
  readonly requiredBucketsCount: number;
  readonly historySpanSecs: number;
  readonly minRequiredSpanSecs: number;
  readonly maxGapSecs: number;
  readonly hasLargeGap: boolean;
  readonly latestObservationAgeSecs: number | null;
  readonly isLatestObservationStale: boolean;
  readonly capacityChangedAt: string | null;
  readonly previousTotalBytes: number | null;
  readonly evaluatedAt: string;
  readonly headline: string;
  readonly explanation: string;
}
