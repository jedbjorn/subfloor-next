// Run only through integration.py --decision-learning on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, conversation, noted } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const at = query => local + '/?project=' + project + query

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
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
}
// Nothing may stick out of the box it sits in.
async function contained(box, inner) {
  const outer = await box.boundingBox()
  for (const one of await inner.all()) {
    const b = await one.boundingBox()
    assert(b.x + b.width <= outer.x + outer.width + 1, 'sticks out: ' + await one.innerText())
  }
}
async function theme(value) {
  assert((await page.request.post(local + '/api/preferences', { data: { theme: value } })).ok())
}
const panel = () => page.getByRole('dialog', { name: 'Check in' })
const noNumbers = async where => assert(!/\d%/.test(await where.innerText()), 'percentages before details')

try {
  for (const [look, size] of [['Light', 'wide'], ['Dark', 'wide'], ['Light', 'phone'], ['Dark', 'phone']]) {
    const name = look.toLowerCase() + '-' + size
    await page.setViewportSize(size === 'phone' ? { width: 390, height: 844 } : { width: 1280, height: 900 })
    await theme(look)
    await page.goto(at('&tab=chats&conversation=' + conversation))
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, look)
    await page.getByRole('button', { name: /^Undo Decision/ }).waitFor()
    assert.equal(await page.getByRole('button', { name: /^Accept Decision/ }).count(), 2)
    await page.getByText('You said: “every report opens on the summary”').waitFor()
    await noNumbers(page.locator('body'))
    const receipts = page.getByRole('group', { name: 'Records changed' }).first()
    await contained(receipts, receipts.locator('button'))
    await page.getByRole('button', { name: /^Accept Decision/ }).first().scrollIntoViewIfNeeded()
    await shot('chat-' + name)

    await page.getByRole('button', { name: 'Check in' }).click()
    await panel().getByRole('button', { name: /^Accept Decision/ }).first().waitFor()
    await noNumbers(panel())
    await shot('checkin-' + name)
    await page.keyboard.press('Escape')
    await panel().waitFor({ state: 'detached' })

    await page.goto(at('&tab=decisions'))
    await page.getByText(/^Noted without asking: \d+ of \d+ · \d+ undone/).waitFor()
    await noNumbers(page.locator('main'))
    const card = page.getByRole('article').filter({ hasText: 'Amounts show two decimals' })
    await card.getByText('Details').click()
    await card.getByText(/^Jev: 96% a lasting decision, \d+% that all of it is right\.$/).waitFor()
    await shot('decisions-' + name)

    await page.goto(at('&global=server'))
    const settings = page.getByRole('region', { name: 'Decisions' })
    await settings.getByText('Project decisions and the chat around them go to TypeSafe.').waitFor()
    await settings.getByText('Key refused').waitFor()
    await settings.scrollIntoViewIfNeeded()
    await shot('settings-' + name)
  }

  // Revise starts a reply about that decision; nothing is sent.
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.goto(at('&tab=chats&conversation=' + conversation))
  await page.getByRole('button', { name: /^Revise Decision/ }).first().click()
  assert.match(await page.getByRole('textbox', { name: /message/i }).first().inputValue(), /^Decision #\d+ · .+: $/)
  // Accept, dismiss and undo, each one tap.
  await page.getByRole('button', { name: /^Accept Decision/ }).first().click()
  await page.getByText('Accepted', { exact: true }).waitFor()
  await page.getByRole('button', { name: 'Undo Decision #' + noted }).click()
  await page.getByText('Undone', { exact: true }).waitFor()
  await shot('chat-answered')
  await page.getByRole('button', { name: 'Check in' }).click()
  await panel().getByRole('button', { name: /^Dismiss Decision/ }).first().click()
  await panel().getByText('Every report starts with the summary').waitFor({ state: 'detached' })
  await page.keyboard.press('Escape')
  await page.goto(at('&tab=decisions'))
  await page.getByRole('combobox').filter({ hasText: 'Undone' }).selectOption('undone')
  await page.getByRole('heading', { name: 'Decision #' + noted }).waitFor()
  await shot('undone')
  assert.deepEqual(issues, [])
  console.log('✓ Chat, Check in, Decisions and Settings in light, dark and phone; accept, dismiss, revise and undo in one tap')
} catch (e) {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/failed.png' })
  throw e
} finally {
  await browser.close()
}
