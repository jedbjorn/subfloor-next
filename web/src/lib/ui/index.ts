// The shared component library. Screens import from here.

// ---- status language (begin) ----------------------------------------------
export { default as Status } from './status/Status.svelte'
export { default as StatusIcon } from './status/StatusIcon.svelte'
export { default as Sign } from './status/Sign.svelte'
export { default as SlideOut } from './status/SlideOut.svelte'
export { default as HeaderCount } from './status/HeaderCount.svelte'
export { states, mostSerious, LABEL_LIMIT } from './status/states'
export type { StatusState, StatusLevel, StatusTone, StatusDefinition } from './status/states'
export { glyphs, shapes } from './status/icons'
export type { Glyph, Shape } from './status/icons'
export { correction, playCorrection } from './status/correction'
// ---- status language (end) ------------------------------------------------
