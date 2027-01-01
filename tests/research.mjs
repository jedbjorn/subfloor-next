// Run only through integration.py --research-ui on the disposable local host.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { serve } from './serve.mjs'
import { launch } from './page.mjs'

const [port, json] = process.argv.slice(2)
const { project, socket, host, member, brave: BRAVE, missing: MISSING } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const servers = []
const SENTENCE = 'Research uses each harness\'s own web tools unless you pick a client.'

const browser = await launch()
const issues = []
const pending = []
async function open(origin, path) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 860 }, reducedMotion: 'reduce' })
  page.setDefaultTimeout(7500)
  page.on('pageerror', e => issues.push(e.message))
  page.on('response', res => {
    if (!res.url().includes('/api/')) return
    pending.push(res.text().catch(() => '').then(body => { if (body.includes(BRAVE)) issues.push('value in ' + res.url()) }))
  })
  await page.goto(origin + path)
  return page
}
async function shot(page, name) {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/research-' + name + '.png', animations: 'disabled' })
}
async function theme(page, value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
const segment = (page, name) => page.getByRole('group', { name: 'Global settings sections' }).getByRole('button', { name, exact: true })
async function research(page) {
  await segment(page, 'Research').click()
  await page.getByRole('heading', { name: 'Research', exact: true }).waitFor()
  await controls(page)
  return page.getByRole('region', { name: 'Research web' })
}
const chip = page => page.getByRole('status', { name: 'Research status' })
async function options(section) {
  return section.getByLabel('Web').locator('option').evaluateAll(els => els.map(e => [e.value, e.textContent.trim(), e.disabled]))
}

try {
  const page = await open(local, '/?project=' + project + '&global=1')
  let section = await research(page)
  // One sentence, no docs link; Native first and ready out of the box.
  await page.getByText(SENTENCE, { exact: true }).waitFor()
  assert.equal(await page.locator('main a').filter({ hasText: /help|docs|guide/i }).count(), 0)
  // The only links are the providers' own key pages.
  assert.deepEqual(await section.locator('a').evaluateAll(els => els.map(a => a.href)),
    ['https://ollama.com/settings/keys', 'https://api-dashboard.search.brave.com/app/keys', 'https://app.tavily.com/home'])
  assert.deepEqual(await options(section), [
    ['native', 'Native', false], ['ollama', 'Ollama · no key', true],
    ['brave', 'Brave · no key', true], ['tavily', 'Tavily · no key', true]])
  assert.equal(await section.getByLabel('Web').inputValue(), 'native')
  await chip(page).getByText('Ready · harness web tools').waitFor()
  await chip(page).locator('[data-status=done]').waitFor()
  console.log('✓ Research section: one sentence, no docs link, Native first and ready, clients without a key disabled')

  // Add key opens the Vault add form for that kind (global only).
  // The first token of all is asked for after the offer of a password.
  await section.getByRole('button', { name: 'Add Brave key', exact: true }).click()
  await page.getByRole('dialog', { name: 'Set a password' }).getByRole('button', { name: 'Not now', exact: true }).click()
  const form = page.getByRole('dialog', { name: 'Add token', exact: true })
  await form.waitFor()
  assert.equal(await form.getByLabel('Kind').inputValue(), 'brave')
  const kinds = await form.getByLabel('Kind').locator('option').evaluateAll(els => els.map(e => e.value))
  assert(kinds.includes('brave') && kinds.includes('tavily'), kinds.join())
  await form.getByLabel('Value').fill(BRAVE)
  await form.getByRole('button', { name: 'Save token', exact: true }).click()
  await form.waitFor({ state: 'detached' })
  const row = page.getByRole('article', { name: 'Brave Search', exact: true })
  await row.waitFor()
  assert.match(await row.innerText(), /Brave Search · Integrated · ••9a1b/)
  // From here on only the research badges count.
  await page.getByRole('button', { name: 'Go without', exact: true }).click()
  await page.getByRole('button', { name: 'Go without', exact: true }).waitFor({ state: 'detached' })
  console.log('✓ Add key opens the Vault form on Brave Search; the key is write-only with its hint')

  // Pick the client.
  section = await research(page)
  await section.getByLabel('Web').selectOption('brave')
  await chip(page).getByText('Ready · Brave').waitFor()
  assert.equal(await section.getByRole('button', { name: 'Add Brave key' }).count(), 0)
  assert.equal(await page.locator('.badge.settings').count(), 0)
  await shot(page, 'ready-light')
  console.log('✓ Picking Brave saves at once and shows Ready · Brave')

  // Delete the key: still Brave, not ready, amber badge on Research.
  await segment(page, 'Vault').click()
  await page.getByRole('button', { name: 'Delete Brave Search', exact: true }).click()
  await page.getByRole('dialog', { name: 'Delete Brave Search' }).getByRole('button', { name: 'Delete', exact: true }).click()
  await row.waitFor({ state: 'detached' })
  section = await research(page)
  await chip(page).getByText('Not ready').waitFor()
  await chip(page).locator('[data-status=warning]').waitFor()
  await section.getByText(MISSING, { exact: true }).waitFor()
  assert.equal(await section.getByLabel('Web').inputValue(), 'brave')
  const flagged = segment(page, 'Research')
  await flagged.locator('.badge.settings.amber').waitFor()
  assert.equal(await page.locator('#' + await flagged.getAttribute('aria-describedby')).textContent(), 'Needs attention soon')
  await section.getByRole('button', { name: 'Add Brave key', exact: true }).waitFor()
  for (const look of ['Light', 'Dark']) {
    await theme(page, look)
    await research(page)
    await chip(page).getByText('Not ready').waitFor()
    await shot(page, look.toLowerCase())
  }
  console.log('✓ After the key is deleted the choice stays Brave: Not ready, fixed message, amber Research badge, light and dark')

  // A member reads the state and can add the key it needs, not change it.
  const url = await serve(socket, host, member, servers)
  const guest = await open(url, '/?project=' + project + '&global=1')
  const view = await research(guest)
  assert(await view.getByLabel('Web').isDisabled())
  assert.deepEqual(await view.getByRole('button').allTextContents(), ['Add key'])
  await chip(guest).getByText('Not ready').waitFor()
  assert.equal(await guest.locator('.badge.settings').count(), 0)
  console.log('✓ A member cannot change the web setting, is offered the key it needs and gets no badge')

  for (let n = -1; n !== pending.length;) { n = pending.length; await Promise.all(pending) }
  assert.deepEqual(issues, [])
} finally {
  await Promise.all(servers.map(s => s.close()))
  await browser.close()
}
