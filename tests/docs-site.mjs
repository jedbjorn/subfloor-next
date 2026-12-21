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
const md = new (require('markdown-it'))()
const { chromium } = require('playwright-core')
const read = path => readFileSync(new URL(path, root), 'utf8')
const base = read('docs/site-url.txt').trim()
const repo = /^https:\/\/github\.com\/([a-z0-9-]+\/[a-z0-9-]+)\/blob\/main\/$/.exec(base)?.[1]
const preview = new URL('dist/docs-site/', root)
const origin = 'https://preview.invalid/subfloor-next/'
const manuals = helpSections()
const chapters = Object.keys(manuals)
const sources = [
  'README.md', 'desktop/README.md', ...chapters.map(name => 'docs/' + name + '.md'),
  ...['README', 'workflows', 'API', 'requirements', 'capabilities', 'interaction-posture', 'verification',
    'research/v1-feature-parity', 'research/v1-transfer', 'research/role-posture'].map(name => 'docs/' + name + '.md'),
]
const links = []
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
    for (const child of token.children ?? []) {
      const href = child.attrGet('href') || child.attrGet('src')
      if (!href) continue
      assert(!href.startsWith('/') && !href.startsWith('file:'), name + ' → ' + href)
      const u = new URL(href, local + name)
      const start = u.href.startsWith(local) ? local : repo && u.href.startsWith(base) ? base : undefined
      if (!start) {
        assert(u.protocol === 'https:' && u.hostname !== 'localhost' && !u.hostname.startsWith('127.'), name + ' → ' + href)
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
  assert(repo, 'Expected a GitHub Markdown destination')
  const api = path => execFileSync('gh', ['api', '-H', 'Accept: application/vnd.github.html+json',
    'repos/' + repo + '/contents/' + path + '?ref=main'], { encoding: 'utf8', maxBuffer: 8 * 1024 * 1024 })
  // Browsers carry forward fragments when following the old guide redirects.
  const expected = new Map([['docs/README.md', new Set(['subfloor-next-documentation', 'guide', 'checklist', 'linux-checks', 'v1'])]])
  for (const [chapter, id] of allSections) {
    const path = 'docs/' + chapter + '.md'
    if (!expected.has(path)) expected.set(path, new Set())
    expected.get(path).add(id)
  }
  for (const [, path, id] of links) {
    if (!id) continue
    if (!expected.has(path)) expected.set(path, new Set())
    expected.get(path).add(id)
  }
  for (const [path, ids] of expected) {
    const html = api(path)
    for (const id of ids) assert(html.includes('id="user-content-' + id + '"'), path + '#' + id)
  }
  console.log('✓ GitHub rendered the referenced sections of', expected.size, 'documents on main')
}

// Route the complete preview under a project subdirectory. Any accidental
// loopback, root-relative or third-party asset request fails the test.
const entries = readdirSync(preview, { recursive: true, withFileTypes: true })
const assets = new Set(entries.filter(item => item.isFile()).map(item =>
  relative(fileURLToPath(preview), join(item.parentPath, item.name))))
assert(assets.has('.nojekyll') && assets.has('index.html'))
for (const name of assets) assert(/^(?:\.nojekyll|index\.(?:html|css)|mark\.svg|help\/[a-z0-9-]+\.(?:html|css|js)|guide\/(?:index\.html|script\.js|preview\/[\w-]+\.png)|examples\/(?:sprint-sample|thinking)\.html)$/.test(name), name)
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
      urls: [...document.querySelectorAll('[href],[src],[data-src]')].flatMap(e =>
        ['href', 'src', 'data-src'].map(key => e.getAttribute(key)).filter(Boolean)),
    }))
    pages.set(name, result)
  }
  let count = 0
  for (const [name, { urls }] of pages) {
    for (const href of urls) {
      if (href.startsWith('data:image/')) continue
      const u = new URL(href, origin + name)
      // The guide decodes the two self-contained HTML examples into download links.
      if (name === 'guide/index.html' && u.protocol === 'blob:' && u.origin === new URL(origin).origin) continue
      if (!u.href.startsWith(origin)) {
        assert(u.protocol === 'https:' && u.hostname !== 'preview.invalid' && !/^(?:localhost|127\.)/.test(u.hostname), href)
        continue
      }
      const target = u.href.slice(origin.length).split('#')[0] || 'index.html'
      assert(assets.has(target), name + ' → ' + target)
      if (u.hash) assert(pages.get(target)?.ids.includes(decodeURIComponent(u.hash.slice(1))), name + ' → ' + href)
      count++
    }
  }
  for (const width of [1366, 390, 320]) {
    await page.setViewportSize({ width, height: 820 })
    await page.goto(origin)
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
    await page.getByRole('link', { name: 'Workspace and chats' }).click()
    await page.waitForURL(origin + 'help/workspace.html')
    await page.locator('#theme').waitFor()
    await page.keyboard.press('/')
    await page.getByRole('searchbox').fill('history and provider changes')
    await page.keyboard.press('Enter')
    await page.waitForURL(origin + 'help/models.html#history-and-provider-changes')
    await page.locator('#history-and-provider-changes').waitFor()
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  }
  assert.deepEqual(errors, [])
  console.log('✓', pages.size, 'static pages,', count, 'links and assets, desktop and phone navigation')
} finally {
  await browser.close()
}
