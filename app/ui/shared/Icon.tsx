import type { ReactNode } from 'react';

// Thin-stroke glyphs on a 16px grid; colour comes from the parent.
const GLYPHS = {
  folder: <path d="M2.5 5.5h3.4l1.5 1.7h6.1v5.3h-11z"/>,
  search: <><circle cx="7" cy="7" r="4.2"/><path d="M10.2 10.2l3.3 3.3"/></>,
  star: <path d="M8 2.6l1.6 3.4 3.7.5-2.7 2.6.7 3.7-3.3-1.8-3.3 1.8.7-3.7-2.7-2.6 3.7-.5z"/>,
  check: <path d="M3.5 8.6l3 3 6-7.2"/>,
  ring: <circle cx="8" cy="8" r="4.6"/>,
  cross: <><path d="M4.8 4.8l6.4 6.4"/><path d="M11.2 4.8l-6.4 6.4"/></>,
  pulls: <><circle cx="4.5" cy="3.75" r="1.9"/><circle cx="4.5" cy="12.25" r="1.9"/><circle cx="11.5" cy="8" r="1.9"/><path d="M4.5 5.65v4.7"/><path d="M9.6 8H6.9"/><path d="M8.4 6.5L6.9 8l1.5 1.5"/></>,
  remote: <><circle cx="4.5" cy="4" r="1.7"/><circle cx="4.5" cy="12" r="1.7"/><circle cx="11.5" cy="4" r="1.7"/><path d="M4.5 5.7v4.6"/><path d="M11.5 5.7c0 2.9-2.6 3.9-7 4.1"/></>,
  jira: <><circle cx="8" cy="8" r="2.2"/><path d="M8 1.8v2.4"/><path d="M8 11.8v2.4"/><path d="M1.8 8h2.4"/><path d="M11.8 8h2.4"/></>,
  trello: <><rect x="2.5" y="3" width="11" height="10" rx="1.5"/><path d="M6.2 3v10"/><path d="M9.8 3v10"/></>,
  commit: <><circle cx="8" cy="8" r="2.4"/><path d="M1.8 8h3.8"/><path d="M10.4 8h3.8"/></>,
  up: <path d="M4 10l4-4 4 4"/>,
  down: <path d="M4 6l4 4 4-4"/>,
  right: <path d="M6 4l4 4-4 4"/>,
  back: <path d="M10 3L5 8l5 5"/>,
  plus: <><path d="M8 3v10"/><path d="M3 8h10"/></>,
  minus: <path d="M3 8h10"/>,
  branch: <><circle cx="4.5" cy="3.75" r="1.7"/><circle cx="4.5" cy="12.25" r="1.7"/><circle cx="11.5" cy="3.75" r="1.7"/><path d="M4.5 5.45v5.1"/><path d="M11.5 5.45c0 3.1-2.9 3.9-7 4.55"/></>,
  cloud: <path d="M4.8 12.3h6.4a2.4 2.4 0 0 0 .35-4.77 3.6 3.6 0 0 0-7-1.2 2.6 2.6 0 0 0 .25 5.97z"/>,
  tag: <><path d="M8.5 2.5h5v5l-6 6-5-5 6-6z"/><circle cx="11" cy="5" r="1.2"/></>,
  stash: <><path d="M2.5 6h11v7h-11z"/><path d="M2.5 6l1.2-2.5h8.6L13.5 6"/><path d="M6.3 9h3.4"/></>,
  unstash: <><path d="M2.5 8.5v5h11v-5"/><path d="M8 10.5v-8"/><path d="M5 5.5l3-3 3 3"/></>,
  worktree: <><circle cx="8" cy="3.6" r="1.8"/><circle cx="4" cy="12.4" r="1.8"/><circle cx="12" cy="12.4" r="1.8"/><path d="M8 5.4v2.2"/><path d="M4 10.6V9.6c0-1.1 1.8-1.9 4-2"/><path d="M12 10.6V9.6c0-1.1-1.8-1.9-4-2"/></>,
  submodule: <><path d="M8 2.6l5 2.7v5.4l-5 2.7-5-2.7V5.3z"/><path d="M3 5.3l5 2.7 5-2.7"/><path d="M8 8v5.4"/></>,
  eye: <><path d="M1.5 8s2.3-3.5 6.5-3.5S14.5 8 14.5 8s-2.3 3.5-6.5 3.5S1.5 8 1.5 8z"/><circle cx="8" cy="8" r="1.8"/></>,
  eyeOff: <><path d="M1.5 8s2.3-3.5 6.5-3.5S14.5 8 14.5 8s-2.3 3.5-6.5 3.5S1.5 8 1.5 8z"/><path d="M3 13L13 3"/></>,
  bell: <><path d="M3 11.5c1-.9 1.4-2 1.4-4.3a3.6 3.6 0 0 1 7.2 0c0 2.3.4 3.4 1.4 4.3z"/><path d="M6.7 13.6a1.5 1.5 0 0 0 2.6 0"/></>,
  more: <g strokeWidth="2.2"><path d="M4 8h.01"/><path d="M8 8h.01"/><path d="M12 8h.01"/></g>,
  fetch: <><path d="M13 8a5 5 0 1 1-1.5-3.6"/><path d="M12.8 3v2.6h-2.6"/></>,
  pull: <><path d="M8 2.5v8"/><path d="M4.5 7L8 10.5 11.5 7"/><path d="M2.5 13.5h11"/></>,
  push: <><path d="M8 10.5v-8"/><path d="M4.5 6L8 2.5 11.5 6"/><path d="M2.5 13.5h11"/></>,
  terminal: <><path d="M3 4.5l4 3.5-4 3.5"/><path d="M9 12h4"/></>,
  focus: <><circle cx="8" cy="8" r="3.4"/><path d="M8 1.6v2"/><path d="M8 12.4v2"/><path d="M1.6 8h2"/><path d="M12.4 8h2"/></>,
  sliders: <><path d="M2.5 4.5h11"/><circle cx="6" cy="4.5" r="1.7"/><path d="M2.5 8h11"/><circle cx="11" cy="8" r="1.7"/><path d="M2.5 11.5h11"/><circle cx="7.5" cy="11.5" r="1.7"/></>,
  pencil: <><path d="M11.3 2.7a1.7 1.7 0 0 1 2.4 2.4L6 12.8l-3.2.9.9-3.2 7.6-7.8z"/><path d="M9.6 4.4l2.4 2.4"/></>,
  wrench: <path d="M13.7 4.3a3.8 3.8 0 0 1-5.1 4.9l-4.5 4.5a1.4 1.4 0 0 1-2-2l4.5-4.5a3.8 3.8 0 0 1 4.9-5.1L9.2 4.4l2.4 2.4 2.1-2.5z"/>,
  sparkle: <><path d="M7 2.5 8.2 5.8 11.5 7 8.2 8.2 7 11.5 5.8 8.2 2.5 7l3.3-1.2z"/><path d="M12.5 10.5l.5 1.5 1.5.5-1.5.5-.5 1.5-.5-1.5-1.5-.5 1.5-.5z"/></>,
  plug: <><path d="M5.5 2v3.5"/><path d="M10.5 2v3.5"/><path d="M4 5.5h8v2.8a4 4 0 0 1-8 0V5.5z"/><path d="M8 12.3V14"/></>,
  person: <><circle cx="8" cy="5.2" r="2.6"/><path d="M2.8 13.5c.5-2.8 2.6-4.2 5.2-4.2s4.7 1.4 5.2 4.2"/></>,
  bug: <><path d="M5 7a3 3 0 0 1 6 0v3.2a3 3 0 0 1-6 0z"/><path d="M6 4.6L4.8 2.8"/><path d="M10 4.6l1.2-1.8"/><path d="M5 8.6H2.2"/><path d="M13.8 8.6H11"/><path d="M5.3 11.4l-2.2 1.7"/><path d="M10.7 11.4l2.2 1.7"/><path d="M8 7v6"/></>,
  info: <><circle cx="8" cy="8" r="5.6"/><path d="M8 7.4v3.6"/><path d="M8 5h.01"/></>,
  idea: <><path d="M5.8 10.6a4.2 4.2 0 1 1 4.4 0v1.2H5.8z"/><path d="M6.6 14h2.8"/></>,
  globe: <><circle cx="8" cy="8" r="5.6"/><path d="M2.4 8h11.2"/><path d="M8 2.4c2 1.6 2.6 3.6 2.6 5.6S10 12 8 13.6C6 12 5.4 10 5.4 8S6 4 8 2.4z"/></>,
  code: <><path d="M5.2 4.5L1.8 8l3.4 3.5"/><path d="M10.8 4.5L14.2 8l-3.4 3.5"/><path d="M9.2 3.2L6.8 12.8"/></>,
  home: <><path d="M2.5 7.5L8 3l5.5 4.5"/><path d="M4 6.8v6.2h8V6.8"/></>,
  trash: <><path d="M3 4.5h10"/><path d="M6.3 4.3V2.8h3.4v1.5"/><path d="M4.3 4.5l.6 8.7h6.2l.6-8.7"/></>,
  diff: <><path d="M5 2.5v11"/><path d="M2.8 5L5 2.5 7.2 5"/><path d="M11 13.5v-11"/><path d="M8.8 11l2.2 2.5 2.2-2.5"/></>,
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof GLYPHS;

export function Icon({ name }: { name: IconName }) {
  return <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{GLYPHS[name]}</svg>;
}
