// Render the README banner and the Open Graph card from the site's own mark geometry and tokens.
// Run from the repository root with the locked web dependencies and Chromium:
//   node scripts/docs/artwork.mjs
// Writes docs/brand/readme-banner.png (1280 × 640 at 2x) and scripts/docs/share.png (1200 × 630).
// One composition rule: a sunset datum crosses the piece and the mark stands on it, its lit slab
// on the line; the field above is the room, the field below is under the floor.
import { readFileSync, mkdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'

const root = new URL('../../', import.meta.url)
const require = createRequire(new URL('web/package.json', root))
const { chromium } = require('playwright-core')
const M = createRequire(import.meta.url)('./mark3d.js')
const read = path => readFileSync(new URL(path, root))
const uri = (path, type) => `data:${type};base64,${read(path).toString('base64')}`

const mark = 'data:image/svg+xml;base64,' + Buffer.from(M.svg({ viewBox: '-32 -32 64 64', id: 'dd', stroke: 0.22 })).toString('base64')
const wordmark = uri('scripts/docs/brand/wordmark.svg', 'image/svg+xml')
const lockup = uri('scripts/docs/brand/lockup.svg', 'image/svg+xml')
const fonts = [['Inter', 'inter'], ['JetBrains Mono', 'jetbrains-mono']].map(([family, name]) =>
  `@font-face { font-family: "${family}"; font-weight: 100 900; src: url(${uri(`web/node_modules/@fontsource-variable/${name}/files/${name}-latin-wght-normal.woff2`, 'font/woff2')}) }`).join('\n')
const tokens = read('scripts/docs/tokens.css').toString()

// --s is one mark unit in px, --cx the mark's centre; the datum passes 14 units below the centre.
const page = (w, h, vars, style, body) => `<!doctype html><html data-theme="dark"><meta charset="utf-8"><style>
${fonts}
${tokens}
html, body { margin: 0; width: ${w}px; height: ${h}px; overflow: hidden }
.stage { position: relative; width: ${w}px; height: ${h}px; overflow: hidden; background: var(--bg); color: var(--ink); ${vars} }
.stage > * { position: absolute; margin: 0 }
.under { left: 0; right: 0; bottom: 0; top: var(--datum); background: var(--canvas) }
.line { left: 0; right: 0; top: calc(var(--datum) - 1px); height: 2px; background: var(--sunset) }
.mk { width: calc(64 * var(--s)); height: calc(64 * var(--s)); left: calc(var(--cx) - 32 * var(--s)); top: calc(var(--datum) - 46 * var(--s)) }
${style}
</style><div class="stage"><div class="under"></div><div class="line"></div><img class="mk" src="${mark}" alt="">${body}</div></html>`

const pieces = [
  {
    out: 'docs/brand/readme-banner.png', w: 1280, h: 640, scale: 2,
    html: page(1280, 640, '--datum: 338px; --s: 5.7px; --cx: 640px;', `
      .word { left: 50%; top: 452px; height: 58px; transform: translateX(-50%) }
      .tag { left: 0; right: 0; top: 546px; text-align: center; font-size: 21px; color: var(--dim); letter-spacing: -0.005em }
      .c { top: 40px } .c.l { left: 48px } .c.r { right: 48px }`, `
      <img class="word" src="${wordmark}" alt="">
      <p class="tag">Your team has perfect memory now.</p>
      <span class="label c l">Open source</span>
      <span class="label c r">Self-hosted</span>`),
  },
  {
    out: 'scripts/docs/share.png', w: 1200, h: 630, scale: 1,
    html: page(1200, 630, '--datum: 430px; --s: 7.9px; --cx: 902px;', `
      .lock { left: 72px; top: 62px; height: 34px }
      h1 { left: 72px; top: 150px; width: 600px; font-size: 59px; line-height: 1.04; letter-spacing: -0.034em; font-weight: 640 }
      .sub { left: 72px; top: 298px; width: 520px; font-size: 23px; line-height: 1.4; color: var(--dim) }
      .what { left: 72px; top: 476px; font-size: 18px; color: var(--soft) }
      .cmd { left: 72px; top: 554px; font: 500 17px/1 var(--mono); color: var(--ink) }
      .cmd span { color: var(--sunset-text); margin-right: 12px }`, `
      <img class="lock" src="${lockup}" alt="">
      <h1>Your team has<br>perfect memory now.</h1>
      <p class="sub">Your agents follow current project and feature decisions. Personal preferences stay private.</p>
      <p class="what">Self-hosted and open source. Claude Code, Codex and OpenCode.</p>
      <div class="cmd"><span>$</span>./scripts/subfloor setup</div>`),
  },
]

const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || '/usr/bin/chromium',
  args: ['--disable-dev-shm-usage', '--disable-gpu'] })
try {
  for (const { out, w, h, scale, html } of pieces) {
    const context = await browser.newContext({ viewport: { width: w, height: h }, deviceScaleFactor: scale })
    const tab = await context.newPage()
    await tab.setContent(html)
    await tab.evaluate(() => document.fonts.ready)
    const path = fileURLToPath(new URL(out, root))
    mkdirSync(fileURLToPath(new URL('.', new URL(out, root))), { recursive: true })
    await tab.screenshot({ path })
    await context.close()
    console.log('Wrote', out)
  }
} finally {
  await browser.close()
}
