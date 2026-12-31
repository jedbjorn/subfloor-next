// The browser part of the joined pass: two sessions of one login watch a chat while tests/joined_pass.py
// files, lets the chat go on and lets the engine work. Each step arrives as one line of JSON and is
// answered with "done <step>". Neither page is ever reloaded between "open" and "undo".
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { createInterface } from 'node:readline'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project] = process.argv.slice(2)
const local = 'http://127.0.0.1:' + port
const chat = id => local + '/?project=' + project + '&tab=chats&conversation=' + id
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
const session = async () => {
  const page = await (await browser.newContext({ reducedMotion: 'reduce', viewport: { width: 1280, height: 840 } })).newPage()
  page.setDefaultTimeout(20000)
  page.on('pageerror', e => issues.push(e.message))
  return page
}
const pages = [await session(), await session()]
const line = (on, name) => on.getByRole('button', { name, exact: true })
const replies = on => on.locator('article.reply')
const changes = on => on.getByRole('group', { name: 'Engine changes' })
const updated = /^(Decision|\d+ decisions) updated$/
// How often each page was loaded: once, by "open".
const loads = pages.map(() => 0)
pages.forEach((page, n) => page.on('load', () => loads[n]++))
const shot = async name => {
  if (process.env.SF_SCREENSHOTS) await pages[0].screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
}

const steps = {
  // Both sessions on the chat, with what was recorded there before.
  async open({ chat: id, recorded }) {
    for (const page of pages) {
      await page.goto(chat(id))
      await assert.doesNotReject(line(page, 'Decision recorded').nth(recorded - 1).waitFor())
      assert.equal(await line(page, 'Decision updated').count(), 0)
    }
  },
  // A filing shows in both as a closed line, without a reload.
  async recorded({ recorded }) {
    for (const page of pages) {
      await line(page, 'Decision recorded').nth(recorded - 1).waitFor()
      assert.equal(await line(page, 'Decision recorded').count(), recorded)
    }
  },
  // The receipt is under the newest reply and under no other. Opened, it names the action with the text.
  async receipt({ reads }) {
    for (const page of pages) {
      await line(replies(page).last(), 'Decision updated').waitFor()
      assert.equal(await line(page, 'Decision updated').count(), 1)
      assert.equal(await line(page, 'Decision updated').getAttribute('aria-expanded'), 'false')
      assert.equal(await page.getByText(reads, { exact: true }).count(), 0)
      await line(page, 'Decision updated').click()
      await changes(page).getByText(reads, { exact: true }).waitFor()
      await changes(page).getByRole('button', { name: 'Edit', exact: true }).first().waitFor()
      await changes(page).getByRole('button', { name: 'Undo', exact: true }).waitFor()
    }
    await shot('joined-receipt')
  },
  // Undo in one session shows in the other.
  async undo() {
    await changes(pages[0]).getByRole('button', { name: 'Undo', exact: true }).click()
    for (const page of pages) {
      await changes(page).getByText('Undone', { exact: true }).waitFor()
      assert.equal(await changes(page).getByRole('button', { name: 'Undo', exact: true }).count(), 0)
    }
    assert.deepEqual(loads, [1, 1], 'a page was loaded again')
    await shot('joined-undone')
  },
  // A receipt that was held is under the reply of the next turn, in another chat, and not where it was filed.
  async held({ chat: id, filed, reads }) {
    const page = pages[0]
    await page.goto(chat(id))
    // Everything the engine did meanwhile is one closed line there, with a count.
    await replies(page).last().getByRole('button', { name: updated }).click()
    await changes(page).getByText(reads, { exact: true }).waitFor()
    await shot('joined-held')
    await page.goto(chat(filed))
    await line(page, 'Decision recorded').first().waitFor()
    assert.equal(await page.getByRole('button', { name: updated }).count(), 0)
  },
}

let failed = false
try {
  for await (const text of createInterface({ input: process.stdin })) {
    const { step, ...args } = JSON.parse(text)
    if (step === 'end') break
    await steps[step](args)
    console.log('done ' + step)
  }
  assert.deepEqual(issues, [])
  console.log('done end')
} catch (error) {
  failed = true
  console.error(error)
} finally {
  await browser.close()
}
process.exit(failed ? 1 : 0)
