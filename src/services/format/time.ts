export function formatObservedTime(isoTimestamp: string): string {
  const parsed = new Date(isoTimestamp);
  if (Number.isNaN(parsed.getTime())) {
    return "Unknown time";
  }
  return parsed.toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function formatObservedDateTime(isoTimestamp: string): string {
  const parsed = new Date(isoTimestamp);
  if (Number.isNaN(parsed.getTime())) {
    return "Unknown date";
  }
  return parsed.toLocaleString([], {
    month: "short",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function formatPeriodBrief(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 60) {
    return "< 1m";
  }
  const totalMins = Math.floor((seconds + 30) / 60);
  const hours = Math.floor(totalMins / 60);
  const mins = totalMins % 60;
  if (hours === 0) {
    return `${mins}m`;
  }
  if (mins === 0) {
    return `${hours}h`;
  }
  return `${hours}h ${mins}m`;
}

export function formatRelativeScanTime(
  isoTimestamp: string,
  nowMs: number = Date.now(),
): string {
  const parsed = new Date(isoTimestamp);
  const ts = parsed.getTime();
  if (Number.isNaN(ts)) {
    return "Scanned recently";
  }
  const diffSec = Math.max(0, Math.floor((nowMs - ts) / 1000));
  if (diffSec < 60) {
    return "Just scanned";
  }
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) {
    return `Scanned ${diffMin} min ago`;
  }
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) {
    return `Scanned ${diffHr} hr ago`;
  }
  const diffDays = Math.floor(diffHr / 24);
  if (diffDays === 1) {
    return "Scanned yesterday";
  }
  if (diffDays < 7) {
    return `Scanned ${diffDays} days ago`;
  }
  return `Scanned ${parsed.toLocaleDateString([], {
    month: "short",
    day: "numeric",
  })}`;
}

export function formatShortDateRange(fromIso: string, toIso: string): string {
  const fromDate = new Date(fromIso);
  const toDate = new Date(toIso);
  if (Number.isNaN(fromDate.getTime()) || Number.isNaN(toDate.getTime())) {
    return "Saved scans";
  }
  const fromMonth = fromDate.toLocaleDateString([], { month: "short" });
  const toMonth = toDate.toLocaleDateString([], { month: "short" });
  const fromDay = fromDate.getDate();
  const toDay = toDate.getDate();
  if (
    fromDate.getFullYear() === toDate.getFullYear() &&
    fromDate.getMonth() === toDate.getMonth()
  ) {
    if (fromDay === toDay) {
      return `${fromMonth} ${fromDay}`;
    }
    return `${fromMonth} ${fromDay} – ${toDay}`;
  }
  return `${fromMonth} ${fromDay} – ${toMonth} ${toDay}`;
}
