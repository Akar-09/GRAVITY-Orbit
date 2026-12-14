export type PageId =
  | "overview"
  | "explorer"
  | "cleanup"
  | "changes"
  | "detective"
  | "history"
  | "settings";

export interface NavItemConfig {
  readonly id: PageId;
  readonly label: string;
  readonly shortHint: string;
  readonly shortcutLabel: string;
  readonly phaseBadge?: string;
}
