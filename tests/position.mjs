// Run only through integration.py --position-ui on the disposable local host.
import { keepUsual } from './model_field.mjs'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, chat } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []

async function visit(name, theme, viewport, reducedMotion = 'no-preference') {
  const page = await browser.newPage({ viewport, reducedMotion })
  page.setDefaultTimeout(7500)
  page.on('pageerror', e => issues.push(e.message))
  const asked = []
  page.on('request', r => r.url().endsWith('/new-chat') && asked.push(r.postDataJSON()))
  const res = await fetch(local + '/api/preferences', {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ theme }),
  })
  assert.equal(res.status, 200)
  await page.goto(local + '/?tab=chats&project=' + project + '&conversation=' + chat)
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
  await page.getByText('Settle the rounding.').first().waitFor()
  const small = viewport.width < 600
  if (!small) {
    // Browsing is passive even when this role's other seat has no chat.
    const rail = page.locator('.rail')
    for (let n = 0; n < 2; n++) {
      await rail.getByRole('button', { name: /^PLN 1/ }).click()
      await page.getByText('No chats with PLN 1 yet.').waitFor()
      await rail.getByRole('button', { name: /^DEV 1/ }).click()
      await page.getByText('Settle the rounding.').first().waitFor()
    }
    assert.deepEqual(asked, [])
  }
  let open = page.getByRole('button', { name: 'New chat', exact: true }).filter({ visible: true })
  if (!await open.count()) {
    // On a phone the list, with its New chat, is behind the chat.
    await page.getByRole('button', { name: /^(All chats|Chats|Back)/ }).filter({ visible: true }).first().click()
    open = page.getByRole('button', { name: 'New chat', exact: true }).filter({ visible: true })
  }
  await open.first().click()
  await keepUsual(page)
  const start = Date.now()
  const box = page.locator('.composer textarea')
  await box.waitFor()
  // Typing works while the slabs still move.
  await box.fill('continue')
  assert.ok(Date.now() - start < 1500, 'the new chat was held up')
  assert.equal(await box.inputValue(), 'continue')
  await box.fill('')
  const shots = reducedMotion === 'reduce' ? [0, 600] : [0, 350, 700, 1050, 1400, 1700, 2300]
  for (const at of shots) {
    const wait = start + at - Date.now()
    if (wait > 0) await page.waitForTimeout(wait)
    if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/${name}-${String(at).padStart(4, '0')}.png` })
  }
  const mark = page.locator('.handover')
  if (!small) {
    await mark.waitFor()
    const rest = await mark.locator('g').first().innerHTML()
    await page.waitForTimeout(300)
    assert.equal(await mark.locator('g').first().innerHTML(), rest, 'it comes to rest')
  }
  assert.deepEqual(asked, [{ role: 'DEV', lane: 1 }])
  // Opened again without New chat, it is the still mark.
  await page.reload()
  await page.locator('.composer textarea').waitFor()
  assert.equal(await page.locator('.handover').count(), 0)
  await page.close()
}

try {
  await visit('light', 'Light', { width: 1440, height: 900 })
  await visit('dark', 'Dark', { width: 1440, height: 900 })
  await visit('phone-light', 'Light', { width: 390, height: 844 })
  await visit('phone-dark', 'Dark', { width: 390, height: 844 })
  await visit('still', 'Light', { width: 1440, height: 900 }, 'reduce')
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
