import { describe, expect, it } from "vitest";
import {
  formatBytes,
  formatExactBytes,
  formatPercent,
  sanitizeByteCount,
} from "./bytes";

describe("bytes formatting service", () => {
  it("formats real Windows C: volume capacity across Windows Binary, IEC, and SI Decimal", () => {
    const cTotal = 255_250_657_280;
    const cFree = 57_020_395_520;

    expect(formatBytes(cTotal, "windows_binary")).toBe("237.72 GB");
    expect(formatBytes(cFree, "windows_binary")).toBe("53.10 GB");

    expect(formatBytes(cTotal, "iec_binary")).toBe("237.72 GiB");
    expect(formatBytes(cFree, "iec_binary")).toBe("53.10 GiB");

    expect(formatBytes(cTotal, "si_decimal")).toBe("255.25 GB");
    expect(formatBytes(cFree, "si_decimal")).toBe("57.02 GB");
  });

  it("handles zero, small byte counts, negative numbers, and NaN safely", () => {
    expect(formatBytes(0, "windows_binary")).toBe("0 B");
    expect(formatBytes(512, "iec_binary")).toBe("512 B");
    expect(formatBytes(-900, "si_decimal")).toBe("0 B");
    expect(formatBytes(Number.NaN, "windows_binary")).toBe("0 B");
    expect(sanitizeByteCount(1024.9)).toBe(1024);
  });

  it("formats exact byte strings and percentages consistently", () => {
    expect(formatExactBytes(255_250_657_280)).toBe("255,250,657,280 bytes");
    expect(formatPercent(77.6606, 1)).toBe("77.7%");
    expect(formatPercent(-5, 1)).toBe("0.0%");
    expect(formatPercent(145, 1)).toBe("100.0%");
  });
});
