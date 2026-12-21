// Run only through integration.py --vault-ui on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { serve } from './serve.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, socket, host, owner, member, secrets: fake } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const servers = []
const { stash: STASH, stash_new: STASH_NEW, openai: OPENAI, openai_new: OPENAI_NEW } = fake
const secrets = [STASH, STASH_NEW, OPENAI, OPENAI_NEW]

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
async function open(origin, path, viewport = { width: 1280, height: 860 }) {
  const page = await browser.newPage({ viewport })
  page.setDefaultTimeout(7500)
  page.on('pageerror', e => issues.push(e.message))
  await page.clock.install()
  await page.goto(origin + path)
  return page
}
// Only the reveal response may carry a value; nothing else on the wire or page.
function watch(page) {
  page.on('response', async res => {
    if (!res.url().includes('/api/') || res.url().endsWith('/reveal')) return
    const body = await res.text().catch(() => '')
    for (const value of secrets) if (body.includes(value)) issues.push('value in ' + res.url())
  })
}
const shot = async (page, name) => {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/vault-' + name + '.png', animations: 'disabled' })
}
async function clean(page, allowed = []) {
  const text = await page.content()
  for (const value of secrets) if (!allowed.includes(value)) assert(!text.includes(value), 'value on page: ' + value)
}

