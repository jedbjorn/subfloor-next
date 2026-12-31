// Run via integration.py --delivery-card with SF_SCREENSHOTS set: the question
// in Check in, the chat and Review, and the Roadmap card, at desktop and phone.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, list] = process.argv.slice(2)
const work = JSON.parse(list)
const url = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const issues = []
const fits = async (page, name) => {
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), name + ' overflows')
  await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/card-' + name + '.png' })
}

try {
  for (const [width, height, size] of [[1366, 900, 'desktop'], [390, 844, 'phone']]) {
    const page = await browser.newPage({ viewport: { width, height } })
    page.on('pageerror', e => issues.push(e.message))
    page.setDefaultTimeout(15000)
    const home = url + '/?project=' + project

    for (const [state, words] of Object.entries({ shipped: 'Shipped', kept: 'Awaiting verification',
      built: 'Waits for PR #8, not merged yet',
      left: 'Stays open. Left: Subtraction, and a guide for both.' })) {
      await page.goto(home + '&review=' + work[state].run)
      const outcome = page.locator('.delivery-review').getByRole('group', { name: 'Roadmap card' })
      await outcome.getByText(words).waitFor()
      await outcome.scrollIntoViewIfNeeded()
      await fits(page, 'review-' + state + '-' + size)
    }

    await page.goto(home + '&tab=roadmap')
    await page.locator('.card').getByText('Awaiting verification').first().waitFor()
    await page.locator('.card').getByText('Left: Subtraction, and a guide for both.').first().scrollIntoViewIfNeeded()
    await fits(page, 'roadmap-' + size)
    await page.goto(home + '&tab=roadmap&feature=' + work.kept.feature)
    const detail = page.getByRole('dialog', { name: 'Feature' })
    await detail.getByText('Awaiting verification').waitFor()
    await detail.getByRole('button', { name: 'Ship it' }).waitFor()
    await fits(page, 'feature-' + size)

    await page.goto(home + '&tab=chats&conversation=' + work.asked.chat)
    const reply = page.getByRole('log').getByRole('group', { name: 'Roadmap card' })
    await reply.getByText('Ship it, or keep it open for verification?').waitFor()
    await reply.getByText('is still open').waitFor()
    await reply.scrollIntoViewIfNeeded()
    await fits(page, 'chat-' + size)
    await page.getByRole('button', { name: /^Check in/ }).first().click()
    const asked = page.getByRole('region', { name: 'Questions for you' }).locator('article', { hasText: 'Plain mini' })
    await asked.waitFor()
    await fits(page, 'checkin-' + size)
    if (size === 'phone') {
      await asked.getByRole('button', { name: /^Ship Feature/ }).click()
      await asked.waitFor({ state: 'detached' })
      await page.goto(home + '&tab=chats&conversation=' + work.asked.chat)
      await reply.getByText('Shipped', { exact: true }).waitFor()
      // Verified later: the card ships from the Roadmap.
      await page.goto(home + '&tab=roadmap&feature=' + work.kept.feature)
      await detail.getByRole('button', { name: 'Ship it' }).click()
      await detail.getByText('Awaiting verification').waitFor({ state: 'detached' })
      await detail.getByText('Shipped', { exact: true }).waitFor()
    }
    await page.close()
  }
  assert.deepEqual(issues, [])
  console.log('✓ The question, its answers and what is left show in Check in, the chat, Review and the Roadmap')
} finally {
  await browser.close()
}
