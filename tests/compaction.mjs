// Run only through integration.py --compaction-ui on the disposable local host.
import { keepUsual } from './model_field.mjs'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, chats } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
async function api(path, body) {
  const res = await fetch(local + '/api/' + path, body && {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body),
  })
  const data = await res.json()
  assert.equal(res.status, 200, path + ' · ' + (data.error || res.status))
  return data
}

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
page.setDefaultTimeout(7500)
page.on('pageerror', e => issues.push(e.message))
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const line = page.getByLabel('Chat status', { exact: true })
const notice = page.locator('.composer .cache')
const shot = async name => {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
}
const theme = async theme => {
  await api('preferences', { theme })
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
}
async function open(cid) {
  await page.goto(local + '/?tab=chats&project=' + project + '&conversation=' + cid)
  await line.waitFor()
}

try {
  // Small chat: time, size against the limit, total; no Compact, no notice.
  await open(chats.small)
  assert.match(await line.innerText(), /just now|min ago/)
  await line.getByText('20k of 500k', { exact: true }).waitFor()
  await line.getByText(/ used$/).waitFor()
  assert.equal(await button('Compact', line).count(), 0)
  assert.equal(await notice.count(), 0)
  const time = line.locator('time')
  assert.match(await time.getAttribute('title'), /\d/)
  // Each turn carries its own size.
  await page.locator('.transcript, main').getByText('20k context', { exact: true }).first().waitFor()

  // Large warm chat: Compact offered, no notice.
  await open(chats.warm)
  await line.getByText('184k of 500k', { exact: true }).waitFor()
  await button('Compact', line).waitFor()
  assert.equal(await notice.count(), 0)

  // Near expiry: the notice, with its cost, and three choices.
  await open(chats.near)
  await notice.getByText(/Cache expires in \d+ min\. After that, your next message is an uncached read of 230k tokens\./).waitFor()
  for (const name of ['Compact now', 'Continue here', 'New chat']) await button(name, notice).waitFor()
  await button('Continue here', notice).click()
  await notice.waitFor({ state: 'hidden' })

  // Cold: the notice says so; New chat opens a fresh draft; Compact now runs.
  await open(chats.cold)
  await notice.getByText('Cache expired. Your next message is an uncached read of 310k tokens.', { exact: true }).waitFor()
  await button('New chat', notice).click()
  await keepUsual(page)
  await page.waitForFunction(() => !new URL(location.href).searchParams.get('conversation'))
  assert.equal(await line.count(), 0)
  await open(chats.cold)

  // Transcript marker after a compaction, with sizes and cause.
  await open(chats.marked)
  const marker = page.getByRole('note').filter({ hasText: 'Compacted · 412k → 12k · Manual' })
  await marker.waitFor()
  await line.getByText('38k of 500k', { exact: true }).waitFor()

  for (const mode of ['Light', 'Dark']) {
    await theme(mode)
    for (const [view, width, height] of [['desktop', 1440, 900], ['phone', 390, 844]]) {
      await page.setViewportSize({ width, height })
      for (const name of ['small', 'warm', 'near', 'cold', 'marked']) {
        await open(chats[name])
        if (name === 'near' || name === 'cold') await notice.waitFor()
        if (name === 'marked') await marker.waitFor()
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth + 1)
        assert(!overflow, `${name} overflows on ${view}`)
        await shot(`${name}-${mode.toLowerCase()}-${view}`)
      }
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 })

  // Compact now on the cold chat queues a manual compaction.
  await open(chats.cold)
  await button('Compact now', notice).click()
  await line.getByText(/Compacting…|12k of 500k/).waitFor()
  await page.getByRole('note').filter({ hasText: 'Compacted · 310k → 12k · Manual' }).waitFor({ timeout: 30000 })
  assert.deepEqual(issues, [])
  console.log('✓ Status line, notice choices and markers, light and dark, desktop and phone')
} finally {
  await browser.close()
}
