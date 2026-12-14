import type { UnitSystem } from "../../types/settings";

const WINDOWS_BINARY_UNITS = ["B", "KB", "MB", "GB", "TB", "PB"] as const;
const IEC_BINARY_UNITS = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] as const;
const SI_DECIMAL_UNITS = ["B", "kB", "MB", "GB", "TB", "PB"] as const;

export function sanitizeByteCount(bytes: number): number {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return 0;
  }
  return Math.trunc(bytes);
}

export function getUnitBase(unitSystem: UnitSystem): 1000 | 1024 {
  return unitSystem === "si_decimal" ? 1000 : 1024;
}

export function getUnitsForSystem(unitSystem: UnitSystem): readonly string[] {
  switch (unitSystem) {
    case "windows_binary":
      return WINDOWS_BINARY_UNITS;
    case "iec_binary":
      return IEC_BINARY_UNITS;
    case "si_decimal":
      return SI_DECIMAL_UNITS;
  }
}

export function formatBytes(
  rawBytes: number,
  unitSystem: UnitSystem,
  fractionDigits = 2,
): string {
  const bytes = sanitizeByteCount(rawBytes);
  if (bytes === 0) {
    return "0 B";
  }

  const base = getUnitBase(unitSystem);
  const units = getUnitsForSystem(unitSystem);

  if (bytes < base) {
    return `${bytes} B`;
  }

  const maxIndex = units.length - 1;
  const rawIndex = Math.floor(Math.log(bytes) / Math.log(base));
  const unitIndex = Math.min(Math.max(rawIndex, 0), maxIndex);
  const unit = units[unitIndex] ?? "B";

  if (unitIndex === 0) {
    return `${bytes} ${unit}`;
  }

  const scaled = bytes / Math.pow(base, unitIndex);
  const digits = Math.max(0, Math.min(fractionDigits, 3));
  return `${scaled.toFixed(digits)} ${unit}`;
}

export function splitBytesParts(
  rawBytes: number,
  unitSystem: UnitSystem,
): { readonly value: string; readonly unit: string } {
  const bytes = sanitizeByteCount(rawBytes);
  if (bytes === 0) {
    return { value: "0", unit: "B" };
  }
  const base = getUnitBase(unitSystem);
  const units = getUnitsForSystem(unitSystem);
  if (bytes < base) {
    return { value: `${bytes}`, unit: "B" };
  }
  const maxIndex = units.length - 1;
  const rawIndex = Math.floor(Math.log(bytes) / Math.log(base));
  const unitIndex = Math.min(Math.max(rawIndex, 0), maxIndex);
  const unit = units[unitIndex] ?? "B";
  if (unitIndex === 0) {
    return { value: `${bytes}`, unit };
  }
  const scaled = bytes / Math.pow(base, unitIndex);
  if (scaled >= 10 || Math.abs(scaled - Math.round(scaled)) < 0.05) {
    return { value: `${Math.round(scaled)}`, unit };
  }
  return { value: scaled.toFixed(1), unit };
}

export function formatBytesCompact(
  rawBytes: number,
  unitSystem: UnitSystem,
): string {
  const { value, unit } = splitBytesParts(rawBytes, unitSystem);
  return `${value} ${unit}`;
}

export function formatSignedBytesCompact(
  deltaBytes: number,
  unitSystem: UnitSystem,
): string {
  if (!Number.isFinite(deltaBytes) || Math.trunc(deltaBytes) === 0) {
    return "0 B";
  }
  const truncated = Math.trunc(deltaBytes);
  const sign = truncated > 0 ? "+" : "−";
  return `${sign}${formatBytesCompact(Math.abs(truncated), unitSystem)}`;
}

export function formatExactBytes(rawBytes: number): string {
  const bytes = sanitizeByteCount(rawBytes);
  return `${bytes.toLocaleString("en-US")} bytes`;
}

export function formatSignedBytes(
  deltaBytes: number,
  unitSystem: UnitSystem,
  fractionDigits = 2,
): string {
  if (!Number.isFinite(deltaBytes) || Math.trunc(deltaBytes) === 0) {
    return "0 B";
  }
  const truncated = Math.trunc(deltaBytes);
  const sign = truncated > 0 ? "+" : "-";
  return `${sign}${formatBytes(Math.abs(truncated), unitSystem, fractionDigits)}`;
}

export function formatSignedExactBytes(deltaBytes: number): string {
  if (!Number.isFinite(deltaBytes) || Math.trunc(deltaBytes) === 0) {
    return "0 bytes";
  }
  const truncated = Math.trunc(deltaBytes);
  const sign = truncated > 0 ? "+" : "-";
  return `${sign}${Math.abs(truncated).toLocaleString("en-US")} bytes`;
}

export function formatPercent(percent: number, digits = 1): string {
  if (!Number.isFinite(percent) || percent <= 0) {
    return `${(0).toFixed(digits)}%`;
  }
  const clamped = Math.min(100, Math.max(0, percent));
  return `${clamped.toFixed(digits)}%`;
}

export function unitSystemShortBadge(unitSystem: UnitSystem): string {
  switch (unitSystem) {
    case "windows_binary":
      return "1024 · GB (Windows)";
    case "iec_binary":
      return "1024 · GiB (IEC)";
    case "si_decimal":
      return "1000 · GB (Decimal)";
  }
}

export function unitSystemDescription(unitSystem: UnitSystem): string {
  switch (unitSystem) {
    case "windows_binary":
      return "Base-1024 binary capacities labeled GB / TB to match Windows File Explorer numbers 1:1.";
    case "iec_binary":
      return "Base-1024 binary capacities with explicit IEC GiB / TiB technical labels.";
    case "si_decimal":
      return "Base-1000 decimal capacities labeled GB / TB matching drive manufacturer specs.";
  }
}
