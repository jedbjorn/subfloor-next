// Fill the home page template. Brand artwork is inlined so it follows the light and dark themes.
const icons = {
  theme: '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true"><circle cx="12" cy="12" r="8.5" stroke="currentColor" stroke-width="1.7" fill="none"/><path fill="currentColor" d="M12 3.5a8.5 8.5 0 0 0 0 17Z"/></svg>',
}

// The flat mark with one slab lit: used as the icon of each value block.
const slabs = {
  l3: 'M1 23.5L6 21L16 26L26 21L31 23.5L16 31Z',
  l2: 'M1 16L6 13.5L16 18.5L26 13.5L31 16L16 23.5Z',
  l1: 'M1 8.5L16 1L31 8.5L16 16Z',
}
export function flatMark(on) {
  const paths = Object.entries(slabs).map(([name, d]) => `<path class="${name}${name === on ? ' on' : ''}" d="${d}"/>`)
  return `<svg class="ico sf-mark" viewBox="0 0 32 32" aria-hidden="true">${paths.join('')}</svg>`
}

// The app's status glyphs: a 24 px grid and a 2 px round stroke. The shape says the state, the tone
// how settled it is: a grey check is done, a blue return went back to the developer.
const glyphs = {
  check: '<path d="M5 12.5l4.5 4.5L19 7"/>',
  return: '<path d="M20 5v6a4 4 0 0 1-4 4H5"/><path d="M9 11l-4 4 4 4"/>',
  clipboard: '<path d="M9 5H7a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2"/><rect x="9" y="3" width="6" height="4" rx="1"/><path d="M9 12h6M9 16h3.5"/>',
  chevron: '<path d="M6.5 9.5l5.5 5.5 5.5-5.5"/>',
  records: '<ellipse cx="12" cy="6.2" rx="7" ry="2.7"/><path d="M5 6.2v11.6c0 1.5 3.1 2.7 7 2.7s7-1.2 7-2.7V6.2M5 12c0 1.5 3.1 2.7 7 2.7s7-1.2 7-2.7"/>',
  // waiting: two bearings and the sand between. On a decision, one kept for later
  hourglass: '<path d="M7 3.5h10M7 20.5h10"/><path d="M8 3.5V7l8 10v3.5M16 3.5V7L8 17v3.5"/>',
  // the role that answered a turn
  layers: '<path d="M12 3.5l8.5 4.2-8.5 4.2-8.5-4.2z"/><path d="M3.5 12l8.5 4.2 8.5-4.2"/><path d="M3.5 16.3l8.5 4.2 8.5-4.2"/>',
}
// The app's solid sign for a thing that waits on a person: an amber triangle with its mark cut out.
const signs = {
  you: '<path class="shape" d="M10.53 2.15A1.7 1.7 0 0 1 13.47 2.15L23.33 19.25A1.7 1.7 0 0 1 21.86 21.8L2.14 21.8A1.7 1.7 0 0 1 0.67 19.25Z"/><path class="cut" d="M12 8.3v5" stroke-width="2.5"/><path class="cut" d="M12 17.5h.01" stroke-width="3"/>',
}
// The working indicator: the mark, with the light climbing from the lit slab to the floor.
const working = `<svg class="sf-mark sf-working" viewBox="0 0 32 32" aria-hidden="true">${['l3', 'l2', 'l1'].map(name => `<path class="${name}" d="${slabs[name]}"/>`).join('')}</svg>`
export function glyph(name, tone = 'settled') {
  if (!glyphs[name]) throw Error('Missing status glyph ' + name)
  return `<svg class="st st--${tone}" viewBox="0 0 24 24" aria-hidden="true">${glyphs[name]}</svg>`
}

// The compact lockup (mark, Subfloor, NEXT) as inline SVG without its fixed size.
export function lockup(read) {
  return read('scripts/docs/brand/lockup.svg').toString().trim()
    .replace(/ width="[\d.]+" height="[\d.]+"/, '')
    .replace(' role="img" aria-label="Subfloor Next"', ' class="lockup" aria-hidden="true"')
}

export function landing({ version, base, read }) {
  const repo = 'https://github.com/jedbjorn/subfloor-next'
  const file = `subfloor-next-${version}-linux-x86_64.tar.gz`
  const slots = { version, repo, base, archive: `${repo}/releases/download/v${version}/${file}`, lockup: lockup(read) }
  return read('scripts/docs/index.html').toString().replace(/\{\{([a-z0-9:]+)\}\}/g, (_, key) => {
    const [kind, name, tone] = key.split(':')
    if (kind === 'icon' && icons[name]) return icons[name]
    if (kind === 'mark' && slabs[name]) return flatMark(name)
    if (kind === 'st') return glyph(name, tone)
    if (kind === 'sign' && signs[name]) return `<svg class="sig" viewBox="0 0 24 24" aria-hidden="true">${signs[name]}</svg>`
    if (key === 'working') return working
    if (!(key in slots)) throw Error('Missing landing template value ' + key)
    return slots[key]
  })
}
