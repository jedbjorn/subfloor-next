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
    if (key === 'working') return working
    if (!(key in slots)) throw Error('Missing landing template value ' + key)
    return slots[key]
  })
}
