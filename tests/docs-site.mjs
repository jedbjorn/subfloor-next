// Run node scripts/docs-site.mjs first. Pass --github for a read-only check
// against the signed-in GitHub user's copy of the published Markdown.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { helpSections } from '../web/build-help.mjs'
import { launch } from './page.mjs'

const root = new URL('../', import.meta.url)
const require = createRequire(new URL('web/package.json', root))
const md = new (require('markdown-it'))({ html: true })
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
  ...['README', 'start', 'workflows', 'API', 'requirements', 'interaction-posture'].map(name => 'docs/' + name + '.md'),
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
  const expected = new Map([['README.md', new Set()], ['docs/README.md', new Set(['subfloor-next-documentation', 'guide'])]])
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
const publishedChapters = [...chapters, 'start', 'install', 'desktop', 'api', 'interaction-posture']
assert.deepEqual(new Set([...assets].filter(name => name.startsWith('help/'))),
  new Set(['help/style.css', 'help/script.js', ...publishedChapters.map(name => 'help/' + name + '.html')]))
const siteFiles = ['index.html', 'index.css', 'index.js', 'theme.js', 'mark3d.js', 'motion.js', 'stars.js', 'favicon.svg', 'mark.svg', 'share.png']
for (const name of ['.nojekyll', ...siteFiles,
  'fonts/Inter.woff2', 'fonts/JetBrainsMono.woff2', 'fonts/Inter.txt', 'fonts/JetBrainsMono.txt',
  'examples/sprint-sample.html', 'examples/thinking.html']) {
  assert(assets.has(name), name)
}
for (const name of assets) assert(/^(?:\.nojekyll|index\.(?:html|css|js)|theme\.js|mark3d\.js|motion\.js|stars\.js|favicon\.svg|mark\.svg|share\.png|fonts\/(?:Inter|JetBrainsMono)\.(?:woff2|txt)|help\/[a-z0-9-]+\.(?:html|css|js)|guide\/(?:index\.html|script\.js|preview\/[\w-]+\.png)|examples\/(?:sprint-sample|thinking)\.html)$/.test(name), name)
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
  assert(!/\bshared\/design\b|\/home\/(?!(?:you|example)\b)|file:\/\//.test(text), name + ' refers to a private or local path')
}
// The page leads with the team's memory; the old approval story is gone everywhere on it.
const homeHtml = built('index.html').toString()
assert(!/team of coding agents/i.test(homeHtml))
assert(!/Decision logged|Preference logged|Proposed decision|scores each submission|recent feedback|admin approves|Tomas approved|plan for it|Linux alpha|It is an alpha|project and feature decisions/i.test(homeHtml))
assert(!/\bApprove\b|\bReject\b|\bDefer\b/.test(homeHtml))
assert(/## Release scope\n\nUse this beta /.test(read('docs/start.md')) && !read('docs/start.md').includes('Use this early Linux release'))
const social = built('share.png')
assert.equal(social.subarray(0, 8).toString('hex'), '89504e470d0a1a0a')
assert.equal(social.readUInt32BE(16), 1200)
assert.equal(social.readUInt32BE(20), 630)
const browser = await launch()
const errors = []
const pages = new Map()
try {
  const page = await browser.newPage({ viewport: { width: 1366, height: 850 } })
  page.setDefaultTimeout(60000)
  const starsApi = 'https://api.github.com/repos/' + repo
  let stars = { json: { stargazers_count: 0 } }, asked = 0
  page.on('pageerror', e => errors.push(e.message))
  page.on('console', message => {
    // The browser itself logs a refused star count; the page stays quiet.
    if (message.type() === 'error' && message.location().url !== starsApi) errors.push((message.location().url || page.url()) + ' → ' + message.text())
  })
  await page.route('**/*', route => {
    const url = route.request().url()
    const path = url.startsWith(origin) && (url.slice(origin.length) || 'index.html')
    if (assets.has(path)) return route.fulfill({ path: fileURLToPath(new URL(path, preview)) })
    if (url === starsApi) {
      asked++
      return stars ? route.fulfill({ headers: { 'access-control-allow-origin': '*' }, ...stars }) : route.abort()
    }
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
    assert.equal(await page.locator('meta[name=description]').getAttribute('content'), 'Your decisions steer your agents. Everyone on the project can read them, and agents can look them up. Project rules bind everyone. Self-hosted and open source for Claude Code, Codex and OpenCode.')
    assert.equal(await page.locator('meta[property="og:description"]').getAttribute('content'), 'Your decisions steer your agents. Teammates can read them. Project rules bind everyone. Self-hosted and open source.')
    assert.equal(await page.locator('meta[property="og:image:alt"]').getAttribute('content'), 'Subfloor Next: your team has perfect memory now. Your decisions steer your agents. Teammates can read them. Project rules bind everyone.')
    assert.equal(await page.locator('.eyebrow').textContent(), 'Open source · Self-hosted · Linux beta')
    assert.match(await page.locator('#why').innerText(), /It is a beta/)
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
    // The first screen leads with the team's memory and still says what this is.
    assert.equal(await page.locator('h1').textContent(), 'Your team has perfect memory now.')
    assert.match(await page.title(), /Your team has perfect memory now/)
    assert.match(await page.locator('.hero .lede').textContent(), /Your decisions steer your agents\. Everyone on the project can read them\. A self-hosted app for building with Claude Code, Codex and OpenCode\.$/)
    const cta = page.locator('.cta')
    await cta.getByRole('link', { name: 'See it remember' }).click()
    assert.equal(page.url(), origin + '#memory')

    // The memory scene is written at rest: Tomas's decision is recorded without approval,
    // replaces Decision 5 and keeps his name; in November Mira's agent looks it up and
    // answers with his reason. No Approve, Reject or Defer anywhere on the page.
    const scene = page.locator('#scene'), said = page.locator('#scene-said'), took = page.locator('#scene-took')
    const kept = page.locator('#scene-d12'), old = page.locator('#scene-d5'), teammate = scene.locator('.col').nth(2)
    const oldActive = page.locator('#scene-d5-active'), oldReplaced = page.locator('#scene-d5-replaced')
    const tomasWords = scene.locator('.col').nth(0).getByText('No more negative totals. Clients read them as money we owe. Put the rest on a credit note.', { exact: true })
    const why = teammate.getByText('Why do totals stop at zero?', { exact: true }), lookup = page.locator('#scene-lookup')
    const answer = page.locator('#scene-answer'), found = page.locator('#scene-found'), askExport = page.locator('#scene-ask-export')
    const yes = teammate.getByText('Yes, do the same in the PDF export.', { exact: true })
    const leftNote = teammate.getByText('Tomas left in June', { exact: true })
    const miraSteps = [why, lookup, answer, yes, leftNote]
    const atRest = async () => {
      assert(!await said.isVisible())
      assert(await tomasWords.isVisible())
      assert.equal(await took.locator('.receipt-head').textContent(), 'Decision recorded')
      const decision = 'Totals stop at zero, because clients read negative totals as money we owe. Any remaining refund goes on a credit note.'
      assert.equal(await took.locator('.receipt-body').textContent(), decision)
      assert((await scene.locator('.col').nth(0).locator('[role=img]').getAttribute('aria-label')).includes(decision))
      assert.equal(await took.locator('.receipt button, .receipt a, .receipt [role=button]').count(), 0)
      assert(await took.getByText('Totals now stop at zero. What is left of a refund goes on a credit note.', { exact: true }).isVisible())
      assert(await kept.getByText('Active', { exact: true }).isVisible())
      assert.equal(await kept.locator('.rt').textContent(), 'Decision #12 · Totals stop at zero')
      assert.equal(await kept.locator('.reason').textContent(), 'Clients read negative totals as money we owe. What is left of a refund goes on a credit note.')
      assert.equal(await kept.locator('.files').textContent(), 'by Tomas')
      // What it replaced stays readable as Replaced, never as Active.
      assert(await old.isVisible() && await oldReplaced.isVisible() && !await oldActive.isVisible())
      assert.equal(await old.locator('.rt').textContent(), 'Decision #5 · Negative totals show credit')
      assert(await old.getByText('Accounting sees an overpayment at once.', { exact: true }).isVisible())
      assert.equal(await scene.locator('.col').nth(0).locator('button, a').count(), 0)
      for (const part of miraSteps) assert(await part.isVisible())
      assert.equal(await lookup.textContent(), 'Looked up project decisions')
      assert.equal(await found.textContent(), 'Tomas’s Decision #12 from March says totals stop at zero, and the rest of a refund goes on a credit note. His reason: clients read negative totals as money we owe.')
      assert.equal(await found.locator('.lnk').textContent(), 'Decision #12')
      assert(await found.locator('.lnk').isVisible())
      assert.equal(await askExport.textContent(), 'Should the PDF export do the same?')
      for (const label of ['Approve', 'Reject', 'Defer']) assert.equal(await page.getByText(label, { exact: true }).count(), 0, label)
    }
    await atRest()
    assert.match(await scene.locator('.recs').innerText(), /by Tomas/)
    assert(!/Mira/.test(await scene.locator('.recs').innerText()))
    const stepping = page.locator('#scene-play')
    if (width > 1040) {
      const tall = await scene.evaluate(e => e.getBoundingClientRect().height)
      const stepTo = async state => {
        await stepping.click()
        assert.equal(await scene.getAttribute('data-state'), String(state))
        // The page below never moves while the scene is stepped or played.
        assert.equal(await scene.evaluate(e => e.getBoundingClientRect().height), tall)
      }
      assert.equal(await stepping.textContent(), 'Step through')
      // Tomas's chat answers before the receipt stands, while Decision 5 is still Active.
      await stepTo(0)
      assert(await said.isVisible() && !await took.isVisible())
      assert(!await kept.isVisible() && await old.isVisible() && await oldActive.isVisible() && !await oldReplaced.isVisible())
      for (const part of miraSteps) assert(!await part.isVisible())
      assert.equal(await stepping.textContent(), 'Next step')
      // Recorded at once: receipt and Decision 12 appear together; #5 becomes Replaced.
      await stepTo(1)
      for (const part of [took, kept, old, oldReplaced]) assert(await part.isVisible())
      assert(!await said.isVisible() && !await oldActive.isVisible())
      for (const part of miraSteps) assert(!await part.isVisible())
      // Mira asks. The agent works; it has not looked up or answered yet.
      await stepTo(2)
      assert(await why.isVisible() && await leftNote.isVisible())
      assert(await teammate.getByText('DEV working', { exact: true }).isVisible())
      for (const part of [lookup, answer, yes]) assert(!await part.isVisible())
      assert(await took.isVisible() && await kept.isVisible())
      // The lookup is shown before the answer.
      await stepTo(3)
      assert(await lookup.isVisible() && !await teammate.getByText('DEV working', { exact: true }).isVisible())
      assert(!await answer.isVisible() && !await yes.isVisible())
      await stepTo(4)
      assert(await lookup.isVisible() && await answer.isVisible() && await askExport.isVisible())
      assert(!await yes.isVisible())
      await stepTo(5)
      await atRest()
      assert.equal(await stepping.textContent(), 'Step through')
    } else {
      // Stacked, its three parts are read top to bottom, at rest.
      assert(!await stepping.isVisible())
    }
    // What carries forward: decisions and preferences belong to a person, rules bind everyone.
    const captionWords = await page.locator('#scene-cue').innerText()
    assert.match(captionWords, /A decision steers only its owner’s agents\. Everyone on the project can read its line\./)
    assert(!/approv/i.test(captionWords))
    const tableWords = await page.locator('table.contrast').innerText()
    assert.deepEqual(await page.locator('table.contrast td:first-child').allTextContents(), ['Decision', 'Preference', 'Project rule', 'This chat'])
    for (const phrase of ['Steers only your agents', 'Every member reads the line by your name; any agent can look it up', 'Other people never read it', 'An admin saves it at the top of Decisions', 'not recorded as decisions']) assert(tableWords.includes(phrase), phrase)
    assert(!/approv/i.test(tableWords))
    assert.deepEqual(await page.locator('.dtree .rt').allTextContents(), ['Decision #12 · Totals stop at zero', 'Decision #20 · Refunds on the PDF export'])
    const treeWords = await page.locator('.dtree').innerText()
    assert.match(treeWords, /by Tomas · steers Tomas’s agents/)
    assert.match(treeWords, /by Mira · steers Mira’s agents/)
    assert(!/plan for it/i.test(treeWords))
    assert.equal(await page.getByRole('link', { name: 'Jev, a small decision model from TypeSafe' }).getAttribute('href'), 'help/workspace.html#decisions-and-documents')
    const jevWords = await page.locator('#jev').innerText()
    assert.match(jevWords, /Nobody approves a decision: it is yours and in force at once\./)
    assert.match(jevWords, /judges intent, not wording/)
    assert.match(jevWords, /Undo is your own edit, not an approval\./)
    assert(!/scores each submission|recent feedback|admin approves|in one pass|Private preferences take effect automatically/i.test(jevWords))
    assert.equal(await page.locator('#how-title').textContent(), 'A sprint is done when a separate reviewer passes it, not when the builder says so.')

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
    assert.equal(await page.locator('.will-land').count(), 0)
    assert.equal(await page.evaluate(() => document.getAnimations().length), 0)
    await fits()
    await cta.getByRole('link', { name: 'Install' }).click()
    assert.equal(page.url(), origin + '#install')
    assert.equal(await page.locator('#cmd').textContent(), './scripts/subfloor setup')
    // The word goes back by itself, so the page itself notes it.
    await page.evaluate(() => new MutationObserver(([change]) => window.copied ??= change.target.textContent)
      .observe(document.querySelector('#copy'), { childList: true }))
    await page.getByRole('button', { name: 'Copy' }).click()
    assert.equal(await (await page.waitForFunction(() => window.copied)).jsonValue(), 'Copied')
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
  // With motion allowed each piece plays once when it is scrolled to and can be paused, and what
  // waited below the screen arrives. Stacked on a phone the memory scene stays at rest.
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  const settled = part => part.evaluate(async e => {
    if (!e.classList.contains('landed')) await new Promise(done => new MutationObserver(done).observe(e, { attributes: true }))
    await Promise.all(e.getAnimations({ subtree: true }).map(animation => animation.finished))
  })
  // Notes a played piece at every step (its state, its button, which parts show) and pauses it at `last`.
  const noteUntil = (button, last, parts = []) => page.evaluate(([button, last, parts]) => {
    const play = document.querySelector(button), all = []
    window.noted = undefined
    new MutationObserver((_, watch) => {
      const at = button === '#play' ? document.querySelector('#run-now .say').textContent : document.querySelector('#scene').dataset.state
      all.push([at, play.textContent, ...parts.map(part => document.querySelector(part).checkVisibility({ visibilityProperty: true }))])
      if (at !== last) return
      watch.disconnect()
      play.click()
      window.noted = all
    }).observe(play, { childList: true })
  }, [button, last, parts])
  const notes = async () => (await page.waitForFunction(() => window.noted)).jsonValue()
  // Arrived means fully there and square: the correction ends where the part belongs.
  const square = e => [getComputedStyle(e).opacity, new DOMMatrix(getComputedStyle(e).transform).isIdentity]
  for (const width of [1366, 390]) {
    await page.setViewportSize({ width, height: 820 })
    await page.goto(origin)
    const scene = page.locator('#scene'), replay = page.locator('#scene-play')
    assert.equal(await scene.getAttribute('data-state'), width > 1040 ? '0' : null)
    assert.equal(await page.locator('.will-land').count(), 2)
    if (width > 1040) {
      // The scene waits on its first state until the whole sentence under it is on screen, also
      // on a low screen that shows most of the scene first, and when the sentence only flies past.
      const cue = page.locator('#scene-cue')
      const waits = async () => assert.deepEqual([await scene.getAttribute('data-state'), await replay.textContent()], ['0', 'Play'])
      await page.setViewportSize({ width, height: 500 })
      await cue.evaluate(e => scrollTo(0, scrollY + e.getBoundingClientRect().bottom - innerHeight - 8))
      await page.waitForTimeout(800)
      await waits()
      await cue.evaluate(async e => {
        const frame = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))
        scrollBy(0, 40)
        await frame()
        scrollTo(0, scrollY + e.getBoundingClientRect().bottom + 200)
        await frame()
      })
      await page.waitForTimeout(800)
      await waits()
      await page.setViewportSize({ width, height: 820 })
    }
    // It plays on by itself, so the page itself notes each state and pauses at the second.
    if (width > 1040) await noteUntil('#scene-play', '1', ['#scene-said', '#scene-d12'])
    await scene.evaluate(e => scrollTo(0, scrollY + e.getBoundingClientRect().top - 120))
    if (width > 1040) {
      const [first, second] = await notes()
      assert.deepEqual(first, ['0', 'Pause', true, false])
      assert.deepEqual(second.slice(0, 2), ['1', 'Pause'])
      assert(!await page.locator('#scene-said').isVisible())
      assert.equal(await page.locator('#scene-took .receipt-head').textContent(), 'Decision recorded')
      assert.equal(await replay.textContent(), 'Play')
      // The decision lands a little off and corrects itself into its place in the project.
      const kept = page.locator('#scene-d12')
      await kept.evaluate(e => Promise.all(e.getAnimations().map(animation => animation.finished)))
      assert.deepEqual(await kept.evaluate(square), ['1', true])
      await page.waitForTimeout(3000)
      assert.equal(await scene.getAttribute('data-state'), '1')
    } else {
      await page.waitForTimeout(1500)
      assert.equal(await scene.getAttribute('data-state'), null)
      assert(!await replay.isVisible())
      assert(await page.locator('#scene-took').isVisible())
    }
    await fits()
    // The lead's lines arrive in turn, and the preference receipt follows the request.
    const lines = page.locator('#lines'), learn = page.locator('#learn')
    await lines.scrollIntoViewIfNeeded()
    await settled(lines)
    for (const line of await lines.locator('.pre, h2 span, .post').all()) assert.deepEqual(await line.evaluate(square), ['1', true])
    await learn.scrollIntoViewIfNeeded()
    await settled(learn)
    assert.equal(await learn.locator('.receipt').textContent(), 'Project preference recorded')
    for (const part of await learn.locator('.prompt, .receipt').all()) assert.deepEqual(await part.evaluate(square), ['1', true])
    assert.equal(await page.locator('.will-land:not(.landed)').count(), 0)

    const status = page.locator('#run-now .say'), player = page.locator('#play')
    assert.equal(await status.textContent(), 'Sprint concluded')
    assert.equal(await player.textContent(), 'Play again')
    // It plays on by itself, so the page itself notes each step and pauses at the second.
    await noteUntil('#play', 'DEV working')
    await page.locator('#run-bar').scrollIntoViewIfNeeded()
    assert.deepEqual(await notes(), [['PLN planning', 'Pause'], ['DEV working', 'Pause']])
    assert.equal(await player.textContent(), 'Play')
    await page.waitForTimeout(2400)
    assert.equal(await status.textContent(), 'DEV working')
    await fits()
    await page.evaluate(() => sessionStorage.clear())
  }
  await page.emulateMedia({ reducedMotion: 'reduce' })

  // The star count sits in the header's GitHub link, on the home page and in the docs. With no
  // stars or no answer the header stays exactly as it is without one.
  const github = page.locator('header').getByRole('link', { name: 'GitHub' })
  const header = () => page.evaluate(() => [...document.querySelectorAll('header, header a, header button')].map(e => {
    const { left, top, width, height } = e.getBoundingClientRect()
    return [left, top, width, height].join(' ')
  }))
  const visit = async (path, answer) => {
    stars = answer
    await page.evaluate(() => localStorage.clear())
    const settled = page.waitForEvent(answer ? 'requestfinished' : 'requestfailed', request => request.url() === starsApi)
    await page.goto(origin + path)
    await settled
    await page.waitForTimeout(100)
  }
  const gives = n => ({ json: { stargazers_count: n } })
  for (const [path, widths] of [['index.html', [1366, 1041, 390]], ['help/start.html', [1366, 801, 521, 461, 430, 390]]]) {
    for (const width of widths) {
      await page.setViewportSize({ width, height: 820 })
      await visit(path, gives(0))
      const plain = await header()
      const quiet = async () => {
        assert.equal(await page.locator('.stars').count(), 0)
        assert.equal(await page.locator('header a[href^="https://github.com/"]').getAttribute('aria-label'), null)
        assert.deepEqual(await header(), plain)
      }
      await quiet()
      for (const answer of [{ status: 403, json: { message: 'API rate limit exceeded' } }, { body: 'not JSON' }, null]) {
        await visit(path, answer)
        await quiet()
      }
      for (const [n, text, label] of [[1, '1', 'GitHub, 1 star'], [999, '999', 'GitHub, 999 stars'], [1234, '1.2k', 'GitHub, 1,234 stars'], [123456, '123k', 'GitHub, 123,456 stars']]) {
        await visit(path, gives(n))
        assert.equal(await page.locator('.stars').textContent(), text)
        assert.equal(await page.locator('.stars').count(), 1)
        // One line, as high as before, nothing pushed off the page or onto its neighbour.
        const boxes = (await header()).map(box => box.split(' ').map(Number)), before = plain.map(box => box.split(' ').map(Number))
        assert.deepEqual(boxes.map(box => box[3]), before.map(box => box[3]))
        const row = boxes.slice(1).filter(box => box[2])
        for (const [i, box] of row.entries()) if (i) assert(box[0] >= row[i - 1][0] + row[i - 1][2], path + ' at ' + width)
        await fits()
        assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('header a:not(.brand)')].filter(e => {
          const range = document.createRange()
          range.selectNodeContents(e)
          const lines = [...range.getClientRects()]
          return Math.max(...lines.map(line => line.bottom)) - Math.min(...lines.map(line => line.top)) > 22
        }).map(e => e.textContent)), [], path + ' wraps at ' + width)
        if (await page.locator('.stars').isVisible()) assert.equal(await github.getAttribute('aria-label'), label)
      }
    }
  }
  // Kept for an hour: the next page does not ask again, one after that does.
  await page.setViewportSize({ width: 1366, height: 820 })
  await visit('index.html', gives(12))
  const before = asked
  stars = gives(13)
  await page.goto(origin + 'help/start.html')
  await page.waitForTimeout(200)
  assert.equal(await github.getAttribute('aria-label'), 'GitHub, 12 stars')
  assert.equal(asked, before)
  await page.evaluate(() => localStorage.setItem('sf-stars', JSON.stringify({ n: 12, at: Date.now() - 3600001 })))
  await page.reload()
  await page.locator('.stars', { hasText: '13' }).waitFor()
  assert.equal(await github.getAttribute('aria-label'), 'GitHub, 13 stars')
  assert.equal(asked, before + 1)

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
  console.log('✓ Home arrival once per visit, reduced motion, mark keys, install copy, the memory scene and the sample sprint stepped and played, theme carried into the docs, docs search, the star count and guide zoom at 1366, 1024, 390 and 320 px')
} finally {
  await browser.close()
}
