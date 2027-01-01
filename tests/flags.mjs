// The Flags page: who is next, where a flag belongs, and what a role reported.
// Run with python3 -B tests/integration.py --flags
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { launch, settled } from './page.mjs'

const [port, payload] = process.argv.slice(2)
const { pid, billing, search } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const browser = await launch()
const page = await browser.newPage({ viewport: { width: 1366, height: 850 } })
page.setDefaultTimeout(7500)
const issues = []
page.on('pageerror', e => issues.push(e.message))
const list = page.locator('.page-body')
const tab = name => page.getByRole('group', { name: 'Flags', exact: true }).getByRole('button', { name: new RegExp('^' + name) })
const titles = () => list.locator('article').getByRole('button', { name: /^Flag #/ }).allTextContents()
const row = title => list.locator('article').filter({ hasText: title })
const dialog = page.locator('dialog[open]')
const plan = async () => (await page.request.get(`${origin}/api/projects/${pid}/plan`)).json()
const flag = async title => (await plan()).flags.find(f => f.title === title)
const theme = async value => {
  assert((await page.request.post(origin + '/api/preferences', { data: { theme: value } })).ok())
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
const shot = async name => {
  if (!process.env.SF_SCREENSHOTS) return
  for (const [width, height, suffix] of [[1366, 850, ''], [390, 844, '-phone']]) {
    await page.setViewportSize({ width, height })
    assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth), name + suffix + ' scrolls sideways')
    for (const value of ['Light', 'Dark']) {
      await theme(value)
      await settled(page)
      await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/${name}${suffix}-${value.toLowerCase()}.png`, animations: 'disabled' })
    }
  }
  await page.setViewportSize({ width: 1366, height: 850 })
}
try {
  // It opens on what waits for the person.
  await page.goto(`${origin}/?tab=flags&project=${pid}`)
  await tab('For you · 1').waitFor()
  assert.equal(await tab('For you').getAttribute('aria-pressed'), 'true')
  assert.deepEqual(await titles(), ['Flag #5 · Nobody chose the currency'])
  await controls(page)
  await shot('for-you')

  // Agents' flags read by stream, the urgent one first, and a report says who closes.
  await tab('For agents').click()
  await row('Totals drift by a cent').getByText('Reported fixed', { exact: true }).waitFor()
  assert.deepEqual(await titles(), ['Flag #1 · Totals drift by a cent', 'Flag #2 · Cents get lost', 'Flag #4 · An old worry'])
  assert.deepEqual(await list.getByRole('heading', { level: 2 }).allTextContents(), ['Stream #1 · Billing', 'Unassigned'])
  await shot('for-agents')

  // A search looks in every list.
  await page.getByLabel('Search flags', { exact: true }).fill('any order')
  await page.waitForFunction(() => document.querySelectorAll('.page-body article').length === 1)
  assert.equal(await tab('Outside').getAttribute('aria-pressed'), 'true')
  await page.getByLabel('Search flags', { exact: true }).fill('nothing like this')
  await list.getByRole('heading', { name: 'No matching flags' }).waitFor()
  await page.getByLabel('Search flags', { exact: true }).fill('')
  assert.equal(await tab('For agents').getAttribute('aria-pressed'), 'true')

  // File the old one, and hand it to the person.
  await page.getByRole('button', { name: 'Flag #4 · An old worry' }).click()
  await dialog.getByRole('group', { name: 'Who is next' }).getByRole('button', { name: 'You' }).click()
  await controls(page)
  await dialog.getByLabel('Stream', { exact: true }).selectOption(search)
  await shot('edit-flag')
  await dialog.getByRole('button', { name: 'Save changes' }).click()
  await tab('For you · 2').waitFor()
  assert.equal(await tab('For you').getAttribute('aria-pressed'), 'true')
  let saved = await flag('An old worry')
  assert.deepEqual([saved.stream_id, saved.next_up], [search, 'you'])

  // Answered and closed elsewhere while the person words the title: both stay.
  const live = await flag('An old worry')
  await page.getByRole('button', { name: 'Flag #4 · An old worry' }).click()
  await dialog.getByLabel('Flag title', { exact: true }).fill('An older worry')
  const answer = (live.body + '\n\nAnswer: it is settled').trim()
  for (const body of [{ ...live, body: answer, resolved: true }, undefined, { ...live, body: answer, resolved: false }]) {
    if (body) assert((await page.request.post(`${origin}/api/projects/${pid}/flags`, { data: body })).ok())
    else {
      await dialog.getByRole('button', { name: 'Save changes' }).click()
      await page.waitForFunction(() => !document.querySelector('dialog[open]'))
      saved = await flag('An older worry')
      assert.deepEqual([saved.resolved, saved.body, saved.stream_id, saved.next_up], [true, answer, search, 'you'])
    }
  }
  await tab('For you · 2').waitFor()
  await tab('For you').click()

  // The person closes one and takes it back.
  await row('An old worry').getByRole('button', { name: 'Resolve', exact: true }).click()
  await tab('For you · 1').waitFor()
  await tab('Resolved').click()
  await row('An old worry').getByRole('button', { name: 'Reopen', exact: true }).click()
  await tab('For you · 2').waitFor()
  saved = await flag('An old worry')
  assert.deepEqual([saved.resolved, saved.stream_id, saved.next_up], [false, search, 'you'])

  // A linked feature brings its stream, so the field for one is gone.
  await tab('For you').click()
  await page.getByRole('button', { name: 'Flag #4 · An old worry' }).click()
  await dialog.getByLabel('Linked feature', { exact: true }).selectOption({ index: 1 })
  assert.equal(await dialog.getByLabel('Stream', { exact: true }).count(), 0)
  await dialog.getByRole('button', { name: 'Save changes' }).click()
  await page.waitForFunction(() => !document.querySelector('dialog[open]'))
  await page.goto(`${origin}/?tab=flags&project=${pid}&stream=${billing}`)
  await tab('For you · 1').waitFor()
  assert.deepEqual(await titles(), ['Flag #4 · An old worry'])
  assert.deepEqual(issues, [])
  console.log('✓ The page opens on For you, files and hands over flags, finds them in any list and shows what was reported')
} catch (error) {
  console.error(page.url(), (await page.locator('body').innerText()).slice(-1800), issues)
  throw error
} finally {
  await browser.close()
}
