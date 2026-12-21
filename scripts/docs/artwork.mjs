// Rebuild the README and Open Graph artwork from the landing page's vector mark.
// Run from the repository root with the locked web dependencies and Chromium.
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import { stackArt } from './stack.mjs'

const root = new URL('../../', import.meta.url)
const { chromium } = createRequire(new URL('web/package.json', root))('playwright-core')
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || '/usr/bin/chromium',
  args: ['--disable-dev-shm-usage', '--disable-gpu'] })
try {
  const page = await browser.newPage({ reducedMotion: 'reduce' })
  const fonts = ['inter', 'jetbrains-mono'].map((name, i) => {
    const bytes = readFileSync(new URL('web/node_modules/@fontsource-variable/' + name + '/files/' + name + '-latin-wght-normal.woff2', root))
    return `@font-face { font-family: ${i ? 'Mono' : 'Inter'}; font-weight: 100 900; src: url(data:font/woff2;base64,${bytes.toString('base64')}) }`
  })
  for (const [width, height, output] of [[1600, 478, 'docs/preview/subfloor-next.png'], [1200, 630, 'scripts/docs/share.png']]) {
    const wide = width === 1600
    await page.setViewportSize({ width, height })
    await page.setContent(`<!doctype html><meta charset="utf-8"><style>
      ${fonts.join('')}
      body { display: flex; align-items: center; margin: 0; height: 100vh; background: radial-gradient(ellipse 52% 140% at 75% 47%,#0b214e 0%, #070b14 86%); overflow: hidden; color:#f6f9ff; font-family: Inter }
      main { margin-left:${wide ? 103 : 70}px; position: relative; z-index: 1 }
      h1 { font-weight:680; letter-spacing:-.068em; font-size:${wide ? 112 : 83}px; line-height:1.04; margin:0 0 25px -.045em }
      span { font-weight:480; color:#8dbfff }
      p { font-size:${wide ? 39 : 30}px; margin:0; color:#c7d7ee; line-height:1.2; letter-spacing:-.035em }
      small { display:flex; align-items:center; gap:20px; font:500 ${wide ? 21 : 18}px Mono; margin-top:42px; color:#88b9ff }
      small b { font-size: .84em; color:#476fb5 }
      svg { position:absolute; width:${wide ? 708 : 635}px; left:${wide ? 864 : 578}px; overflow:visible }
    </style>
    <main><h1>Subfloor <span>Next</span></h1><p>Your coding team, on your server.</p>
    <small>Codex <b>·</b> Claude Code <b>·</b> OpenCode</small></main>
    ${stackArt()}`)
    await page.evaluate(() => document.fonts.ready)
    await page.screenshot({ path: fileURLToPath(new URL(output, root)) })
  }
} finally {
  await browser.close()
}
