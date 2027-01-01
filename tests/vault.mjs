// Run only through integration.py --vault-ui on the disposable local host.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { serve } from './serve.mjs'
import { launch, settled, until } from './page.mjs'

const [port, json] = process.argv.slice(2)
const { project, socket, host, owner, member, secrets: fake, mode } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const servers = []
const { stash: STASH, stash_new: STASH_NEW, openai: OPENAI, openai_new: OPENAI_NEW } = fake
const secrets = [STASH, STASH_NEW, OPENAI, OPENAI_NEW]

// The owner's drawer, where the bell's line leads to the Vault page.
async function bell(page, text) {
  await page.locator('#workspace-home').click()
  const nav = page.getByRole('dialog', { name: 'Navigation' })
  await nav.getByRole('button', { name: 'Global settings', exact: true }).waitFor()
  const line = nav.getByRole('button', { name: text, exact: true })
  return { nav, line, leave: () => page.keyboard.press('Escape').then(() => nav.waitFor({ state: 'detached' })) }
}
const quiet = (page, text) => until(async () => {
  const { line, leave } = await bell(page, text)
  const left = await line.count()
  await leave()
  return !left
}, 'the notice to clear itself')
// The steps of set, change, recover and start over, after what comes before the new password.
async function secure(page, name, fill, save) {
  const form = page.getByRole('dialog', { name, exact: true })
  const field = form.getByLabel(name === 'Set a password' ? /^Password/ : /^New password/)
  const suggested = await until(async () => (await field.inputValue()).split(' ').length === 5 && field.inputValue(), 'five words')
  await fill?.(form)
  await controls(page)
  await settled(page)
  await shot(page, save + '-1')
  await form.getByRole('button', { name: 'Next' }).click()
  const code = (await form.getByRole('group', { name: 'Recovery code' }).locator('code').innerText()).replace(/\s/g, '')
  assert.match(code, /^SFK1(-[0-9A-HJKMNP-TV-Z]{4}){9}$/)
  await settled(page)
  await shot(page, save + '-2')
  // On paper: the code, and neither the password nor the page.
  await page.emulateMedia({ media: 'print' })
  const seen = await page.evaluate(() => [...document.querySelectorAll('body *')]
    .filter(e => e.checkVisibility({ visibilityProperty: true }) && [...e.childNodes].some(n => n.nodeType === 3 && n.data.trim()))
    .map(e => e.textContent.trim()).join(''))
  await page.emulateMedia({ media: 'screen' })
  assert.equal(seen, 'Subfloor recovery code' + code)
  await form.getByRole('button', { name: 'I saved it' }).click()
  const group = form.getByLabel(/^Type group \d+ of the recovery code/)
  const asked = Number((await form.locator('label').innerText()).match(/group (\d+)/)[1])
  assert(!(await form.innerText()).includes(code.slice(5, 9)))
  await group.fill('0')
  await form.getByRole('button', { name: /^(Save password|Reset key)$/ }).click()
  await form.getByRole('alert').getByText('That is not group').waitFor()
  await group.fill(code.split('-')[asked - 1].toLowerCase())
  await controls(page)
  await settled(page)
  await shot(page, save + '-3')
  return { form, code, password: suggested, save: () => form.getByRole('button', { name: /^(Save password|Reset key)$/ }).click() }
}

