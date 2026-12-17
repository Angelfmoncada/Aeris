import type { ReactNode } from "react";

/** Aeris line icons, drawn on a 20×20 grid with round 1.6 strokes. */
const PATHS = {
  send: (
    <>
      <path d="M10 15.5V4.5" />
      <path d="M5.5 9 10 4.5 14.5 9" />
    </>
  ),
  mic: (
    <>
      <rect x="7.25" y="2.75" width="5.5" height="9" rx="2.75" />
      <path d="M4.75 9.5a5.25 5.25 0 0 0 10.5 0" />
      <path d="M10 14.75v2.5" />
    </>
  ),
  stop: <rect x="5.25" y="5.25" width="9.5" height="9.5" rx="1.5" />,
  pause: (
    <>
      <path d="M7.25 5v10" />
      <path d="M12.75 5v10" />
    </>
  ),
  play: <path d="M6.75 4.75v10.5l8.25-5.25-8.25-5.25Z" />,
  minimize: <path d="M5 10h10" />,
  maximize: <rect x="5" y="5" width="10" height="10" rx="1" />,
  restore: (
    <>
      <rect x="4.5" y="7" width="8.5" height="8.5" rx="1" />
      <path d="M7 4.5h7.5a1 1 0 0 1 1 1V13" />
    </>
  ),
  close: (
    <>
      <path d="m5.5 5.5 9 9" />
      <path d="m14.5 5.5-9 9" />
    </>
  ),
  conversation: (
    <>
      <path d="M4 5.75A2.25 2.25 0 0 1 6.25 3.5h7.5A2.25 2.25 0 0 1 16 5.75v5a2.25 2.25 0 0 1-2.25 2.25H9.5L6 16v-3h0A2.25 2.25 0 0 1 4 10.75v-5Z" />
    </>
  ),
  tasks: (
    <>
      <path d="m4 6 1.25 1.25L7.75 4.75" />
      <path d="M10.25 6H16" />
      <path d="m4 13 1.25 1.25 2.5-2.5" />
      <path d="M10.25 13H16" />
    </>
  ),
  history: (
    <>
      <circle cx="10" cy="10" r="6.75" />
      <path d="M10 6.25V10l2.5 1.75" />
    </>
  ),
  settings: (
    <>
      <path d="M4 6h6" />
      <path d="M14 6h2" />
      <circle cx="12" cy="6" r="1.75" />
      <path d="M4 14h2" />
      <path d="M10 14h6" />
      <circle cx="8" cy="14" r="1.75" />
    </>
  ),
  chevronDown: <path d="m6 8 4 4 4-4" />,
  chevronRight: <path d="m8 6 4 4-4 4" />,
  check: <path d="m5 10.5 3.25 3.25L15 7" />,
  alert: (
    <>
      <path d="M10 3.75 17 16H3l7-12.25Z" />
      <path d="M10 8.5v3" />
      <path d="M10 13.75v.25" />
    </>
  ),
  info: (
    <>
      <circle cx="10" cy="10" r="6.75" />
      <path d="M10 9v4.5" />
      <path d="M10 6.5v.25" />
    </>
  ),
  screen: (
    <>
      <rect x="3" y="4" width="14" height="9.5" rx="1.5" />
      <path d="M7.5 16.5h5" />
      <path d="M10 13.5v3" />
    </>
  ),
  eye: (
    <>
      <path d="M2.75 10S5.5 4.75 10 4.75 17.25 10 17.25 10 14.5 15.25 10 15.25 2.75 10 2.75 10Z" />
      <circle cx="10" cy="10" r="2.25" />
    </>
  ),
  cursor: <path d="m5 3.75 10 5.5-4.25 1.25-1.5 4.5L5 3.75Z" />,
  shield: (
    <>
      <path d="M10 3 15.5 5v4.5c0 3.5-2.4 6-5.5 7.5-3.1-1.5-5.5-4-5.5-7.5V5L10 3Z" />
    </>
  ),
  open: (
    <>
      <path d="M11.5 4.5h4v4" />
      <path d="m15.5 4.5-6 6" />
      <path d="M14 11.5v3a1 1 0 0 1-1 1H5.5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h3" />
    </>
  ),
  plus: (
    <>
      <path d="M10 4.5v11" />
      <path d="M4.5 10h11" />
    </>
  ),
  trash: (
    <>
      <path d="M4.5 6h11" />
      <path d="M8 6V4.5h4V6" />
      <path d="M6 6l.75 9.5h6.5L14 6" />
    </>
  ),
  refresh: (
    <>
      <path d="M15.5 8.5A5.75 5.75 0 0 0 5 6.5" />
      <path d="M5 3.5v3h3" />
      <path d="M4.5 11.5A5.75 5.75 0 0 0 15 13.5" />
      <path d="M15 16.5v-3h-3" />
    </>
  ),
  float: (
    <>
      <rect x="3" y="11" width="14" height="5.5" rx="2.75" />
      <path d="M6.5 6.5h7" />
      <path d="M8 3.5h4" />
    </>
  ),
  power: (
    <>
      <path d="M10 3.5V10" />
      <path d="M6.25 5.75a6 6 0 1 0 7.5 0" />
    </>
  ),
  keyboard: (
    <>
      <rect x="2.75" y="5" width="14.5" height="10" rx="1.5" />
      <path d="M6 8.25h.25M9 8.25h.25M12 8.25h.25M14.5 8.25h.25M6.5 11.75h7" />
    </>
  ),
} as const satisfies Record<string, ReactNode>;

export type IconName = keyof typeof PATHS;

interface IconProps {
  name: IconName;
  size?: number;
  className?: string;
}

/** Decorative by default: the control that contains it carries the accessible name. */
export function Icon({ name, size = 18, className }: IconProps) {
  return (
    <svg
      className={className ? `ae-icon ${className}` : "ae-icon"}
      width={size}
      height={size}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {PATHS[name]}
    </svg>
  );
}
