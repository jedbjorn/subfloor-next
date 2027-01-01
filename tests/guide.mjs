// node tests/guide.mjs checks the offline file and all guide assets Vite emits.
// No host is needed. The synthetic server intercepts every browser request.
import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { buildGuide } from '../scripts/feature-guide.mjs'
import { launch } from './page.mjs'

const file = name => new URL('../' + name, import.meta.url)
const read = name => readFileSync(file(name), 'utf8')
const doc = file('docs/feature-guide.html')
const offline = readFileSync(doc, 'utf8')
assert.ok(offline === buildGuide({ standalone: true }).html, 'Regenerate with node scripts/feature-guide.mjs')
const {html, script, previews} = buildGuide()
const used = new Set()
const rebuilt = html
  .replace('<script src="script.js"></script>', () => `<script>${script}</script>`)
  .replace("img-src 'self' data:;", 'img-src data:;')
  .replace(/data-src="(preview\/[\w-]+\.png)"/g, (_, path) => {
    used.add(path)
    const bytes = previews.get(path)
    assert.ok(bytes?.equals(readFileSync(file('docs/' + path))), path)
    return `src="data:image/png;base64,${bytes.toString('base64')}"`
  })
assert.deepEqual(used, new Set(previews.keys()))
assert.ok(used.size && offline === rebuilt, 'Served assets must reconstruct the complete offline guide')
const expected = read('docs/requirements.md').split('\n')
  .filter(line => /^\| [A-Z]+\d+ \|/.test(line))
  // A reader sees bold and code, not their Markdown marks.
  .map(line => line.slice(1, -1).split('|').map(cell => cell.trim().replace(/\*\*|`/g, '')))
const browser = await launch()
const issues = []
const page = await browser.newPage({viewport: {width:1366, height:850}, colorScheme:'light'})
page.setDefaultTimeout(4000)
page.context().on('weberror', e => issues.push(e.error().message))
page.context().on('console', e => { if (e.type() === 'error') issues.push(e.text()) })
const at = selector => page.locator(selector)
const server = 'https://guide.invalid/guide/'
const requested = []
let failOnce
const policy = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'"
await page.context().route('**/*', route => {
  const url = route.request().url()
  if (url === doc.href) return route.continue()
  if (url === server || url === server + 'index.html') return route.fulfill({ contentType:'text/html', body:html, headers:{'Content-Security-Policy':policy} })
  if (url === server + 'script.js') return route.fulfill({ contentType:'text/javascript', body:script })
  const path = url.startsWith(server) && url.slice(server.length)
  if (previews.has(path)) {
    requested.push(path)
    const body = path === failOnce ? Buffer.alloc(0) : previews.get(path)
    if (path === failOnce) failOnce = undefined
    return route.fulfill({contentType:'image/png', body})
  }
  issues.push('Unexpected request ' + url.slice(0,120))
  return route.abort()
})
const shot = async (name, tab = page) => {
  if (!process.env.SF_SCREENSHOTS) return
  await tab.mouse.move(1,1)
  await tab.screenshot({path:process.env.SF_SCREENSHOTS + '/guide-' + name + '.png'})
}
const fits = async () => assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
const rendered = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
async function lazyImages() {
  requested.length = 0
  await page.setViewportSize({width:390,height:844})
  await page.goto(server)
  await rendered()
  const first = at('figure').first()
  const images = await first.locator('.shot img').evaluateAll(imgs => imgs.map(img => img.dataset.src))
  assert(requested.every(path => path === images[0]), 'Startup fetched another gallery or a hidden image')
  const initial = Buffer.byteLength(html) + Buffer.byteLength(script) + requested.reduce((n, path) => n + previews.get(path).length, 0)
  assert(initial < Buffer.byteLength(offline) / 5)
  console.log(`✓ Phone startup · ${initial} bytes · ${requested.length} of ${previews.size} screenshots`)

  await first.scrollIntoViewIfNeeded()
  await page.waitForFunction(() => document.querySelector('.shot img').naturalWidth > 0)
  assert(requested.includes(images[0]) && !requested.includes(images[1]))
  failOnce = images[1]
  await first.locator('figcaption button').nth(1).press('Enter')
  await first.locator('.failed').waitFor()
  await shot('phone-retry')
  await first.getByRole('button', {name:/^Image unavailable. Retry/}).press('Enter')
  const selected = first.locator('.shot:not([hidden])')
  await selected.locator('img').evaluate(image => image.decode())
  await selected.press('Enter')
  await at('dialog[open] img').evaluate(image => image.decode())
  assert.equal(await at('dialog img').getAttribute('src'), server + images[1])
  await at('#zoom').click()
  await page.keyboard.press('Escape')
  await at('dialog').waitFor({state:'hidden'})

  // Avoid counting requests from the previous page when its viewport changes.
  await page.goto('about:blank')
  requested.length = 0
  await page.setViewportSize({width:1366,height:850})
  await page.goto(server + 'index.html#track-progress')
  const target = at('#track-progress .shot:not([hidden]) img')
  await page.waitForFunction(() => document.querySelector('#track-progress .shot img').naturalWidth > 0)
  assert(requested.includes(await target.getAttribute('data-src')))
  // The pictures in view and within 160px of it.
  assert(!requested.includes(images[0]) && requested.length <= 4, 'A workflow link fetched unrelated images')
  await shot('served-progress')
  await at('.bar nav a[href="#checklist"]').click()
  const active = await at('.shot:not([hidden]) img').evaluateAll(imgs => imgs.map(img => img.dataset.src))
  const expected = new Set([...requested, ...active])
  await page.evaluate(() => {
    window.print = () => {
      window.ready = [...document.querySelectorAll('.shot:not([hidden]) img')].every(img => img.complete && img.naturalWidth)
    }
  })
  await at('#print').click()
  await page.waitForFunction(() => window.ready)
  assert.deepEqual(new Set(requested), expected, 'Print should only fetch selected images')
}
const belowFilters = async selector => assert(await at(selector).evaluate(target => {
  const filters = target.closest('.page').querySelector('.filters')
  const top = target.getBoundingClientRect().top
  return top >= filters.getBoundingClientRect().bottom && top < innerHeight
}), selector + ' should be in view below the sticky controls')
async function examples(phone = false) {
  const target = phone ? '.workflow' : '.examples'
  const prefix = phone ? 'phone-' : ''
  for (const key of ['sprint-sample', 'thinking']) {
    const example = at(target + ' [data-example="' + key + '"]')
    const trigger = example.locator('.preview')
    const [tab] = await Promise.all([
      page.context().waitForEvent('page', {timeout:4000}),
      phone ? trigger.click() : trigger.press('Enter')
    ])
    tab.setDefaultTimeout(4000)
    if (phone) {
      await tab.setViewportSize({width:390,height:844})
      await tab.emulateMedia({reducedMotion:'reduce'})
    }
    await tab.waitForLoadState()
    assert.equal(tab.url(), await trigger.getAttribute('href'))
    assert.match(tab.url(), /^blob:/)
    assert(await tab.evaluate(() => !window.opener && document.documentElement.scrollWidth <= innerWidth))
    assert.equal(await tab.locator('script').count(), 0)
    if (key === 'sprint-sample') {
      assert.equal(await tab.locator('article img').count(), 2)
      assert(await tab.locator('article img').evaluateAll(imgs => imgs.every(img => img.naturalWidth > 320)))
      await shot(prefix + 'report', tab)
      await tab.getByRole('link', {name:'Live drive passed'}).click()
      await tab.locator('#drive-2:target').waitFor()
      await tab.locator('#drive-2 a').click()
      await tab.locator('#round-2:target').waitFor()
    } else {
      if (phone) {
        assert(await tab.getByText('Reduced motion').isVisible())
        assert.equal(await tab.locator('.plate').first().evaluate(el => getComputedStyle(el).animationName), 'none')
      } else {
        await tab.getByLabel('Pause motion').check()
        assert.equal(await tab.locator('.plate').first().evaluate(el => getComputedStyle(el).animationPlayState), 'paused')
      }
      await tab.getByLabel('Drive').check()
      await tab.getByText('Live drive', {exact:true}).waitFor()
      await tab.getByLabel('Review').check()
      await tab.getByText('REV reviewing', {exact:true}).waitFor()
      await shot(prefix + 'thinking', tab)
    }
    await tab.close()
    const [download] = await Promise.all([page.waitForEvent('download'), example.locator('.save').click()])
    assert.equal(download.suggestedFilename(), key + '.html')
    assert(readFileSync(await download.path()).equals(readFileSync(file('docs/' + key + '.html'))))
    await download.delete()
  }
}
try {
  await page.goto(doc.href)
  assert.equal(await at('.page:visible').count(), 1)
  assert.deepEqual(await at('article').evaluateAll(rows => rows.map(row => [
    row.id, row.dataset.status, ...Array.from(row.querySelectorAll('h3, p'), el => el.textContent)
  ])), expected)
  // Every current capability must link back to its illustrated steps.
  assert.deepEqual(await page.evaluate(() => Array.from(document.querySelectorAll('article'))
    .filter(row => ['Available', 'Partial'].includes(row.dataset.status))
    .filter(row => {
      const links = Array.from(row.querySelectorAll('.paths a'))
      const steps = Array.from(document.querySelectorAll('.workflow'))
        .filter(workflow => workflow.querySelector('.checks [href="#' + row.id + '"]'))
      return !links.length || links.length !== steps.length ||
        links.some((link,i) => link.hash !== '#' + steps[i].id)
    }).map(row => row.id)), [])
  assert.deepEqual(await page.evaluate(() => Array.from(document.querySelectorAll('a[href^="#"]'), a => a.hash)
    .filter(hash => !document.getElementById(hash.slice(1)))), [])
  assert(await page.evaluate(() => {
    const ids = [...document.querySelectorAll('[id]')].map(el => el.id)
    return ids.length === new Set(ids).size
  }))
  assert(await at('figure img').evaluateAll(images => images.length > 0 && images.every(img => img.complete && img.naturalWidth >= 320)))
  await shot('workflows')
  await examples()
  await at('.bar nav a[href="#guide"]').click()
  await at('figure').first().getByRole('button', {name:'First chat'}).click()
  await page.getByRole('button',{name:'Enlarge First chat'}).click()
  await at('dialog[open]').waitFor()
  await at('#zoom').click()
  assert(await at('dialog .actual').isVisible())
  await page.keyboard.press('Escape')
  await at('dialog').waitFor({state:'hidden'})
  await at('.summary a[href="#status-Retired"]').click()
  await at('#checklist').waitFor()
  assert.equal(await at('article:visible').count(), expected.filter(row => row[1] === 'Retired').length)
  await at('#checklist input').fill('W07')
  assert(await at('#checklist .empty').isVisible())
  await at('#checklist .reset').click()
  assert.equal(await at('article:visible').count(), expected.length)
  await at('#checklist .filters select').selectOption({label:'Open'})
  assert.equal(await at('article:visible').count(), expected.filter(row => row[1] === 'Open').length)
  await page.goto(doc.href + '#W07')
  await at('#W07').waitFor()
  await belowFilters('#W07')
  await at('header a[href="#guide"]').first().click()
  await at('#guide').waitFor()
  await page.keyboard.press('/')
  assert(await at('#checklist input').evaluate(el => el === document.activeElement))
  await page.keyboard.type('w07')
  assert.equal(await at('article:visible').count(), 1)
  await at('#checklist .reset').click()
  await at('.bar nav a[href="#checklist"]').click()
  await shot('checklist')
  await at('#theme').click()
  assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme), 'dark')
  await page.emulateMedia({media:'print'})
  assert.equal(await at('article:visible').count(), expected.length)
  await page.emulateMedia({media:'screen'})
  await at('.bar nav a[href="#guide"]').click()
  await at('.contents a[href="#manage-models-and-usage"]').click()
  await shot('presets')
  await at('.contents a[href="#track-progress"]').click()
  await shot('progress')
  await at('.contents a[href="#read-the-sprint-report"]').click()
  await shot('review')
  await at('#read-the-sprint-report a[href="#V19"]').click()
  await at('#V19:target').waitFor()
  await at('#V19 .paths summary').press('Enter')
  await at('#V19 .paths a[href="#read-the-sprint-report"]').press('Enter')
  await at('#read-the-sprint-report:target').waitFor()
  await at('#read-the-sprint-report a[href="#V18"]').click()
  await at('#V18 .paths a').click()
  await at('#read-the-sprint-report:target').waitFor()

  await page.goto(server + 'index.html#W07')
  await at('#checklist input').waitFor()
  for (const width of [390,320,768,968]) {
    await page.setViewportSize({width,height:844})
    await fits()
    if (width === 390) assert.deepEqual(requested, [], 'The checklist loaded screenshots')
    await at('.bar nav a[href="#guide"]').click()
    await fits()
    if (width === 390) {
      await at('#guide').waitFor()
      await shot('phone-home')
      await page.emulateMedia({reducedMotion:'reduce'})
      await examples(true)
      await at('.bar nav a[href="#guide"]').click()
    }
    if (width <= 390) {
      await at('#guide .jump').selectOption('steer-from-your-phone')
      await at('#steer-from-your-phone:target').waitFor()
      if (width === 390) await shot('phone-workflows')
      await page.getByRole('button',{name:'Enlarge Phone',exact:true}).click()
      await at('dialog[open]').waitFor()
      await at('#close').click()
    }
    await at('#find').click()
    await at('#checklist input').fill('W07')
    await fits()
    if (width === 390) await shot('phone-checklist')
    await at('#checklist .reset').click()
    await at('a[href="#W07"]:visible').click()
    await at('#W07:target').waitFor()
    await belowFilters('#W07')
  }
  for (const width of [320, 1366]) {
    await page.setViewportSize({width,height:850})
    await page.goto(server + 'index.html#use-the-linux-tray')
    const tray = at('#use-the-linux-tray figure')
    const current = tray.locator('.shot:not([hidden])')
    for (const name of ['Regular app on KDE', 'Tray needs attention', 'Waiting for an answer']) {
      await tray.getByRole('button', {name, exact:true}).click()
      await current.locator('img').evaluate(image => image.decode())
      assert(await current.evaluate(button => {
        const image = button.querySelector('img').getBoundingClientRect()
        const zoom = button.querySelector('span').getBoundingClientRect()
        return zoom.left >= image.right && zoom.right <= innerWidth
      }), 'Zoom button covers a tray count or falls outside the page')
      await fits()
    }
    await current.locator('span').click()
    await at('dialog[open] img').evaluate(image => image.decode())
    assert.equal(await at('#caption').textContent(), 'Waiting for an answer')
    await at('#close').click()
  }
  await lazyImages()
  assert.deepEqual(issues, [])
  console.log(`✓ Guide · ${expected.length} requirements · offline and CSP · desktop, phone and print`)
} finally {
  await browser.close()
}
