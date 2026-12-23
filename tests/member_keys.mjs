// Run only through integration.py --member-keys: a member's own keys in the
// same Vault, Tokens, Connections, Research and preset screens.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { serve } from './serve.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const { project, socket, host, member, other, name, value, rotated } = JSON.parse(process.argv[3])
const servers = []
const issues = []
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
async function open(login) {
  const origin = await serve(socket, host, login, servers)
  const page = await browser.newPage({ viewport: { width: 1280, height: 860 } })
  page.setDefaultTimeout(10_000)
  page.on('pageerror', e => issues.push(e.message))
  // No answer may carry a key, and nothing a member opens may be refused.
  page.on('response', async res => {
    if (!res.url().includes('/api/')) return
    if (res.status() === 403) issues.push('403 ' + res.url())
    const body = await res.text().catch(() => '')
    if (body.includes(value) || body.includes(rotated)) issues.push('value in ' + res.url())
  })
  const button = (label, scope = page) => scope.getByRole('button', { name: label, exact: true })
  return { origin, page, button, row: label => page.getByRole('article', { name: label, exact: true }),
    dialog: label => page.getByRole('dialog', { name: label, exact: true }),
    theme: theme => page.request.post(origin + '/api/preferences', { data: { theme } }).then(r => assert(r.ok())) }
}
async function shot(page, label) {
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'sideways scroll: ' + label)
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/member-keys-' + label + '.png', animations: 'disabled' })
}

try {
  const { origin, page, button, row, dialog, theme } = await open(member)
  await page.goto(origin + '/?project=' + project + '&global=1')
  await button('Vault').click()
  await page.getByText('Your runs only, in every project. Keys are write-only.').waitFor()
  await row('My DeepSeek').waitFor()
  assert.equal(await page.getByText('Company DeepSeek').count(), 0)
  await button('Add token').click()
  const form = dialog('Add token')
  const kinds = await form.getByLabel('Kind').locator('option').allTextContents()
  assert(kinds.includes('OpenAI-compatible') && !kinds.some(k => /GitHub|Cloudflare|Other/.test(k)), kinds.join())
  await form.getByLabel('Kind').selectOption('openai')
  await form.getByLabel('Name').fill(name)
  await form.getByLabel('Value').fill(value)
  await form.getByLabel('Models').fill('gpt-test')
  await shot(page, 'add')
  await button('Save token').click()
  await row(name).waitFor()
  await button('Test ' + name).click()
  await row(name).getByLabel(/Key works/).waitFor()
  await button('Rotate ' + name).click()
  const change = dialog('Rotate ' + name)
  await change.getByLabel('New value').fill(rotated)
  await change.getByRole('button', { name: 'Rotate', exact: true }).click()
  await change.waitFor({ state: 'detached' })
  assert.equal(await page.getByRole('button', { name: /^(Reveal|Copy|Import)/ }).count(), 0)
  await shot(page, 'vault-dark')
  await theme('Light')
  await page.reload()
  await button('Vault').click()
  await row(name).waitFor()
  await shot(page, 'vault-light')
  await page.setViewportSize({ width: 390, height: 844 })
  await shot(page, 'vault-phone')
  await page.setViewportSize({ width: 1280, height: 860 })
  await button('Connections').click()
  await row('OpenCode').getByText(/deepseek\/deepseek-flash/).waitFor()
  await row('OpenCode').getByText(/openai\/gpt-test/).waitFor()
  await shot(page, 'connections-light')
  await button('Keys in Vault').click()
  await button('Delete ' + name).click()
  await dialog('Delete ' + name).getByRole('button', { name: 'Delete', exact: true }).click()
  await row(name).waitFor({ state: 'detached' })
  await page.goto(origin + '/?project=' + project + '&tab=settings&settings=tokens')
  await page.getByText('Your runs in this project only. Replaces your global key of the same kind.').waitFor()
  await row('Only here').waitFor()
  await shot(page, 'tokens-light')
  await theme('Dark')
  console.log('✓ A member adds, tests, rotates and deletes a key on the same screens; models follow it')

  // The other member's saved preset, once its key is gone. The research
  // client the owner chose needs a key of theirs too.
  const second = await open(other)
  await second.page.goto(second.origin + '/?project=' + project + '&global=1')
  await second.button('Research').last().click()
  await second.button('Add Brave key').click()
  await second.dialog('Add token').waitFor()
  await second.page.keyboard.press('Escape')
  await second.button('Delete My DeepSeek').click()
  await second.dialog('Delete My DeepSeek').getByRole('button', { name: 'Delete', exact: true }).click()
  await second.page.getByText('Add an AI provider key for OpenCode, or a search key for research.').waitFor()
  await shot(second.page, 'empty-dark')
  await second.page.goto(second.origin + '/?project=' + project + '&tab=settings&settings=presets')
  await second.button('Quick fix').click()
  await second.page.getByText('Add an AI provider key with its models in Settings → Vault, or choose another lead.').waitFor()
  await shot(second.page, 'preset-dark')
  await second.page.setViewportSize({ width: 390, height: 844 })
  await shot(second.page, 'preset-phone')
  console.log('✓ A preset without its key says what to add; research offers the missing key')
  assert.deepEqual(issues, [])
} finally {
  await Promise.all(servers.map(s => s.close()))
  await browser.close()
}
