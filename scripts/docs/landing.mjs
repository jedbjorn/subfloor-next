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
    if (key.startsWith('icon:') && icons[key.slice(5)]) return icons[key.slice(5)]
    if (key.startsWith('mark:') && slabs[key.slice(5)]) return flatMark(key.slice(5))
    if (!(key in slots)) throw Error('Missing landing template value ' + key)
    return slots[key]
  })
}
