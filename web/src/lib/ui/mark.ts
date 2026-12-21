// The flat mark: three bands on a 32 unit square, the lowest lit in sunset.
// Used from 16 to 47 px. From 48 px up the mark is drawn as glass (mark3d.ts).
export const bands = {
  floor: 'M1 8.5L16 1L31 8.5L16 16Z',
  subfloor: 'M1 16L6 13.5L16 18.5L26 13.5L31 16L16 23.5Z',
  lit: 'M1 23.5L6 21L16 26L26 21L31 23.5L16 31Z',
} as const

// One clock for every working mark on the page, so a list of them breathes together.
// 7.2 s holds whole turns of both loops (2.4 s in a list, 1.8 s on the thinking line).
export const clockSpan = 7.2
export function clockOffset(nowMs: number) {
  return (-((nowMs / 1000) % clockSpan)).toFixed(3) + 's'
}
