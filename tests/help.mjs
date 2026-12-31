import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createRequire } from 'node:module'

const base = readFileSync(new URL('../docs/site-url.txt', import.meta.url), 'utf8').trim()
export const githubMarkdown = base.includes('/blob/main/')
export const docsUrl = path => base + (githubMarkdown
  ? path === 'guide/index.html' || path === 'index.html' || path === '' ? 'docs/README.md'
    : path.replace(/^help\/([a-z]+)\.html(?=#|$)/, 'docs/$1.md')
  : path)
export const helpUrl = target => docsUrl('help/' + target)
const version = JSON.parse(readFileSync(new URL('../web/package.json', import.meta.url), 'utf8')).version
const docsDir = process.env.SF_TEST_WEB || fileURLToPath(new URL('../web/dist/' + version, import.meta.url))
const intercepted = new WeakSet()

// Intercept the exact documentation URL in a disposable browser. Pages mode
// exercises the shipped reader. Private GitHub mode exercises only the article
// and navigation contract, independent of GitHub's authentication and UI.
export async function serveDocs(context) {
  if (intercepted.has(context)) return
  await context.route(base + '**', async route => {
    const request = route.request()
    const path = request.url().slice(base.length)
    assert.equal(request.method(), 'GET')
    if (request.isNavigationRequest()) assert(!request.headers().referer)
    if (githubMarkdown) {
      assert.match(path, /^docs\/(admin|delivery|jobs|models|tailscale|workspace|README)\.md$/)
      let article
      if (path === 'docs/README.md') {
        const MarkdownIt = createRequire(new URL('../web/package.json', import.meta.url))('markdown-it')
        const md = new MarkdownIt({ html: false })
        md.renderer.rules.image = (tokens, index) => md.utils.escapeHtml(tokens[index].content)
        article = '<main>' + md.render(readFileSync(new URL('../docs/README.md', import.meta.url), 'utf8')) + '</main>'
      } else {
        const html = readFileSync(resolve(docsDir, path.replace('docs/', 'help/').replace('.md', '.html')), 'utf8')
        article = html.match(/<main\b[\s\S]*?<\/main>/)?.[0]
        assert(article)
      }
      const css = readFileSync(resolve(docsDir, 'help/style.css'), 'utf8')
      await route.fulfill({ contentType: 'text/html', body: '<!doctype html><meta name="referrer" content="no-referrer">' +
        '<meta name="viewport" content="width=device-width, initial-scale=1"><link rel="icon" href="data:,"><style>' + css + '</style>' + article })
      return
    }
    assert.match(path, /^(?:mark\.svg|(?:help|guide)\/[a-zA-Z0-9._/-]+)$/)
    assert(!path.split('/').includes('..'))
    await route.fulfill({ path: resolve(docsDir, path) })
  })
  intercepted.add(context)
}

// An ordinary link opens the hosted page without sharing the workspace URL
// or reloading a draft. The caller can inspect both pages before closing Help.
export async function openHelp(page, link, target) {
  const before = page.url()
  const origin = await page.evaluate(() => performance.timeOrigin)
  await serveDocs(page.context())
  assert.equal(await link.getAttribute('href'), helpUrl(target))
  assert.equal(await link.getAttribute('target'), '_blank')
  assert.equal(await link.getAttribute('rel'), 'noopener noreferrer')
  const [help] = await Promise.all([page.context().waitForEvent('page', { timeout: 7500 }), link.click()])
  help.setDefaultTimeout(7500)
  await help.waitForURL(helpUrl(target))
  await help.locator('main h1').waitFor()
  assert(await help.evaluate(() => window.opener === null && !document.referrer))
  const unexpected = await help.evaluate(allowed => performance.getEntriesByType('resource').map(e => e.name)
    .filter(url => !allowed.includes(url)), githubMarkdown ? [] : [docsUrl('mark.svg'), helpUrl('script.js'), helpUrl('style.css')])
  assert.deepEqual(unexpected, [])
  if (target.includes('#')) await help.locator('main :target').waitFor()
  assert.equal(page.url(), before)
  assert.equal(await page.evaluate(() => performance.timeOrigin), origin)
  return help
}

export async function helpShot(help, name) {
  const overflow = await help.locator('html, body, nav, main, header').evaluateAll(elements =>
    elements.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.tagName))
  assert.deepEqual(overflow, [])
  if (!githubMarkdown && process.env.SF_SCREENSHOTS) await help.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png' })
}

export async function settingsHelp(page) {
  const command = page.getByLabel('Verification command', { exact: true })
  const original = await command.inputValue()
  await command.fill('Keep this edit open')
  const help = await openHelp(page, page.getByRole('link', { name: 'Subfloor help', exact: true }), 'workspace.html')
  if (githubMarkdown) {
    await help.close()
    assert.equal(await command.inputValue(), 'Keep this edit open')
    await command.fill(original)
    console.log('✓ Hosted GitHub Help opens without losing a Settings draft')
    return
  }
  const issues = []
  help.on('pageerror', error => issues.push(error.message))
  const nav = help.getByRole('navigation', { name: 'Help topics' })
  const search = nav.getByRole('searchbox')
  const theme = help.getByRole('button', { name: /light and dark/ })
  await help.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'light' })
  await help.setViewportSize({ width: 1366, height: 850 })
  await helpShot(help, 'help-workspace')
  await theme.click()
  await help.keyboard.press('/')
  assert(await search.evaluate(el => el === document.activeElement))
  await search.fill('missing section')
  await nav.getByText('No matching sections').waitFor()
  await search.press('Escape')
  assert.equal(await search.inputValue(), '')
  await search.fill('background jobs')
  await nav.getByRole('link', { name: 'Background jobs', exact: true }).waitFor()
  await search.fill('other models')
  await search.press('Enter')
  await help.waitForURL(helpUrl('models.html#consult-other-models-during-a-build'))
  await help.locator('html[data-theme=dark] main :target').waitFor()
  await helpShot(help, 'help-models')
  await help.setViewportSize({ width: 390, height: 844 })
  await help.locator('summary').click()
  await search.fill('drive')
  await nav.getByRole('link', { name: 'Live drive', exact: true }).waitFor()
  await helpShot(help, 'help-search-phone')
  await nav.getByRole('link', { name: 'Live drive on dev' }).click()
  await help.waitForURL(helpUrl('delivery.html#live-drive-on-dev'))
  await help.locator('main :target').waitFor()
  assert(!await nav.isVisible())
  await helpShot(help, 'help-delivery-phone')
  await help.locator('main :target ~ p').getByRole('link', { name: 'Admin' }).first().click()
  await help.waitForURL(helpUrl('admin.html#live-drive'))
  await help.setViewportSize({ width: 320, height: 740 })
  await help.locator('main :target').waitFor()
  const code = help.locator('pre').first()
  assert(await code.evaluate(el => el.scrollWidth > el.clientWidth))
  await helpShot(help, 'help-admin-small')
  await help.keyboard.press('/')
  await search.fill('several checks')
  await search.press('Enter')
  await help.waitForURL(helpUrl('admin.html#run-several-checks-on-one-candidate'))
  assert(!await nav.isVisible())
  const target = await help.locator('main :target').boundingBox()
  assert(target.y >= 95 && target.y < 300)
  await help.goBack()
  await help.waitForURL(helpUrl('admin.html#live-drive'))
  assert.deepEqual(issues, [])
  await help.close()
  assert.equal(await command.inputValue(), 'Keep this edit open')
  await command.fill(original)
  console.log('✓ Search, section links, keyboard, themes, history and an open Settings draft at desktop and phone widths')
}
