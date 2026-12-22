// Run node scripts/docs-site.mjs first. Pass --github for a read-only check
// against the signed-in GitHub user's copy of the published Markdown.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { helpSections } from '../web/build-help.mjs'

const root = new URL('../', import.meta.url)
const require = createRequire(new URL('web/package.json', root))
const md = new (require('markdown-it'))({ html: true })
const { chromium } = require('playwright-core')
const read = path => readFileSync(new URL(path, root), 'utf8')
const base = read('docs/site-url.txt').trim()
const githubRepo = /^https:\/\/github\.com\/([a-z0-9-]+\/[a-z0-9-]+)\/blob\/main\/$/.exec(base)?.[1]
const pagesRepo = /^https:\/\/([a-z0-9-]+)\.github\.io\/([a-z0-9-]+)\/$/.exec(base)?.slice(1).join('/')
const repo = githubRepo ?? pagesRepo
assert(repo, 'Expected a GitHub repository or Pages project root')
const markdownBase = `https://github.com/${repo}/blob/main/`
const preview = new URL('dist/docs-site/', root)
const origin = 'https://preview.invalid/subfloor-next/'
const manuals = helpSections()
const chapters = Object.keys(manuals)
const sources = [
  'README.md', 'desktop/README.md', ...chapters.map(name => 'docs/' + name + '.md'),
  ...['README', 'start', 'workflows', 'API', 'requirements', 'capabilities', 'interaction-posture', 'verification',
    'research/v1-feature-parity', 'research/v1-transfer', 'research/role-posture'].map(name => 'docs/' + name + '.md'),
]
const links = []
const publishedLinks = []
const headings = new Map()
const slug = title => title.toLowerCase().replace(/[^\p{L}\p{M}\p{N} _-]/gu, '').replaceAll(' ', '-')
const local = 'https://source.invalid/'
for (const name of sources) {
  const tokens = md.parse(read(name), {})
  const ids = new Set()
  headings.set(name, ids)
  for (const [i, token] of tokens.entries()) {
    if (token.type === 'heading_open') {
      const title = tokens[i + 1].children.map(part => part.content).join('')
      const stem = slug(title)
      let id = stem
      for (let n = 1; ids.has(id); n++) id = stem + '-' + n
      ids.add(id)
    }
    const destinations = []
    for (const part of [token, ...token.children ?? []]) {
      const href = part.attrGet('href') || part.attrGet('src')
      if (href) destinations.push(href)
      if (part.type === 'html_block' || part.type === 'html_inline') {
        for (const match of part.content.matchAll(/\b(?:href|src)=(?:"([^"]+)"|'([^']+)')/g)) {
          destinations.push(match[1] ?? match[2])
        }
      }
    }
    for (const href of destinations) {
      assert(!href.startsWith('/') && !href.startsWith('file:'), name + ' → ' + href)
      const u = new URL(href, local + name)
      if (pagesRepo && u.href.startsWith(base)) {
        publishedLinks.push([name, u.href.slice(base.length).split('#')[0] || 'index.html', decodeURIComponent(u.hash.slice(1))])
        continue
      }
      const start = u.href.startsWith(local) ? local : u.href.startsWith(markdownBase) ? markdownBase : undefined
      if (!start) {
        assert(u.protocol === 'https:' && u.hostname !== 'localhost' && !u.hostname.startsWith('127.') &&
          (!pagesRepo || u.origin !== new URL(base).origin), name + ' → ' + href)
        continue
      }
      links.push([name, decodeURIComponent(u.href.slice(start.length).split('#')[0]), decodeURIComponent(u.hash.slice(1))])
    }
  }
}
for (const [name, path, id] of links) {
  assert(existsSync(new URL(path, root)), name + ' → ' + path)
  if (id) assert(headings.get(path)?.has(id), name + ' → ' + path + '#' + id)
}
const allSections = []
for (const chapter of chapters) {
  const ids = Object.keys(manuals[chapter])
  assert.deepEqual(new Set(ids), headings.get('docs/' + chapter + '.md'))
  allSections.push(...ids.map(id => [chapter, id]))
}
console.log('✓', links.length, 'Markdown links and previews,', allSections.length, 'manual sections')

