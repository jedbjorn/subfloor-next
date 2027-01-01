// Run only through integration.py --teammates-ui on the disposable local host.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const ids = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const at = query => local + '/?project=' + ids.project + query

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, reducedMotion: 'reduce' })
page.setDefaultTimeout(10000)
page.on('pageerror', e => issues.push(e.message))

async function shot(name) {
  const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
  assert(wide <= 0, name + ' scrolls sideways by ' + wide)
  const text = await page.locator('body').innerText()
  assert(!ids.private.some(word => text.includes(word)), name + ' shows private words')
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
}
const team = () => page.getByRole('region', { name: 'In progress by teammates' })

try {
  for (const [look, size] of [['Light', 'wide'], ['Dark', 'wide'], ['Light', 'phone'], ['Dark', 'phone']]) {
    const name = look.toLowerCase() + '-' + size
    await page.setViewportSize(size === 'phone' ? { width: 390, height: 844 } : { width: 1280, height: 900 })
    assert((await page.request.post(local + '/api/preferences', { data: { theme: look } })).ok())
    await page.goto(at('&tab=roadmap'))
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, look)
    await team().waitFor()
    assert.equal(await team().getByRole('listitem').count(), 10)
    await team().getByText(/^Quick fix · Feature #\d+ · Sign in · Building · started /).waitFor()
    await team().getByText(/^Quick fix · Waiting on them · started /).waitFor()
    await shot('roadmap-' + name)

    await page.goto(at('&tab=roadmap&feature=' + ids.signin))
    await page.getByText(new RegExp('^Changed by ' + ids.user + ' · ')).waitFor()
    await team().last().getByText(/^Quick fix · Building · started /).waitFor()
    await shot('feature-' + name)

    await page.goto(at('&tab=roadmap&stream=' + ids.stream))
    await page.getByText('Added by ' + ids.owner).waitFor()
    assert.equal(await team().getByRole('listitem').count(), 6)
    await shot('stream-' + name)

    await page.goto(at('&tab=flags'))
    await page.getByRole('button', { name: /^For agents/ }).click()
    await page.getByText(ids.user, { exact: true }).first().waitFor()
    await shot('flags-' + name)

    await page.goto(at('&tab=docs&doc=' + ids.draft))
    await page.getByText(new RegExp('^' + ids.user + ' via PLN · ')).waitFor()
    await shot('document-' + name)
    await page.getByRole('button', { name: /History/ }).first().click()
    await page.getByRole('dialog', { name: 'History' }).getByText(ids.user, { exact: true }).waitFor()
    await controls(page)
    await shot('history-' + name)

    await page.goto(at('&tab=decisions'))
    // A teammate's decision carries their name and is read-only: nothing opens, edits or retires it,
    // and nobody accepted it. The reader's own opens.
    const theirs = page.getByRole('region', { name: 'Teammates’ decisions', exact: true }).locator('article').filter({ hasText: 'Sessions last a week' })
    await theirs.getByText(ids.user, { exact: true }).waitFor()
    assert.equal(await theirs.getByRole('button').count(), 0)
    assert.equal(await page.getByText('What you said').count(), 0)
    await page.getByRole('region', { name: 'My decisions', exact: true }).getByRole('button', { name: 'Open', exact: true }).first().waitFor()
    assert.equal(await page.getByText('accepted by').count(), 0)
    assert.equal(await page.getByRole('button', { name: /^(Approve|Reject|Defer|Useful)$/ }).count(), 0)
    await shot('decisions-' + name)
  }
  // A row opens its feature.
  await page.goto(at('&tab=roadmap'))
  await team().getByRole('button', { name: /Sign in/ }).first().click()
  await page.getByText(new RegExp('^Changed by ' + ids.user + ' · ')).waitFor()
  assert.deepEqual(issues, [])
  console.log('✓ The pages name who decided, who changed a record and what teammates work on, light, dark and on a phone')
} finally {
  await browser.close()
}
