import type { AgentState } from "../bridge/types";

interface OrbProps {
  state: AgentState;
  size?: "sm" | "md" | "lg";
}

/**
 * The Aeris presence: a small sphere of air whose motion encodes what the agent is doing.
 * Decorative — the state is always written next to it as text.
 */
export function Orb({ state, size = "md" }: OrbProps) {
  return (
    <span className={`ae-orb ae-orb--${size}`} data-state={state} aria-hidden="true">
      <span className="ae-orb__ripple" />
      <span className="ae-orb__ripple ae-orb__ripple--late" />
      <span className="ae-orb__halo" />
      <span className="ae-orb__core" />
      <svg className="ae-orb__wave" viewBox="0 0 40 40" fill="none">
        <path d="M10 22c3.5-2.6 7 2.6 10.5 0s6.5-2.3 9.5-.3" />
      </svg>
    </span>
  );
}

/** The Aeris mark (chevron with the air stroke), tinted with the brand gradient. */
export function Glyph({ size = 22, title }: { size?: number; title?: string }) {
  return (
    <svg
      className="ae-glyph"
      width={size}
      height={size}
      viewBox="0 0 64 64"
      fill="none"
      role={title ? "img" : undefined}
      aria-hidden={title ? undefined : true}
      aria-label={title}
    >
      <defs>
        <linearGradient id="ae-glyph-stroke" x1="0" y1="1" x2="1" y2="0">
          <stop offset="0" stopColor="#5BE3CC" />
          <stop offset="1" stopColor="#93B9FF" />
        </linearGradient>
      </defs>
      <path
        d="M14 52 L32 12 L50 52"
        stroke="url(#ae-glyph-stroke)"
        strokeWidth="7"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M18 40 C 25 35, 32 45, 39 40 S 49 36, 53 39"
        stroke="currentColor"
        strokeWidth="5"
        strokeLinecap="round"
      />
    </svg>
  );
}