const browser = await launch()
const issues = []
const pages = []
const pending = []
async function open(origin, path, viewport = { width: 1280, height: 860 }) {
  const page = await browser.newPage({ viewport })
  pages.push(page)
  page.setDefaultTimeout(7500)
  page.on('pageerror', e => issues.push(e.message))
  await page.clock.install()
  await page.goto(origin + path)
  return page
}
// Only the reveal response may carry a value; nothing else on the wire or page.
// Every body check is collected so none can finish after the final assertion.
function watch(page) {
  page.on('response', res => {
    if (!res.url().includes('/api/') || res.url().endsWith('/reveal')) return
    pending.push(res.text().catch(() => '').then(body => {
      for (const value of secrets) if (body.includes(value)) issues.push('value in ' + res.url())
    }))
  })
}
async function settle() {
  for (let n = -1; n !== pending.length;) {
    n = pending.length
    await Promise.all(pending)
  }
}
// The provider's own page, in a new tab that knows nothing of this one.
async function keyLink(link, url = 'https://platform.openai.com/api-keys') {
  assert.deepEqual(await link.evaluate(a => [a.href, a.target, a.rel]), [url, '_blank', 'noopener noreferrer'])
}
const shot = async (page, name) => {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/vault-' + name + '.png', animations: 'disabled' })
}
// The page source never holds an input's typed value, so read the fields too.
async function clean(page, allowed = []) {
  const text = await page.content()
  const fields = await page.locator('input, textarea, select').evaluateAll(els => els.map(e => e.value))
  for (const value of secrets) {
    if (allowed.includes(value)) continue
    assert(!text.includes(value), 'value on page: ' + value)
    assert(!fields.some(field => field.includes(value)), 'value in a form field: ' + value)
  }
}

if (mode === 'password' || mode === 'closed') {
  // What a person does and sees: wide and on a phone, light and dark.
  try {
    const servers = []
    const ownerUrl = await serve(socket, host, owner, servers)
    const phone = { width: 390, height: 844 }
    const page = mode === 'password' ? await open(local, '/?project=' + project) : await open(ownerUrl, '/?project=' + project, phone)
    const typed = [], answers = []
    page.on('response', res => { if (res.url().includes('/api/')) answers.push(res.text().catch(() => '')) })
    const narrow = async () => assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'the page scrolls sideways')
    const look = async value => {
      assert((await page.request.post(new URL('/api/preferences', page.url()).href, { data: { theme: value } })).ok())
      await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
    }
    const button = name => page.getByRole('button', { name, exact: true })
    if (mode === 'password') {
      let at = await bell(page, 'Protect your keys')
      await at.line.waitFor()
      await settled(page)
      await shot(page, 'bell-protect')
      await at.line.click()
      const card = page.getByRole('region', { name: 'Protect your keys' })
      await card.getByText("Your keys can be read from this computer's disk.").waitFor()
      await shot(page, 'readable')
      // Going without is a choice: the notice goes, the page goes on saying it.
      await card.getByRole('button', { name: 'Go without' }).click()
      await card.getByRole('button', { name: 'Go without' }).waitFor({ state: 'detached' })
      await quiet(page, 'Protect your keys')
      await card.getByRole('button', { name: 'Set a password' }).click()
      const set = await secure(page, 'Set a password', undefined, 'set')
      typed.push(set.password, set.code)
      await set.save()
      await page.getByText('Password set.').waitFor()
      await card.waitFor({ state: 'detached' })
      await page.getByRole('article', { name: 'OpenAI', exact: true }).getByText('Replace to be sure').waitFor()
      await shot(page, 'set-done')
      console.log('✓ The notice leads to the password; a phrase and a code are suggested, saved, printed alone and checked')
      for (const given of [async f => f.getByLabel('Password until now').fill('not the example password'), async f => f.getByLabel('Password until now').fill(set.password)]) {
        await button('Change password').click()
        const change = await secure(page, 'Change password', given, 'change')
        typed.push(change.password, change.code)
        await change.save()
        if (!typed.changed) {
          typed.changed = true
          await change.form.getByRole('alert').getByText('That is not the password.').waitFor()
          await page.keyboard.press('Escape')
          await change.form.waitFor({ state: 'detached' })
        } else {
          await page.getByText('Password changed. Only the new recovery code works from now on.').waitFor()
          console.log('SECRET ' + JSON.stringify({ password: change.password, code: change.code }))
        }
      }
    } else {
      typed.push(fake.password, fake.code)
      // The header counts it, and Check in leads there too.
      for (const theme of ['Dark', 'Light']) {
        await look(theme)
        const at = await bell(page, 'Vault closed')
        await at.line.waitFor()
        await settled(page)
        await shot(page, 'bell-closed-' + theme)
        await at.line.click()
        const closed = page.getByRole('region', { name: 'Vault closed' })
        await closed.getByLabel('Password', { exact: true }).waitFor()
        await controls(page)
        await narrow()
        await settled(page)
        await shot(page, 'closed-' + theme)
      }
      const closed = page.getByRole('region', { name: 'Vault closed' })
      const field = closed.getByLabel('Password', { exact: true })
      assert.deepEqual([await field.getAttribute('type'), await field.getAttribute('autocomplete')], ['password', 'current-password'])
      // Start over is for the server itself.
      assert.equal(await button('Reset vault key').count(), 0)
      await field.fill('not the example password')
      await closed.getByRole('button', { name: 'Open', exact: true }).click()
      await closed.getByRole('alert').getByText('That is not the password.').waitFor()
      if (fake.recover) {
        await button('Use recovery code').click()
        const again = await secure(page, 'Use recovery code', f => f.getByLabel('Recovery code', { exact: true }).fill(fake.code), 'recover')
        await narrow()
        typed.push(again.password, again.code)
        await again.save()
      } else {
        await field.fill(fake.password)
        await field.press('Enter')
      }
      await closed.waitFor({ state: 'detached' })
      await page.getByRole('article', { name: 'OpenAI', exact: true }).waitFor()
      await button('Change password').waitFor()
      await quiet(page, 'Vault closed')
      await narrow()
      await shot(page, 'opened-phone')
      console.log('✓ On a phone: the notice, one field, ' + (fake.recover ? 'the recovery code' : 'the password') + ', open, and the notice is gone')
    }
    const text = await page.content()
    for (const body of [text, ...await Promise.all(answers)]) for (const value of typed) assert(!body.includes(value), 'a password or code on the page or in an answer')
    assert.deepEqual(issues, [])
    await Promise.all(servers.map(s => s.close()))
  } finally {
    await browser.close()
  }
  process.exit(0)
}

