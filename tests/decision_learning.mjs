// The chat is private. A project admin sees their own proposals here and all proposals in Decisions.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, conversation, mine, defer, member, pref } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const at = query => local + '/?project=' + project + query
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const page = await browser.newPage({ reducedMotion: 'reduce' })
page.setDefaultTimeout(10000)
const issues = []
page.on('pageerror', e => issues.push(e.message))
const button = (where, name) => where.getByRole('button', { name, exact: true })
const record = id => page.locator('#decision-' + id)
const personal = page.locator('#preference-' + pref)
const chat = at('&tab=chats&conversation=' + conversation)
const proposals = page.getByRole('group', { name: 'Proposed decision' })

async function shot(name) {
  const width = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
  assert(width <= 0, name + ' scrolls sideways by ' + width)
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
}

try {
  for (const [theme, width] of [['Light', 1280], ['Dark', 360]]) {
    await page.setViewportSize({ width, height: 840 })
    assert((await page.request.post(local + '/api/preferences', { data: { theme } })).ok())
    await page.goto(chat)
    await page.getByText('Preference logged', { exact: true }).waitFor()
    await proposals.nth(1).waitFor()
    assert.equal(await proposals.count(), 2)
    assert.equal(await page.getByText('Keep tax data private.', { exact: true }).count(), 0)
    await shot('decision-chat-' + theme)
    await button(page, 'Check in').click()
    const panel = page.getByRole('dialog', { name: 'Check in' })
    await panel.waitFor()
    assert.equal(await button(panel, 'Approve').count(), 0)
    await page.keyboard.press('Escape')
    await page.goto(at('&tab=decisions'))
    await record(member).waitFor()
    await personal.waitFor()
    assert.equal(await page.getByRole('button', { name: /New decision|Review decisions|Filing|Supersede|Revise/ }).count(), 0)
    await shot('decision-review-' + theme)
  }
  await page.goto(chat)
  await button(proposals.filter({ hasText: 'Never notify guests.' }), 'Approve').click()
  await page.getByText('Decision logged', { exact: true }).waitFor()
  await button(proposals.filter({ hasText: 'Keep archived invoices searchable.' }), 'Defer').click()
  await page.getByText('Decision deferred', { exact: true }).waitFor()
  await page.reload()
  await page.getByText('Decision deferred', { exact: true }).waitFor()
  assert.equal(await proposals.count(), 0)
  await page.goto(at('&tab=decisions'))
  await button(record(member), 'Approve').click()
  const useful = button(record(member), 'Useful')
  await useful.waitFor()
  assert(await useful.isEnabled())
  await useful.click()
  await record(member).locator('button[aria-pressed=true]').waitFor()
  await button(record(defer), 'Reject').click()
  await record(defer).waitFor({ state: 'detached' })
  await button(record(mine), 'Reject').waitFor()
  await button(personal, 'Useful').click()
  await personal.locator('button:disabled').first().waitFor()
  await button(personal, 'Reject').click()
  await personal.waitFor({ state: 'detached' })
  await page.goto(at('&global=server'))
  await page.getByRole('checkbox', { name: 'Use Jev for decisions and preferences' }).waitFor()
  assert.deepEqual(issues, [])
  console.log('✓ Own chat approvals and deferral, shared review, optional feedback and private receipts at desktop and phone widths.')
} finally {
  await browser.close()
}
