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
const publishedChapters = [...chapters, 'start', 'desktop', 'api', 'verification', 'interaction-posture', 'capabilities', 'role-posture', 'v1-transfer']
assert.deepEqual(new Set([...assets].filter(name => name.startsWith('help/'))),
  new Set(['help/style.css', 'help/script.js', ...publishedChapters.map(name => 'help/' + name + '.html')]))
for (const name of ['.nojekyll', 'index.html', 'index.css', 'index.js', 'mark.svg', 'share.png',
  'fonts/Inter.woff2', 'fonts/JetBrainsMono.woff2', 'fonts/Inter.txt', 'fonts/JetBrainsMono.txt',
  'examples/round-1.png', 'examples/round-2.png', 'examples/sprint-sample.html', 'examples/thinking.html']) {
  assert(assets.has(name), name)
}
for (const name of assets) assert(/^(?:\.nojekyll|index\.(?:html|css|js)|mark\.svg|share\.png|fonts\/(?:Inter|JetBrainsMono)\.(?:woff2|txt)|help\/[a-z0-9-]+\.(?:html|css|js)|guide\/(?:index\.html|script\.js|preview\/[\w-]+\.png)|examples\/(?:(?:sprint-sample|thinking)\.html|round-[12]\.png))$/.test(name), name)
const built = name => readFileSync(new URL(name, preview))
for (const [family, source] of [['Inter', 'inter'], ['JetBrainsMono', 'jetbrains-mono']]) {
  assert.equal(built(`fonts/${family}.woff2`).subarray(0, 4).toString(), 'wOF2')
  assert.deepEqual(built(`fonts/${family}.txt`), readFileSync(new URL(`web/public/licenses/${source}.txt`, root)))
}
assert.deepEqual(built('mark.svg'), readFileSync(new URL('web/public/mark.svg', root)))
const report = read('docs/sprint-sample.html')
for (const n of [1, 2]) {
  const article = report.split(`<article id="round-${n}">`)[1].split('</article>')[0]
  const image = article.match(/src="data:image\/png;base64,([A-Za-z0-9+/=]+)"/)[1]
  assert.deepEqual(built(`examples/round-${n}.png`), Buffer.from(image, 'base64'))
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
  const fits = async () => assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), await page.url())
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: new URL(origin).origin })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  const tabs = ['Sprints', 'Chats', 'Check in', 'Review', 'Projects']
  const desktops = ['manager-board', 'question', 'checkin', 'sprint-summary', 'project-drawer']
  const phones = ['manager-board-phone', 'question-phone', 'checkin-phone', 'phone-sprint-summary', 'project-drawer-phone']
  for (const width of [1366, 390, 320]) {
    await page.setViewportSize({ width, height: 820 })
    await page.goto(origin)
    await page.evaluate(() => document.fonts.ready)
    assert.deepEqual(await page.evaluate(() => [...document.fonts].map(font => [font.family, font.status])),
      [['Inter', 'loaded'], ['JetBrains', 'loaded']])
    assert.equal(await page.locator('link[rel=canonical]').getAttribute('href'), base)
    assert.equal(await page.locator('meta[property="og:url"]').getAttribute('content'), base)
    assert.equal(await page.locator('meta[property="og:image"]').getAttribute('content'), base + 'share.png')
    assert.equal(await page.locator('.art svg').count(), 1)
    assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).scrollBehavior), 'auto')
    assert.equal(await page.evaluate(() => document.getAnimations().length), 0)
    await fits()

    const menu = page.getByRole('button', { name: 'Navigation' })
    const nav = page.getByRole('navigation', { name: 'Main' })
    if (width <= 760) {
      assert(!await nav.isVisible())
      await menu.press('Enter')
      assert.equal(await menu.getAttribute('aria-expanded'), 'true')
      assert(await nav.isVisible())
      await page.keyboard.press('Escape')
      assert.equal(await menu.getAttribute('aria-expanded'), 'false')
      assert(await menu.evaluate(e => e === document.activeElement))
      await menu.click()
      await nav.getByRole('link', { name: 'Product tour' }).click()
      assert.equal(await menu.getAttribute('aria-expanded'), 'false')
    } else {
      assert(await nav.isVisible())
      await nav.getByRole('link', { name: 'Product tour' }).click()
    }
    assert.equal(page.url(), origin + '#tour')
    const tour = page.getByRole('group', { name: 'Workspace previews' })
    const links = tour.getByRole('link')
    assert.deepEqual(await links.allTextContents(), tabs)
    async function checkView(index) {
      const current = links.nth(index)
      assert.equal(await current.getAttribute('aria-current'), 'true')
      assert.equal(await tour.locator('[aria-current=true]').count(), 1)
      assert.equal(await page.locator('.frame:not([hidden])').count(), 1)
      const target = 'guide/preview/' + (width <= 640 ? phones : desktops)[index] + '.png'
      const frame = page.locator('#view-' + index)
      await frame.scrollIntoViewIfNeeded()
      await page.waitForFunction(({ index, src }) => {
        const frame = document.querySelector('#view-' + index)
        const image = frame.querySelector('img')
        return image.complete && image.naturalWidth > 0 && image.currentSrc === src && frame.href === src
      }, { index, src: origin + target })
      assert.equal(await frame.getAttribute('href'), origin + target)
      assert.equal(await page.locator('#description').innerText(), await frame.getAttribute('data-caption'))
      await fits()
    }
    await checkView(0)
    for (let i = 1; i < tabs.length; i++) {
      await links.nth(i).click()
      await checkView(i)
    }
    await links.last().press('Home')
    await checkView(0)
    await links.first().press('ArrowRight')
    await checkView(1)
    await links.nth(1).press('End')
    await checkView(tabs.length - 1)

    const rounds = page.getByRole('group', { name: 'Review round' })
    for (const n of [1, 2, 1]) {
      await rounds.getByRole('button').nth(n - 1).click()
      const figure = page.locator('#round-' + n)
      assert(await figure.isVisible())
      assert(!await page.locator('#round-' + (3 - n)).isVisible())
      assert.equal(await rounds.locator('[aria-pressed=true]').count(), 1)
      await figure.locator('img').evaluate(image => image.decode())
      assert.equal(await figure.locator('img').evaluate(image => image.currentSrc), origin + `examples/round-${n}.png`)
      await fits()
    }
    await page.locator('#round-1 a').click()
    await page.waitForURL(origin + 'examples/sprint-sample.html#round-1')
    await page.locator('#round-1:target').waitFor()
    await page.goBack()
    await page.locator('#download').scrollIntoViewIfNeeded()
    assert.equal(await page.getByRole('link', { name: 'Download .tar.gz' }).getAttribute('href'), release)
    assert.equal(await page.getByRole('link', { name: 'SHA-256 checksum' }).getAttribute('href'), release + '.sha256')
    const clients = page.getByRole('group', { name: 'Start' })
    assert.match(await page.locator('#commands').textContent(), /\n\.\/scripts\/subfloor setup$/)
    for (const [name, command] of [['Trial', 'trial desktop'], ['Install', 'setup']]) {
      await clients.getByRole('button', { name, exact: true }).click()
      const commands = await page.locator('#commands').textContent()
      assert.equal(commands, `sha256sum -c ${archive}.sha256 &&\ntar -xzf ${archive} &&\ncd ${archive.replace('.tar.gz', '')} &&\n./scripts/subfloor ${command}`)
      await clients.getByRole('button', { name: 'Copy commands' }).click()
      await page.waitForFunction(() => document.querySelector('#copy span').textContent === 'Copied')
      assert.equal(await page.evaluate(() => navigator.clipboard.readText()), commands)
      await fits()
    }

    await page.getByRole('link', { name: 'Workspace and chats' }).click()
    await page.waitForURL(origin + 'help/workspace.html')
    await page.locator('#theme').waitFor()
    await page.keyboard.press('/')
    await page.getByRole('searchbox').fill('history and provider changes')
    await page.keyboard.press('Enter')
    await page.waitForURL(origin + 'help/models.html#history-and-provider-changes')
    await page.locator('#history-and-provider-changes').waitFor()
    await fits()
  }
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
  console.log('✓ Landing tour, proof replay, guide zoom, setup and trial command copy, keyboard and reduced motion at desktop and 390/320 px phone widths')
} finally {
  await browser.close()
}