if (mode === 'locked') {
  // A loose but correct key file: the fix is chmod, so Reset is not offered.
  try {
    const page = await open(local, '/?project=' + project + '&global=1')
    watch(page)
    await page.getByRole('button', { name: 'Vault', exact: true }).click()
    const locked = page.getByRole('region', { name: 'Vault locked' })
    await locked.getByText('vault.key is not private. Run chmod 600 on it').waitFor()
    assert.equal(await page.getByRole('button', { name: 'Reset vault key' }).count(), 0)
    await page.getByRole('article', { name: 'OpenAI', exact: true }).waitFor()
    await shot(page, 'locked-not-private')
    await settle()
    assert.deepEqual(issues, [])
    console.log('✓ A loose key file shows the chmod remedy and no Reset button')
  } finally {
    await browser.close()
  }
  process.exit(0)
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
  await controls(page)

  // The first token of a new vault asks for a password before it; not now.
  await button('Add token').click()
  const first = dialog('Set a password')
  await until(async () => (await first.getByLabel('Password').inputValue()).split(' ').length === 5, 'the suggested phrase')
  await controls(page)
  await shot(page, 'first')
  await first.getByRole('button', { name: 'Not now' }).click()
  // Add a stash token. Its value never shows in the list.
  let form = dialog('Add token')
  await form.getByLabel('Kind').selectOption('custom')
  await controls(page)
  await form.getByLabel('Name').fill('Deploy notes')
  // An "Other" value has no provider page; a known kind links to its own.
  assert.equal(await form.getByRole('link').count(), 0)
  const value = form.getByLabel('Value')
  assert.equal(await value.getAttribute('type'), 'password')
  await value.fill(STASH)
  await form.getByLabel('Note').fill('ops runbook')
  await shot(page, 'add')
  await clean(page, [STASH])
  await button('Save token').click()
  await row('Deploy notes').waitFor()
  await form.waitFor({ state: 'detached' })
  assert.match(await row('Deploy notes').innerText(), /Other · Stash/)
  await clean(page)
  // A fresh form starts empty and the value field is not offered for autofill.
  await button('Add token').click()
  assert.equal(await dialog('Add token').getByLabel('Value').getAttribute('autocomplete'), 'new-password')
  await clean(page)
  await page.keyboard.press('Escape')

  // Rotate, then reveal and auto-hide after 30 seconds.
  await button('Rotate Deploy notes').click()
  form = dialog('Rotate Deploy notes')
  await form.getByLabel('New value').fill(STASH_NEW)
  assert.equal(await form.getByLabel('Remind me to rotate it').inputValue(), '0')
  await form.getByLabel('Remind me to rotate it').selectOption({ label: 'Every 90 days' })
  await controls(page)
  await shot(page, 'rotate')
  await clean(page, [STASH_NEW])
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
  await button('Rotate Deploy notes').click()
  assert.equal(await dialog('Rotate Deploy notes').getByLabel('Remind me to rotate it').inputValue(), '90')
  await page.keyboard.press('Escape')
  assert.equal(await button('Test Deploy notes').count(), 0)
  console.log('✓ Add a stash token without showing it, rotate, reveal and auto-hide after 30 s')

  // Integrated kind: write-only, hint and the delete-at-provider reminder.
  await button('Add token').click()
  form = dialog('Add token')
  await form.getByLabel('Kind').selectOption('openai')
  await keyLink(form.getByRole('link', { name: 'Get a key at OpenAI' }))
  await shot(page, 'add-openai')
  const soon = new Date(Date.now() + 5 * 86_400_000).toISOString().slice(0, 10)
  await form.getByLabel('Expires').fill(soon)
  await form.getByLabel('Value').fill(OPENAI)
  await button('Save token').click()
  await row('OpenAI').waitFor()
  assert.match(await row('OpenAI').innerText(), /OpenAI · Integrated · ••9e7c/)
  await row('OpenAI').getByLabel(/Expires in [45] days/).waitFor()
  assert.equal(await row('OpenAI').getByRole('button', { name: /Reveal|Copy/ }).count(), 0)
  // Test: the daemon asks the provider (a loopback fake here) and keeps only the outcome.
  const chip = row('OpenAI').getByRole('status', { name: 'Check OpenAI' })
  await button('Test OpenAI').click()
  await chip.getByLabel(/^Rejected by provider · (just now|\d+ min ago) · Expires in [45] days$/).waitFor()
  await chip.locator('[data-status=blocked]').waitFor()
  await shot(page, 'test-rejected')
  await button('Rotate OpenAI').click()
  form = dialog('Rotate OpenAI')
  await keyLink(form.getByRole('link', { name: 'New key at OpenAI' }))
  assert((await form.getByLabel('Remind me to rotate it').locator('option').allTextContents()).includes('Every 7 days'))
  await shot(page, 'rotate-openai')
  await form.getByLabel('New value').fill(OPENAI_NEW)
  await form.getByRole('button', { name: 'Rotate', exact: true }).click()
  await row('OpenAI').getByText('Old key ••9e7c: delete it at the provider.').waitFor()
  await keyLink(row('OpenAI').getByRole('link', { name: 'the provider' }))
  assert.match(await row('OpenAI').innerText(), /••2d4f/)
  await clean(page)
  assert.equal(await chip.count(), 0)
  await button('Test OpenAI').click()
  // One status per key: the expiry warning is drawn, and the passed check follows it in the name.
  await chip.getByLabel(/^Expires in [45] days · Key works · (just now|\d+ min ago)$/).waitFor()
  assert.equal(await chip.locator('[data-status=blocked]').count(), 0)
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
  await controls(tokens)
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
  await guest.getByRole('button', { name: 'Vault', exact: true }).click()
  await guest.getByText('Add an AI provider key for OpenCode, or a search key for research.').waitFor()
  assert.equal(await guest.getByRole('article').count(), 0)
  await guest.goto(memberUrl + '/?project=' + project + '&tab=settings&settings=tokens')
  await guest.getByText('Add a key here to use another one in this project.').waitFor()
  assert.equal(await guest.getByRole('article').count(), 0)
  console.log('✓ Members see their own empty Vault and Tokens, nothing of the owner’s')

  await settle()
  await Promise.all(pages.map(p => p.close()))
  await settle()
  assert.deepEqual(issues, [])
} finally {
  await Promise.all(servers.map(s => s.close()))
  await browser.close()
}
