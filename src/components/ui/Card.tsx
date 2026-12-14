import type { HTMLAttributes, ReactNode } from "react";

export interface CardProps extends HTMLAttributes<HTMLElement> {
  readonly children: ReactNode;
  readonly as?: "section" | "div" | "article";
  readonly noPadding?: boolean;
}

export function Card({
  children,
  as: Tag = "section",
  noPadding = false,
  className = "",
  ...rest
}: CardProps) {
  return (
    <Tag
      className={`@container rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] ${
        noPadding ? "" : "p-[var(--card-padding,16px)]"
      } ${className}`}
      {...rest}
    >
      {children}
    </Tag>
  );
}
