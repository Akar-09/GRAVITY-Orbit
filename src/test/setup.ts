import "@testing-library/jest-dom/vitest";

// Polyfill ResizeObserver for ECharts SVG instances in jsdom
if (typeof globalThis.ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class ResizeObserver {
    public observe(): void {}
    public unobserve(): void {}
    public disconnect(): void {}
  };
}

// Provide lightweight 2D canvas text-measurement stub for ZRender/ECharts inside jsdom
if (typeof HTMLCanvasElement !== "undefined") {
  HTMLCanvasElement.prototype.getContext = ((contextId: string) => {
    if (contextId === "2d") {
      return {
        font: "",
        measureText: (text: string) => ({ width: text.length * 7 }),
      } as unknown as CanvasRenderingContext2D;
    }
    return null;
  }) as typeof HTMLCanvasElement.prototype.getContext;
}
