// The status icons: one 24 px grid, a 2 px round stroke, round joins, live
// area 3 to 21, the same construction as Lucide. A glyph is an open line
// drawing; a sign is a solid shape with its mark cut out.

/** Stroke-only glyphs, drawn in currentColor. */
export const glyphs = {
  // done, verified, passed
  check: '<path d="M5 12.5l4.5 4.5L19 7"/>',
  // waiting, queued: two bearings and the sand between
  hourglass: '<path d="M7 3.5h10M7 20.5h10"/><path d="M8 3.5V7l8 10v3.5M16 3.5V7L8 17v3.5"/>',
  // in review
  clipboard: '<path d="M9 5H7a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2"/><rect x="9" y="3" width="6" height="4" rx="1"/><path d="M9 12h6M9 16h3.5"/>',
  // sent back by a reviewer
  return: '<path d="M20 5v6a4 4 0 0 1-4 4H5"/><path d="M9 11l-4 4 4 4"/>',
  // a check failed; in grey, work that was stopped on purpose
  x: '<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>',
  // vault
  lock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/>',
  unlock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 7.6-1.8"/>',
  // tailnet: two halves of a link, joined
  link: '<path d="M10 7H8a5 5 0 0 0 0 10h2M14 7h2a5 5 0 0 1 0 10h-2M8.5 12h7"/>',
  // offline: the same link, parted and struck
  'link-off': '<path d="M9 7H8a5 5 0 0 0-1.5 9.8M15 17h1a5 5 0 0 0 1.5-9.8"/><path d="M5 20L19 4"/>',
  // a warning with no glyph of its own: a six-arm asterisk. Something is off, work goes on
  asterisk: '<path d="M12 4.5v15M5.5 8.25l13 7.5M18.5 8.25l-13 7.5"/>',
} as const
export type Glyph = keyof typeof glyphs | 'working'

/** The flat mark on its 32 grid, as three bands: the working indicator. */
export const mark = {
  l3: 'M1 23.5L6 21L16 26L26 21L31 23.5L16 31Z',
  l2: 'M1 16L6 13.5L16 18.5L26 13.5L31 16L16 23.5Z',
  l1: 'M1 8.5L16 1L31 8.5L16 16Z',
}

/** Solid sign shapes. The shape is the kind of thing: a triangle is waiting
 *  on you, a stop sign is blocked. The disc is not a status; it stays
 *  available as a shape for the header count. */
export const shapes = {
  // a disc, 21 across
  circle: 'M12 1.5a10.5 10.5 0 1 1 0 21a10.5 10.5 0 1 1 0-21Z',
  // a triangle, 23.1 wide against the stop sign's 21 so the two weigh the same.
  // Its size is in the drawing: it is never scaled up in CSS. Waiting on you
  triangle: 'M10.53 2.15A1.7 1.7 0 0 1 13.47 2.15L23.33 19.25A1.7 1.7 0 0 1 21.86 21.8L2.14 21.8A1.7 1.7 0 0 1 0.67 19.25Z',
  // the road sign, an octagon flat on top, 21 across: blocked
  stop: 'M7.59 1.71A0.7 0.7 0 0 1 8.09 1.5L15.91 1.5A0.7 0.7 0 0 1 16.41 1.71L22.29 7.59A0.7 0.7 0 0 1 22.5 8.09L22.5 15.91A0.7 0.7 0 0 1 22.29 16.41L16.41 22.29A0.7 0.7 0 0 1 15.91 22.5L8.09 22.5A0.7 0.7 0 0 1 7.59 22.29L1.71 16.41A0.7 0.7 0 0 1 1.5 15.91L1.5 8.09A0.7 0.7 0 0 1 1.71 7.59Z',
} as const
export type Shape = keyof typeof shapes

/** The mark cut out of each sign, drawn in the sign's "on" colour. */
export const cuts: Record<Shape, string> = {
  circle: '<path d="M12 6.6v6.2"/><path d="M12 17.1h.01" stroke-width="2.9"/>',
  triangle: '<path d="M12 8.3v5" stroke-width="2.5"/><path d="M12 17.5h.01" stroke-width="3"/>',
  stop: '<path d="M6.4 12h7.2M10.6 8.3l3.7 3.7-3.7 3.7M17.7 7.8v8.4"/>',
}
