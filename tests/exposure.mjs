// Run only through integration.py --exposure on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, json] = process.argv.slice(2)
const { project, entry, length } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, reducedMotion: 'reduce' })
page.setDefaultTimeout(10000)
page.on('pageerror', e => issues.push(e.message))

async function shot(name) {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/exposure-' + name + '.png', animations: 'disabled' })
}
async function theme(value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
const panel = () => page.getByRole('dialog', { name: 'Check in' })
const section = () => panel().getByRole('region', { name: 'Exposed secrets' })
const history = () => panel().getByRole('region', { name: 'Secret warning history' })
const historyLink = () => panel().getByRole('button', { name: 'History', exact: true })
async function checkIn() {
  await page.getByRole('button', { name: 'Check in' }).click()
  await historyLink().waitFor()
}

try {
  await page.goto(local + '/?project=' + project)
  for (const [look, size] of [['Light', 'wide'], ['Dark', 'wide'], ['Dark', 'phone']]) {
    if (size === 'phone') await page.setViewportSize({ width: 390, height: 844 })
    await theme(look)
    if (phase === 'open') {
      // The red count in the header opens Check in.
      await page.locator('header .tools').getByText(/need(s)? attention now/).first().waitFor({ state: 'attached' })
    }
    await checkIn()
    const cards = section().locator('article')
    if (phase === 'open') {
      await section().getByText('Key exposed to an agent. Rotate ' + entry + '.').waitFor()
      await section().getByText(/^Possible GitHub token seen in chat .+ \(written by the agent\)\.$/).first().waitFor()
      assert((await cards.count()) >= 5)
      assert.equal(await section().getByRole('button', { name: 'Dismiss' }).count(), await cards.count())
    } else {
      assert.equal(await section().count(), 0)
      assert.equal(await history().count(), 0)
      await historyLink().click()
      const rotated = history().locator('article', { hasText: 'Closed by rotation' })
      await rotated.getByText('Closed by rotation').waitFor()
      assert.equal(await rotated.getByRole('button', { name: 'Reopen' }).count(), 0)
      const handled = history().locator('article', { hasText: 'Key exposed to an agent: Check key.' })
      await handled.getByText('Handled by local', { exact: false }).waitFor()
      assert(await handled.locator('.actions time').getAttribute('datetime'))
    }
    if (phase === 'open') await cards.filter({ hasText: 'Delete the old key at' }).scrollIntoViewIfNeeded()
    await shot(phase + '-' + look.toLowerCase() + '-' + size)
    await page.keyboard.press('Escape')
    await panel().waitFor({ state: 'detached' })
  }
  if (phase === 'open') {
    // Rotate goes straight to that entry's Rotate in the vault.
    await page.setViewportSize({ width: 1280, height: 900 })
    await checkIn()
    // View opens the flagged line in the card, from the keyboard. No value reaches the page.
    const job = section().locator('article', { hasText: 'Possible password' })
    await job.getByRole('button', { name: 'View', exact: true }).focus()
    await page.keyboard.press('Enter')
    await job.locator('mark').getByText(length + ' characters').waitFor()
    assert.match(await job.locator('pre').textContent(), /^…\njob_token=/)
    for (const name of ['Open in chat', 'Open vault', 'Not a secret', 'Dismiss']) await job.getByRole('button', { name }).waitFor()
    for (const width of [1366, 390]) {
      await page.setViewportSize({ width, height: 844 })
      await job.scrollIntoViewIfNeeded()
      assert(await job.evaluate(el => el.scrollWidth <= el.clientWidth), 'the opened card fits at ' + width)
      await shot('view-' + width)
    }
    await page.setViewportSize({ width: 1280, height: 900 })
    await job.getByRole('button', { name: 'Open in chat' }).focus()
    await page.keyboard.press('Enter')
    await panel().waitFor({ state: 'detached' })
    await page.waitForURL(/conversation=.+turn=|turn=.+conversation=/)
    await page.goto(local + '/?project=' + project)
    await checkIn()
    const card = section().locator('article', { hasText: 'Rotate ' + entry + '.' })
    // The old key has to go at the provider too: its page, in a new tab.
    await card.getByText('Delete the old key at OpenAI too.').waitFor()
    assert.deepEqual(await card.getByRole('link', { name: 'OpenAI' }).evaluate(a => [a.href, a.target, a.rel]),
      ['https://platform.openai.com/api-keys', '_blank', 'noopener noreferrer'])
    await card.getByRole('button', { name: 'Rotate' }).click()
    const dialog = page.getByRole('dialog', { name: 'Rotate ' + entry })
    await dialog.waitFor()
    assert.match(page.url(), /global=vault/)
    await shot('rotate-dialog')
    await page.keyboard.press('Escape')
    await dialog.waitFor({ state: 'detached' })
    // Keep this drawer open while the fixture rotates from a different client.
    await page.goto(local + '/?project=' + project)
    await checkIn()
    await card.waitFor()
    const remaining = await section().locator('article').count() - 1
    const header = page.locator('header .tools')
    const before = parseInt(await header.getByText(/^\d+ needs? attention now$/).textContent(), 10)
    await historyLink().click()
    console.log('watching-rotation')
    const closed = history().locator('article', { hasText: 'Key exposed to an agent: ' + entry + '.' })
    await closed.getByText('Closed by rotation').waitFor({ timeout: 5000 })
    await card.waitFor({ state: 'detached' })
    if (remaining) await section().getByRole('heading', { name: 'Exposed secrets ' + remaining, exact: true }).waitFor()
    else assert.equal(await section().count(), 0)
    assert.equal(await closed.getByRole('button', { name: 'Reopen' }).count(), 0)
    if (before === 1) await header.locator('[data-count="blocked"]').waitFor({ state: 'detached', timeout: 5000 })
    else await header.getByText((before - 1) + (before === 2 ? ' needs attention now' : ' need attention now'),
      { exact: true }).waitFor({ state: 'attached', timeout: 5000 })
  } else {
    await checkIn()
    await historyLink().click()
    const handled = history().locator('article', { hasText: 'Key exposed to an agent: Check key.' })
    await handled.getByRole('button', { name: 'Reopen' }).click()
    await handled.waitFor({ state: 'detached' })
    await section().getByRole('heading', { name: 'Exposed secrets 1' }).waitFor()
    const reopened = section().locator('article', { hasText: 'Rotate Check key.' })
    // Its lines went when it was handled, as an older warning never had any.
    await reopened.getByRole('button', { name: 'View', exact: true }).click()
    await reopened.getByText('The passage was not kept.').waitFor()
    await reopened.getByRole('button', { name: 'Dismiss' }).click()
    await section().waitFor({ state: 'detached' })
    await history().locator('article').first().getByText('Key exposed to an agent: Check key.').waitFor()
    await history().getByRole('button', { name: /^\d+ match(es)?$/ }).click()
    await history().getByText(/command output · check · Run/).first().waitFor()
    const job = history().locator('article', { hasText: 'job_token' })
    await job.getByRole('button', { name: 'Not a secret' }).click()
    await job.getByText(/Project exception/).waitFor()
    await page.goto(local + '/?project=' + project + '&tab=settings')
    const settings = page.locator('section', { has: page.getByRole('heading', { name: 'Secret warning exceptions' }) }).last()
    await settings.getByRole('button', { name: 'Remove', exact: true }).click()
    await settings.getByText('job_token', { exact: true }).waitFor({ state: 'detached' })
    const board = settings.locator('.rule', { hasText: 'Board marker' }).filter({ hasText: /[1-9]\d* match/ })
    await board.getByRole('button', { name: 'Turn off' }).click()
    await board.getByRole('button', { name: 'Turn on' }).click()
    await board.getByRole('button', { name: 'Turn off' }).waitFor()
    await page.goto(local + '/?global=server')
    await settings.getByText(/Only for DevOps chats/).waitFor()
    const serverBoard = settings.locator('.rule', { hasText: 'Board marker' }).first()
    await serverBoard.getByRole('button', { name: 'Turn off' }).click()
    await serverBoard.getByRole('button', { name: 'Turn on' }).click()
    await serverBoard.getByRole('button', { name: 'Turn off' }).waitFor()
  }
  assert.deepEqual(issues, [])
  console.log('✓ Exposure notices in the browser: ' + phase)
} finally {
  await browser.close()
}