try {
  const page = await open(local, '/?project=' + project + '&global=1')
  watch(page)
  const button = name => page.getByRole('button', { name, exact: true })
  const row = name => page.getByRole('article', { name, exact: true })
  const dialog = name => page.getByRole('dialog', { name, exact: true })
  await button('Vault').click()
  await page.getByRole('heading', { name: 'Token vault' }).waitFor()
  await page.getByText('Global tokens serve every project').waitFor()

  // Add a stash token. Its value never shows in the list.
  await button('Add token').click()
  let form = dialog('Add token')
  await form.getByLabel('Kind').selectOption('custom')
  await form.getByLabel('Name').fill('Deploy notes')
  const value = form.getByLabel('Value')
  assert.equal(await value.getAttribute('type'), 'password')
  await value.fill(STASH)
  await form.getByLabel('Note').fill('ops runbook')
  await shot(page, 'add')
  await button('Save token').click()
  await row('Deploy notes').waitFor()
  await form.waitFor({ state: 'detached' })
  assert.match(await row('Deploy notes').innerText(), /Other · Stash/)
  await clean(page)

  // Rotate, then reveal and auto-hide after 30 seconds.
  await button('Rotate Deploy notes').click()
  form = dialog('Rotate Deploy notes')
  await form.getByLabel('New value').fill(STASH_NEW)
  await form.getByRole('button', { name: 'Rotate', exact: true }).click()
  await form.waitFor({ state: 'detached' })
  await clean(page)
  await button('Reveal Deploy notes').click()
  const shown = row('Deploy notes').getByLabel('Revealed value')
  assert.equal(await shown.innerText(), STASH_NEW)
  await button('Hide Deploy notes').waitFor()
  await page.clock.fastForward(31_000)
  await shown.waitFor({ state: 'detached' })
  await clean(page)
  await button('Copy Deploy notes').waitFor()
  assert.equal(await button('Test Deploy notes').count(), 0)
  console.log('✓ Add a stash token without showing it, rotate, reveal and auto-hide after 30 s')

  // Integrated kind: write-only, hint and the delete-at-provider reminder.
  await button('Add token').click()
  form = dialog('Add token')
  await form.getByLabel('Kind').selectOption('openai')
  const soon = new Date(Date.now() + 5 * 86_400_000).toISOString().slice(0, 10)
  await form.getByLabel('Expires').fill(soon)
  await form.getByLabel('Value').fill(OPENAI)
  await button('Save token').click()
  await row('OpenAI').waitFor()
  assert.match(await row('OpenAI').innerText(), /OpenAI · Integrated · ••9e7c/)
  assert.match(await row('OpenAI').innerText(), /Expires in [45] days/)
  assert.equal(await row('OpenAI').getByRole('button', { name: /Reveal|Copy/ }).count(), 0)
  // Test: the daemon asks the provider (a loopback fake here) and keeps only the outcome.
  const chip = row('OpenAI').getByRole('status', { name: 'Check OpenAI' })
  await button('Test OpenAI').click()
  await chip.getByText(/^Rejected by provider · (just now|\d+ min ago)$/).waitFor()
  assert.match(await chip.getAttribute('class'), /\bbad\b/)
  await shot(page, 'test-rejected')
  await button('Rotate OpenAI').click()
  form = dialog('Rotate OpenAI')
  await form.getByLabel('New value').fill(OPENAI_NEW)
  await form.getByRole('button', { name: 'Rotate', exact: true }).click()
  await row('OpenAI').getByText('Old key ••9e7c: delete it at the provider.').waitFor()
  assert.match(await row('OpenAI').innerText(), /••2d4f/)
  await clean(page)
  assert.equal(await chip.count(), 0)
  await button('Test OpenAI').click()
  await chip.getByText(/^Key works · (just now|\d+ min ago)$/).waitFor()
  assert.match(await chip.getAttribute('class'), /\bgood\b/)
  await button('Test OpenAI').waitFor()
  await shot(page, 'list')
  console.log('✓ Integrated key is write-only with hint, expiry badge and old-key reminder; Test shows the outcome')

  // Delete with confirmation.
  await button('Delete Deploy notes').click()
  form = dialog('Delete Deploy notes')
  await form.getByRole('button', { name: 'Delete', exact: true }).click()
  await row('Deploy notes').waitFor({ state: 'detached' })
  console.log('✓ Delete asks first and removes the entry')

  // Project tokens section.
  const tokens = await open(local, '/?project=' + project + '&tab=settings&settings=tokens')
  watch(tokens)
  await tokens.getByRole('heading', { name: 'Project tokens' }).waitFor()
  await shot(tokens, 'project-empty')
  await tokens.getByRole('button', { name: 'Tokens', exact: true }).waitFor()
  await tokens.getByRole('button', { name: 'Add token', exact: true }).click()
  const kinds = await tokens.getByRole('dialog', { name: 'Add token' }).getByLabel('Kind').locator('option').allTextContents()
  assert(kinds.includes('GitHub') && kinds.includes('Other') && !kinds.includes('Claude Code token'), kinds.join())
  await tokens.keyboard.press('Escape')
  console.log('✓ Project Tokens section offers project kinds')

  // Remote owner: rotate yes, reveal and delete no.
  const ownerUrl = await serve(socket, host, owner, servers)
  const remote = await open(ownerUrl, '/?project=' + project + '&global=1', { width: 390, height: 844 })
  watch(remote)
  await remote.getByRole('button', { name: 'Vault', exact: true }).click()
  await remote.getByRole('article', { name: 'OpenAI', exact: true }).waitFor()
  await remote.getByRole('button', { name: 'Rotate OpenAI', exact: true }).waitFor()
  await remote.getByRole('button', { name: 'Test OpenAI', exact: true }).waitFor()
  assert.equal(await remote.getByRole('button', { name: /^(Reveal|Copy|Delete) / }).count(), 0)
  await shot(remote, 'remote-phone')
  console.log('✓ Remote owner can rotate and test but not reveal or delete')

  // A member sees neither the Vault nor the Tokens section.
  const memberUrl = await serve(socket, host, member, servers)
  const guest = await open(memberUrl, '/?project=' + project + '&global=1', { width: 390, height: 844 })
  await guest.getByRole('button', { name: 'Connections', exact: true }).waitFor()
  assert.equal(await guest.getByRole('button', { name: 'Vault', exact: true }).count(), 0)
  await guest.goto(memberUrl + '/?project=' + project + '&tab=settings&settings=tokens')
  await guest.getByRole('button', { name: 'Connections', exact: true }).waitFor()
  assert.equal(await guest.getByRole('button', { name: 'Tokens', exact: true }).count(), 0)
  assert.equal(await guest.getByRole('heading', { name: 'Project tokens' }).count(), 0)
  console.log('✓ Members see no Vault or Tokens section')

  assert.deepEqual(issues, [])
} finally {
  await Promise.all(servers.map(s => s.close()))
  await browser.close()
}
