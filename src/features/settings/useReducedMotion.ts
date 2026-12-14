import { useEffect, useState } from "react";
import type { MotionPreference } from "../../types/settings";

export function useEffectiveReducedMotion(
  motionPreference: MotionPreference,
): boolean {
  const [osReduced, setOsReduced] = useState<boolean>(() => {
    if (
      typeof window === "undefined" ||
      typeof window.matchMedia !== "function"
    ) {
      return false;
    }
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  });

  useEffect(() => {
    if (
      typeof window === "undefined" ||
      typeof window.matchMedia !== "function"
    ) {
      return;
    }

    const mediaQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
    setOsReduced(mediaQuery.matches);

    const handleChange = (event: MediaQueryListEvent) => {
      setOsReduced(event.matches);
    };

    mediaQuery.addEventListener("change", handleChange);
    return () => mediaQuery.removeEventListener("change", handleChange);
  }, []);

  if (motionPreference === "reduced") {
    return true;
  }
  if (motionPreference === "full") {
    return false;
  }
  return osReduced;
}