if (process.argv.includes('--github')) {
  const api = path => execFileSync('gh', ['api', '-H', 'Accept: application/vnd.github.html+json',
    'repos/' + repo + '/contents/' + path + '?ref=main'], { encoding: 'utf8', maxBuffer: 8 * 1024 * 1024 })
  // Browsers carry forward fragments when following the old guide redirects.
  const expected = new Map([['README.md', new Set()], ['docs/README.md', new Set(['subfloor-next-documentation', 'guide', 'checklist', 'linux-checks', 'v1'])]])
  for (const [chapter, id] of allSections) {
    const path = 'docs/' + chapter + '.md'
    if (!expected.has(path)) expected.set(path, new Set())
    expected.get(path).add(id)
  }
  for (const [, path, id] of links) {
    if (!id || !path.endsWith('.md')) continue
    if (!expected.has(path)) expected.set(path, new Set())
    expected.get(path).add(id)
  }
  for (const [path, ids] of expected) {
    const html = api(path)
    assert.match(html, /<h1\b/, path)
    for (const id of ids) assert(html.includes('id="user-content-' + id + '"'), path + '#' + id)
  }
  console.log('✓ GitHub rendered the referenced sections of', expected.size, 'documents on main')
}

// Route the complete preview under a project subdirectory. Any accidental
// loopback, root-relative or third-party asset request fails the test.
const entries = readdirSync(preview, { recursive: true, withFileTypes: true })
const assets = new Set(entries.filter(item => item.isFile()).map(item =>
  relative(fileURLToPath(preview), join(item.parentPath, item.name))))
const publishedChapters = [...chapters, 'start', 'install', 'desktop', 'api', 'verification', 'interaction-posture', 'capabilities', 'role-posture', 'v1-transfer']
assert.deepEqual(new Set([...assets].filter(name => name.startsWith('help/'))),
  new Set(['help/style.css', 'help/script.js', ...publishedChapters.map(name => 'help/' + name + '.html')]))
