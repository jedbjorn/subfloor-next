// Only run through integration.py --decision-review on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, other, conversation, original, proposal, question, later, questionId } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const at = (tab, pid = project) => local + '/?project=' + pid + '&tab=' + tab
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const page = await browser.newPage({ viewport: { width: 1280, height: 900 }, reducedMotion: 'reduce' })
page.setDefaultTimeout(10000)
const issues = []
const posted = []
page.on('pageerror', e => issues.push(e.message))
page.on('request', r => {
  if (r.method() === 'POST' && /\/decisions\/(review|consolidate)$/.test(r.url())) posted.push(r.postDataJSON())
})
const dialog = page.getByRole('dialog', { name: 'Review decisions' })
const button = (where, name) => where.getByRole('button', { name, exact: true })
const pick = n => dialog.getByRole('checkbox', { name: new RegExp('^Decision #' + n + ' ') })
const editor = dialog.getByRole('textbox', { name: 'Combined decision' })
const review = 'Review Decision #' + proposal
const approve = 'Accept Decision #' + proposal
const confirm = button(dialog, 'Review changes')
const publish = button(dialog, 'Publish decision')
const shots = process.env.SF_SCREENSHOTS

async function shot(name) {
  const overflow = await dialog.evaluate(d => {
    const body = d.querySelector('.body')
    return Math.max(d.scrollWidth - d.clientWidth, body.scrollWidth - body.clientWidth, d.offsetWidth - window.innerWidth)
  })
  assert(overflow <= 1, name + ' scrolls sideways by ' + overflow)
  if (shots) await page.screenshot({ path: shots + '/decision-review-' + name + '.png', animations: 'disabled' })
}

try {
  // Comparing does not publish. The condition, existing policy and reason must all be in the draft.
  await page.goto(at('chats&conversation=' + conversation))
  await button(page, review).waitFor()
  assert.equal(await button(page, approve).count(), 0)
  await button(page, review).click()
  const draft = await editor.inputValue()
  for (const text of ['Archive finished chats.', 'Keep ongoing work easy to find.', 'Keep chats with unseen results open.']) {
    assert(draft.includes(text), text + ' missing from ' + draft)
  }
  await shot('chat')
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'detached' })

  // The reminder opens a project-wide review, including items outside the main list.
  await page.goto(at('decisions', other))
  const reminder = page.getByText('20 or more new decisions. Check for overlap.')
  await reminder.waitFor()
  await button(page, 'Review decisions').click()
  await button(dialog, 'Choose decisions').click()
  await dialog.getByRole('searchbox').fill('Other project only')
  await dialog.getByRole('checkbox', { name: /Other project only/ }).waitFor()
  await button(dialog, 'Close').click()
  await reminder.waitFor({ state: 'detached' })
  // Check in must still open the right project from here.
  await button(page, 'Check in').click()
  const panel = page.getByRole('dialog', { name: 'Check in' })
  await button(panel, review).click()
  assert.equal(await editor.inputValue(), draft)
  await page.goto(at('decisions'))
  await button(page, review).waitFor()
  assert.equal(await button(page, approve).count(), 0)
  await page.getByRole('checkbox', { name: 'Select all 2 proposed' }).check()
  assert.equal(await page.getByRole('checkbox', { name: new RegExp('^Select Decision #' + proposal + ' ') }).count(), 0)
  await button(page, 'Review decisions').click()
  await dialog.getByText('Exception', { exact: true }).waitFor()
  await shot('suggestions')
  await button(dialog, 'Choose decisions').click()
  await pick(original).check()
  await pick(later).check()
  assert(await button(dialog, 'Compare').isDisabled())
  await pick(later).uncheck()
  assert.deepEqual(posted, [])
  // An explicit check returns a conflict. The app cannot choose a side.
  await button(dialog, 'Check with Jev').click()
  const conflict = dialog.getByText('Possible conflict', { exact: true })
  await conflict.waitFor()
  assert.deepEqual(posted, [{ number: original }])
  await button(conflict.locator('..'), 'Compare').click()
  assert.equal(await editor.inputValue(), '')
  assert(await confirm.isDisabled())
  await shot('conflict')
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'detached' })

  // A concurrent filing change invalidates this exact review. Keep the person's draft.
  await button(page, 'Review decisions').click()
  await button(dialog, 'Choose decisions').click()
  await pick(original).check()
  await pick(question).check()
  await button(dialog, 'Compare').click()
  const edited = 'Archive finished chats after the last reply.'
  await editor.fill(edited)
  await confirm.click()
  assert((await page.request.post(local + '/api/decisions/' + questionId + '/filing', { data: { later: true } })).ok())
  await publish.click()
  await dialog.getByRole('alert').waitFor()
  assert(await publish.isDisabled())
  await button(dialog, 'Edit').click()
  assert.equal(await editor.inputValue(), edited)
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'detached' })

  // A phone can review, edit and approve the exception once.
  await page.setViewportSize({ width: 390, height: 844 })
  await button(page, review).click()
  assert.equal(await editor.inputValue(), draft)
  await shot('phone')
  await editor.fill('Keep chats with unseen results open.')
  assert(await confirm.isDisabled())
  await editor.fill('é'.repeat(2049))
  assert(await confirm.isDisabled())
  const combined = 'Archive finished chats unless results are unseen.\n\nKeep ongoing work and unread results easy to find.'
  await editor.fill(combined)
  await confirm.click()
  await shot('confirmation')
  assert.equal(posted.length, 2)
  await publish.click()
  await page.getByRole('heading', { name: /Archive finished chats unless results are unseen/ }).waitFor()
  assert.equal(posted.length, 3)
  assert.equal(posted.at(-1).body, combined)
  assert.equal(posted.at(-1).sources.length, 2)
  assert.deepEqual(issues, [])
  console.log('✓ Review in chat, cross-project Check in and Decisions; manual picks, conflict, stale tab and mobile approval')
} catch (e) {
  if (shots) await page.screenshot({ path: shots + '/decision-review-failed.png' })
  throw e
} finally {
  await browser.close()
}
