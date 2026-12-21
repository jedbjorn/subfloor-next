import { stackArt } from './stack.mjs'

const icons = {
  out: '<path d="M5 19 19 5M6 5h13v13"/>',
  arrow: '<path d="M4 12h16M13 5l7 7-7 7"/>',
  down: '<path d="M12 3v17m-7-7 7 7 7-7"/>',
  chevron: '<path d="m9 6 6 6-6 6"/>',
  download: '<path d="M12 3v12m-5-5 5 5 5-5M4 15v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4"/>',
  menu: '<path d="M3 6h18M3 12h18M3 18h18"/>',
  github: '<path stroke="none" fill="currentColor" d="M12 .7a11.5 11.5 0 0 0-3.63 22.42c.58.1.79-.25.79-.56v-2.2c-3.21.7-3.89-1.36-3.89-1.36-.52-1.34-1.28-1.69-1.28-1.69-1.05-.72.08-.71.08-.71 1.15.08 1.76 1.18 1.76 1.18 1.03 1.76 2.69 1.25 3.35.96.1-.74.4-1.25.73-1.54-2.56-.3-5.25-1.28-5.25-5.7 0-1.27.45-2.3 1.19-3.12-.12-.29-.52-1.47.11-3.07 0 0 .97-.31 3.17 1.19a10.9 10.9 0 0 1 5.78 0c2.2-1.5 3.17-1.19 3.17-1.19.64 1.6.24 2.78.12 3.07.74.82 1.18 1.85 1.18 3.12 0 4.43-2.7 5.4-5.26 5.69.42.36.78 1.06.78 2.14v3.23c0 .31.21.67.8.56A11.5 11.5 0 0 0 12 .7Z"/>',
  chat: '<path d="M9 16H6l-3.5 3V6.5a3 3 0 0 1 3-3H15a3 3 0 0 1 3 3V8"/><path d="M14 11h5a2 2 0 0 1 2 2v8l-3-2h-4a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2Z"/>',
  bolt: '<path d="M14 2 3 14h7l-1 8 12-13h-8z"/>',
  layers: '<path d="m2 7 10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5"/>',
  sliders: '<path d="M3 6h5m5 0h8M3 18h9m5 0h4"/><circle cx="10.5" cy="6" r="2.5"/><circle cx="14.5" cy="18" r="2.5"/>',
  check: '<circle cx="12" cy="12" r="9.5"/><path d="m7.5 12 3 3 6-6"/>',
  cross: '<circle cx="12" cy="12" r="9.5"/><path d="m9 9 6 6m0-6-6 6"/>',
  screen: '<rect x="2" y="3" width="20" height="14" rx="2"/><path d="M12 17v4m-5 0h10"/>',
  browser: '<rect x="2" y="3" width="20" height="18" rx="2"/><path d="M2 8h20M6 5.5h.2M9 5.5h.2"/>',
  copy: '<rect x="8" y="8" width="13" height="13" rx="2"/><path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v9a1 1 0 0 0 1 1h1"/>',
  columns: '<rect x="2.5" y="3.5" width="19" height="17" rx="2"/><path d="M9 4v16m6-16v16"/>',
  question: '<path d="M21 11.5a9.5 9.5 0 0 1-13 9L3 22l1.5-5A9.5 9.5 0 1 1 21 11.5Z"/><path d="M9 9a3 3 0 1 1 4 2.8c-1 .4-1 .9-1 1.7M12 16.7v.1"/>',
  file: '<path d="M5 2h10l4 4v14a2 2 0 0 1-2 2H5ZM14 2v5h5m-11 5h7m-7 4h5"/>',
  folder: '<path d="M2 6a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2Z"/>',
  expand: '<path d="M3 9V3h6m6 0h6v6m0 6v6h-6m-6 0H3v-6"/>',
}
function icon(name) {
  if (!icons[name]) throw Error('Missing icon ' + name)
  return `<svg class="icon icon-${name}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.7" aria-hidden="true">${icons[name]}</svg>`
}

const tour = [
  ['Sprints', 'columns', 'manager-board', 'manager-board-phone',
    'This sample board shows queued fixes, sprint progress and work that needs you.'],
  ['Chats', 'chat', 'question', 'question-phone',
    'Answer a live question or send a correction while your agent is working.'],
  ['Check in', 'question', 'checkin', 'checkin-phone',
    'Find waiting questions and active work across projects without asking an agent for an update.'],
  ['Review', 'file', 'sprint-summary', 'phone-sprint-summary',
    'Read the verdict and inspect each round of checks before you decide what to ship.'],
  ['Projects', 'folder', 'project-drawer', 'project-drawer-phone',
    'Switch repos from the drawer. Each project keeps its own decisions, models and dev environment.'],
]

export function landing({ version, base, read, emit }) {
  const repo = 'https://github.com/jedbjorn/subfloor-next'
  const folder = `subfloor-next-${version}-linux-x86_64`
  const file = folder + '.tar.gz'
  const tabs = tour.map(([name, glyph, desktop], i) =>
    `<a href="guide/preview/${desktop}.png" data-view="${i}" aria-controls="view-${i}"${i ? '' : ' aria-current="true"'}>${icon(glyph)}${name}</a>`).join('')
  const screens = tour.map(([name, , desktop, phone, caption], i) =>
    `<a id="view-${i}" class="frame" href="guide/preview/${desktop}.png" aria-label="Enlarge ${name} screenshot" data-caption="${caption}"${i ? ' hidden' : ''}>
      <picture><source media="(max-width: 640px)" ${i ? 'data-' : ''}srcset="guide/preview/${phone}.png">
      <img alt="${name} workspace. ${caption}" ${i ? 'data-' : ''}src="guide/preview/${desktop}.png" decoding="async" loading="lazy"></picture>
      <span class="magnify">${icon('expand')}</span>
    </a>`).join('')
  // The same captured pixels appear on the landing page and in the downloaded report.
  const report = read('docs/sprint-sample.html').toString()
  let width, height
  for (const n of [1, 2]) {
    const article = report.split(`<article id="round-${n}">`)[1]?.split('</article>')[0]
    const match = article?.match(/src="data:image\/png;base64,([A-Za-z0-9+/=]+)"/)
    if (!match) throw Error('Missing sprint evidence for round ' + n)
    const image = Buffer.from(match[1], 'base64')
    width = image.readUInt32BE(16)
    height = image.readUInt32BE(20)
    emit('examples/round-' + n + '.png', image)
  }
  const slots = { version, repo, folder, file, base, archive: repo + '/releases/download/v' + version + '/' + file,
    stack: stackArt(), tabs, screens, caption: tour[0][4], width, height }
  return read('scripts/docs/index.html').toString().replace(/\{\{([a-z:]+)\}\}/g, (_, key) => {
    if (key.startsWith('icon:')) return icon(key.slice(5))
    if (!(key in slots)) throw Error('Missing landing template value ' + key)
    return slots[key]
  })
}