const siteFiles = ['index.html', 'index.css', 'index.js', 'theme.js', 'mark3d.js', 'motion.js', 'favicon.svg', 'mark.svg', 'share.png']
for (const name of ['.nojekyll', ...siteFiles,
  'fonts/Inter.woff2', 'fonts/JetBrainsMono.woff2', 'fonts/Inter.txt', 'fonts/JetBrainsMono.txt',
  'examples/sprint-sample.html', 'examples/thinking.html']) {
  assert(assets.has(name), name)
}
for (const name of assets) assert(/^(?:\.nojekyll|index\.(?:html|css|js)|theme\.js|mark3d\.js|motion\.js|favicon\.svg|mark\.svg|share\.png|fonts\/(?:Inter|JetBrainsMono)\.(?:woff2|txt)|help\/[a-z0-9-]+\.(?:html|css|js)|guide\/(?:index\.html|script\.js|preview\/[\w-]+\.png)|examples\/(?:sprint-sample|thinking)\.html)$/.test(name), name)
const built = name => readFileSync(new URL(name, preview))
for (const [family, source] of [['Inter', 'inter'], ['JetBrainsMono', 'jetbrains-mono']]) {
  assert.equal(built(`fonts/${family}.woff2`).subarray(0, 4).toString(), 'wOF2')
  assert.deepEqual(built(`fonts/${family}.txt`), readFileSync(new URL(`web/public/licenses/${source}.txt`, root)))
}
assert.deepEqual(built('mark.svg'), readFileSync(new URL('web/public/mark.svg', root)))
// Nothing on the site may come from outside the repository's own sources.
for (const name of assets) {
  if (!/\.(?:html|css|js|svg)$/.test(name)) continue
  const text = built(name).toString()
  assert(!/\bshared\/design\b|\/home\/|file:\/\//.test(text), name + ' refers to a private or local path')
}
const social = built('share.png')
assert.equal(social.subarray(0, 8).toString('hex'), '89504e470d0a1a0a')
assert.equal(social.readUInt32BE(16), 1200)
assert.equal(social.readUInt32BE(20), 630)
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const errors = []
const pages = new Map()
try {
  const page = await browser.newPage({ viewport: { width: 1366, height: 850 } })
  page.setDefaultTimeout(5000)
  page.on('pageerror', e => errors.push(e.message))
  page.on('console', message => {
    if (message.type() === 'error') errors.push((message.location().url || page.url()) + ' → ' + message.text())
  })
  await page.route('**/*', route => {
    const url = route.request().url()
    const path = url.startsWith(origin) && (url.slice(origin.length) || 'index.html')
    if (assets.has(path)) return route.fulfill({ path: fileURLToPath(new URL(path, preview)) })
    errors.push(url.slice(0, 170))
    return route.abort()
  })
  for (const name of assets) {
    if (!name.endsWith('.html')) continue
    await page.goto(origin + name)
    const result = await page.evaluate(() => ({
      ids: [...document.querySelectorAll('[id]')].map(e => e.id),
      urls: [...document.querySelectorAll('[href],[src],[data-src],[srcset],[data-srcset]')].flatMap(e => [
        ...['href', 'src', 'data-src'].map(key => e.getAttribute(key)).filter(Boolean),
        ...['srcset', 'data-srcset'].flatMap(key => (e.getAttribute(key) ?? '').split(',').map(s => s.trim().split(/\s+/)[0]).filter(Boolean)),
      ]),
    }))
    pages.set(name, result)
  }
  function checkPublished(name, target, id) {
    assert(assets.has(target), name + ' → ' + target)
    if (id) assert(pages.get(target)?.ids.includes(id), name + ' → ' + target + '#' + id)
  }
  for (const [name, path, id] of publishedLinks) checkPublished(name, path, id)
  let count = 0
  for (const [name, { urls }] of pages) {
    for (const href of urls) {
      if (href.startsWith('data:image/')) continue
      const u = new URL(href, origin + name)
      // The guide decodes the two self-contained HTML examples into download links.
      if (name === 'guide/index.html' && u.protocol === 'blob:' && u.origin === new URL(origin).origin) continue
      if (pagesRepo && u.href.startsWith(base)) {
        checkPublished(name, u.href.slice(base.length).split('#')[0] || 'index.html', decodeURIComponent(u.hash.slice(1)))
        count++
        continue
      }
      if (!u.href.startsWith(origin)) {
        assert(u.protocol === 'https:' && u.hostname !== 'preview.invalid' && !/^(?:localhost|127\.)/.test(u.hostname) &&
          (!pagesRepo || u.origin !== new URL(base).origin), href)
        continue
      }
      const target = u.href.slice(origin.length).split('#')[0] || 'index.html'
      checkPublished(name, target, decodeURIComponent(u.hash.slice(1)))
      count++
    }
  }
  const version = JSON.parse(read('web/package.json')).version
  const archive = `subfloor-next-${version}-linux-x86_64.tar.gz`
  const release = `https://github.com/${repo}/releases/download/v${version}/${archive}`
  const fits = async () => assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), await page.url() + ' ' + await page.evaluate(() => [document.documentElement.scrollWidth, innerWidth, [...document.querySelectorAll('body *')].filter(e => e.getBoundingClientRect().right > innerWidth + 0.5).map(e => e.tagName + ' ' + e.id).slice(0, 5)].join(' ')))
  const slabs = () => page.locator('#mark svg polygon').count()

  // The arrival plays once per visit, then the mark starts at rest.
  await page.goto(origin)
  await page.evaluate(() => sessionStorage.clear())
  await page.reload()
  assert.equal(await page.locator('#mark').getAttribute('data-intro'), 'played')
  await page.reload()
  assert.equal(await page.locator('#mark').getAttribute('data-intro'), 'skipped')
  assert(await slabs() >= 12)

  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: new URL(origin).origin })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.evaluate(() => sessionStorage.clear())
  for (const width of [1366, 1024, 390, 320]) {
    await page.setViewportSize({ width, height: 820 })
    await page.goto(origin)
    await page.evaluate(() => document.fonts.ready)
    assert.deepEqual(await page.evaluate(() => [...document.fonts].map(font => [font.family, font.status])),
      [['Inter', 'loaded'], ['JetBrains Mono', 'loaded']])
    assert.equal(await page.locator('link[rel=canonical]').getAttribute('href'), base)
    assert.equal(await page.locator('meta[property="og:url"]').getAttribute('content'), base)
    assert.equal(await page.locator('meta[property="og:image"]').getAttribute('content'), base + 'share.png')
    // Reduced motion: no arrival, no idle sway, the mark drawn at rest and still turnable.
    assert.equal(await page.locator('#mark').getAttribute('data-intro'), 'skipped')
    assert(await slabs() >= 12)
    assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).scrollBehavior), 'auto')
    assert.equal(await page.evaluate(() => document.getAnimations().length), 0)
    const still = await page.locator('#mark svg').innerHTML()
    await page.waitForTimeout(300)
    assert.equal(await page.locator('#mark svg').innerHTML(), still)
    await page.locator('#mark').focus()
    await page.keyboard.press('ArrowLeft')
    assert.notEqual(await page.locator('#mark svg').innerHTML(), still)
    await page.keyboard.press('Home')
    assert.equal(await page.locator('#mark svg').innerHTML(), still)
    await fits()

    const nav = page.getByRole('navigation', { name: 'Main' })
    assert(await nav.getByRole('link', { name: 'Docs' }).isVisible())
    const cta = page.locator('.cta')
    await cta.getByRole('link', { name: 'See a sprint' }).click()
    assert.equal(page.url(), origin + '#how')

    // The sample sprint is written finished. With reduced motion nothing plays by itself:
    // a step on the left jumps to it, and the button walks through one state at a time.
    const steps = page.locator('#run-count'), status = page.locator('#run-now .say'), hidden = page.locator('#win .is-off')
    const stepper = page.locator('#play')
    assert.equal(await page.locator('#run-steps li').count(), 8)
    assert.equal(await page.locator('#run-steps li.done').count(), 8)
    assert.equal(await steps.textContent(), '8 of 8 steps')
    assert.equal(await status.textContent(), 'Sprint concluded')
    assert.equal(await hidden.count(), 0)
    assert.equal(await stepper.textContent(), 'Step through')
    const review = page.locator('.beat[data-go="3"]')
    await review.click()
    assert.equal(await review.getAttribute('aria-current'), 'step')
    assert.equal(await page.locator('.beat[aria-current]').count(), 1)
    assert.equal(await steps.textContent(), '3 of 8 steps')
    assert.equal(await status.textContent(), 'REV reviewing · round 1')
    assert.match(await page.locator('#run-steps li.active').textContent(), /^\s*REV review/)
    assert.equal(await page.locator('#run-steps li.pending').count(), 4)
    // The check is in, the verdict is not: nothing is shown before it happened.
    assert(await page.locator('#run-c1').isVisible())
    assert(!await page.locator('#run-v1').isVisible())
    assert(!await page.locator('#run-r2').isVisible())
    assert.equal(await stepper.textContent(), 'Next step')
    await stepper.click()
    assert.equal(await status.textContent(), 'DEV repair 1')
    assert(await page.locator('#run-v1').isVisible())
    for (let n = 0; n < 4; n++) await stepper.click()
    assert.equal(await status.textContent(), 'Sprint concluded')
    assert.equal(await page.locator('#run-steps li.done').count(), 8)
    assert.equal(await hidden.count(), 0)
    assert.equal(await stepper.textContent(), 'Step through')
    assert.equal(await page.locator('.beat[aria-current]').count(), 0)
    assert.equal(await page.locator('.layer.will-land').count(), 0)
    assert.equal(await page.evaluate(() => document.getAnimations().length), 0)
    await fits()
    await cta.getByRole('link', { name: 'Install' }).click()
    assert.equal(page.url(), origin + '#install')
    assert.equal(await page.locator('#cmd').textContent(), './scripts/subfloor setup')
    await page.getByRole('button', { name: 'Copy' }).click()
    await page.waitForFunction(() => document.querySelector('#copy').textContent === 'Copied')
    assert.equal(await page.evaluate(() => navigator.clipboard.readText()), './scripts/subfloor setup')
    assert.equal(await page.getByRole('link', { name: 'Linux archive' }).getAttribute('href'), release)
    assert.equal(await page.getByRole('link', { name: 'checksum' }).getAttribute('href'), release + '.sha256')
    await fits()

    // The theme choice repaints the mark and carries over to the docs in this tab.
    const theme = page.locator('#theme')
    const dark = await page.evaluate(() => matchMedia('(prefers-color-scheme: dark)').matches)
    await theme.click()
    assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), dark ? 'light' : 'dark')
    assert.notEqual(await page.locator('#mark svg').innerHTML(), still)

    await nav.getByRole('link', { name: 'Docs' }).click()
    await page.waitForURL(origin + 'help/start.html')
    assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), dark ? 'light' : 'dark')
    await page.locator('#theme').click()
    assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), dark ? 'dark' : 'light')
    await page.keyboard.press('/')
    await page.getByRole('searchbox').fill('history and provider changes')
    await page.keyboard.press('Enter')
    await page.waitForURL(origin + 'help/models.html#history-and-provider-changes')
    await page.locator('#history-and-provider-changes').waitFor()
    await fits()
    await page.locator('a.brand').click()
    await page.waitForURL(origin + 'index.html')
    await page.evaluate(() => sessionStorage.clear())
  }
  // With motion allowed the sprint plays once when it is scrolled to and can be paused,
  // and every layer card that waited below the screen arrives.
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  for (const width of [1366, 390]) {
    await page.setViewportSize({ width, height: 820 })
    await page.goto(origin)
    const status = page.locator('#run-now .say'), player = page.locator('#play')
    assert.equal(await status.textContent(), 'Sprint concluded')
    assert.equal(await player.textContent(), 'Play again')
    assert.equal(await page.locator('.layer.will-land').count(), 3)
    await page.locator('#run-bar').scrollIntoViewIfNeeded()
    await page.waitForFunction(() => document.querySelector('#run-now .say').textContent === 'PLN planning')
    assert.equal(await player.textContent(), 'Pause')
    await page.waitForFunction(() => document.querySelector('#run-now .say').textContent === 'DEV working')
    await player.click()
    assert.equal(await player.textContent(), 'Play')
    await page.waitForTimeout(2400)
    assert.equal(await status.textContent(), 'DEV working')
    await fits()
    for (const card of await page.locator('.layer').all()) {
      await card.scrollIntoViewIfNeeded()
      await card.evaluate(e => e.classList.contains('landed') || new Promise(done => new MutationObserver(done).observe(e, { attributes: true })))
      await card.evaluate(e => Promise.all(e.getAnimations().map(animation => animation.finished)))
      // Landed means fully there and square: the correction ends where the card belongs.
      assert.deepEqual(await card.evaluate(e => [e.classList.contains('landed'), getComputedStyle(e).opacity, new DOMMatrix(getComputedStyle(e).transform).isIdentity]), [true, '1', true])
    }
    await fits()
    await page.evaluate(() => sessionStorage.clear())
  }
  await page.emulateMedia({ reducedMotion: 'reduce' })

  await page.goto(origin + 'guide/index.html')
  const first = page.locator('#guide figure').first()
  await first.scrollIntoViewIfNeeded()
  const shot = first.locator('.shot:not([hidden])').first()
  await shot.click()
  await page.locator('dialog[open]').waitFor()
  await page.locator('dialog img').evaluate(image => image.decode())
  await page.getByRole('button', { name: 'Actual size' }).click()
  assert(await page.locator('.viewport.actual').isVisible())
  await page.getByRole('button', { name: 'Fit image' }).click()
  assert.equal(await page.locator('.viewport.actual').count(), 0)
  await page.keyboard.press('Escape')
  assert(!await page.locator('dialog').isVisible())
  await page.locator('a.brand').click()
  await page.waitForURL(origin + 'index.html')
  assert.deepEqual([...new Set(errors)], [])
  console.log('✓', pages.size, 'static pages,', count, 'links and assets,', publishedLinks.length, 'canonical Pages links')
  console.log('✓ Home arrival once per visit, reduced motion, mark keys, install copy, the sample sprint stepped and played, theme carried into the docs, docs search and guide zoom at 1366, 1024, 390 and 320 px')
} finally {
  await browser.close()
}
