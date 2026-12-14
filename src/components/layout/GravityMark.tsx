export interface GravityMarkProps {
  readonly className?: string;
}

/**
 * Geometric orbital emblem for GRAVITY Orbit: tilted ring with core planet and satellite node.
 */
export function GravityMark({ className = "h-5 w-5" }: GravityMarkProps) {
  return (
    <svg
      viewBox="0 0 28 28"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      aria-hidden="true"
      className={className}
    >
      <circle
        cx="14"
        cy="14"
        r="9.25"
        stroke="#8C82D8"
        strokeOpacity="0.45"
        strokeWidth="1.35"
      />
      <ellipse
        cx="14"
        cy="14"
        rx="11.5"
        ry="5.2"
        transform="rotate(-24 14 14)"
        stroke="#B5A8FF"
        strokeWidth="1.65"
      />
      <circle cx="14" cy="14" r="3.4" fill="#B5A8FF" />
      <circle cx="21.4" cy="8.7" r="1.75" fill="#F2F1FF" />
    </svg>
  );
}
