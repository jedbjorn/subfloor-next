// Run only through integration.py --attention-ui on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { serve } from './serve.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, json] = process.argv.slice(2)
const { project, socket, host, member, fresh } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const servers = []
const labels = { red: 'Needs attention now', amber: 'Needs attention soon', blue: 'Work running',
  green: 'Work finished', none: 'Nothing to report' }

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
async function open(origin, path, viewport = { width: 1280, height: 860 }) {
  const page = await browser.newPage({ viewport, reducedMotion: 'reduce' })
  page.setDefaultTimeout(7500)
  page.on('pageerror', e => issues.push(e.message))
  await page.goto(origin + path)
  return page
}
async function shot(page, name) {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/attention-' + name + '.png', animations: 'disabled' })
}
async function theme(page, value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}

// The drawer control always carries a dot; its colour and description agree.
async function dot(page, level) {
  const launcher = page.locator('#workspace-home')
  await launcher.locator('.mark .badge.dot.' + level).waitFor()
  assert.equal(await page.locator('#navigation-status').textContent(), labels[level])
  assert.match(await launcher.getAttribute('aria-describedby'), /\bnavigation-status\b/)
  assert.match(await launcher.getAttribute('title'), new RegExp(labels[level] + '$'))
}
const navigation = page => page.getByRole('dialog', { name: 'Navigation' })
async function drawer(page) {
  await page.locator('#workspace-home').click()
  await navigation(page).waitFor()
  await navigation(page).locator('[aria-busy="false"]').waitFor()
  return navigation(page)
}
const globalEntry = page => navigation(page).getByRole('button', { name: 'Global settings', exact: true })
// A settings triangle in `level`, or none at all.
async function flag(control, level, describedAs) {
  if (level === 'none') {
    assert.equal(await control.locator('.badge').count(), 0)
    assert.equal(await control.getAttribute('aria-describedby'), null)
    return
  }
  await control.locator('.badge.settings.' + level).waitFor()
  const id = await control.getAttribute('aria-describedby')
  assert.equal(await control.page().locator('#' + id).textContent(), describedAs ?? labels[level])
}
async function globalSettings(page) {
  await globalEntry(page).click()
  await page.getByRole('heading', { name: 'Global settings' }).waitFor()
  return name => page.getByRole('group', { name: 'Global settings sections' }).getByRole('button', { name, exact: true })
}

try {
  if (phase === 'clear') {
    const page = await open(local, '/?project=' + project)
    await dot(page, 'none')
    await shot(page, 'clear-closed')
    const nav = await drawer(page)
    await flag(globalEntry(page), 'none')
    assert.equal(await nav.locator('.badge').count(), 0)
    await shot(page, 'clear-open')
    const segment = await globalSettings(page)
    await flag(segment('Connections'), 'none')
    await flag(segment('Vault'), 'none')
    console.log('✓ Clear: neutral dot, no settings badges')
  } else if (phase === 'running') {
    const page = await open(local, '/?project=' + project)
    await dot(page, 'blue')
    await drawer(page)
    const row = navigation(page).getByRole('button').filter({ has: page.getByText('Calculator', { exact: true }) })
    await row.getByRole('img', { name: 'Running', exact: true }).waitFor()
    await flag(globalEntry(page), 'none')
    await shot(page, 'running-open')
    console.log('✓ A running project turns the dot blue')
  } else if (phase === 'amber' || phase === 'red') {
    const page = await open(local, '/?project=' + project)
    for (const look of ['Dark', 'Light']) {
      if (look === 'Light') await theme(page, 'Light')
      await dot(page, phase)
      await shot(page, phase + '-closed-' + look.toLowerCase())
      await drawer(page)
      await flag(globalEntry(page), phase)
      // The running project keeps its own badge under the higher roll-up.
      const row = navigation(page).getByRole('button').filter({ has: page.getByText('Calculator', { exact: true }) })
      await row.getByRole('img', { name: 'Running', exact: true }).waitFor()
      await shot(page, phase + '-open-' + look.toLowerCase())
      const segment = await globalSettings(page)
      await flag(segment('Connections'), phase)
      await flag(segment('Vault'), 'none')
      await segment('Connections').click()
      const claude = page.getByRole('article', { name: 'Claude Code', exact: true })
      await claude.waitFor()
      if (phase === 'amber') await claude.getByText(/Sign-in ends in 3 days/).waitFor()
      else await claude.getByText(/Sign-in ends in 1 day/).waitFor()
      await shot(page, phase + '-settings-' + look.toLowerCase())
      await page.goto(local + '/?project=' + project)
    }
    await theme(page, 'Dark')
    console.log('✓ Sign-in ending ' + (phase === 'amber' ? 'in 3 days: amber' : 'within a day: red') +
      ' dot, Global settings and Connections badges, light and dark')
  } else if (phase === 'member') {
    const url = await serve(socket, host, member, servers)
    const page = await open(url, '/?project=' + project)
    await dot(page, 'none')
    await drawer(page)
    await flag(globalEntry(page), 'none')
    const segment = await globalSettings(page)
    await flag(segment('Connections'), 'none')
    await flag(segment('Vault'), 'none')
    const res = await page.request.get(url + '/api/vault')
    assert.deepEqual((await res.json()).entries, [])
    console.log('✓ A member sees none of the owner’s sign-in or vault notifications')
  } else if (phase === 'vault') {
    const page = await open(local, '/?project=' + project)
    await dot(page, 'amber')
    const nav = await drawer(page)
    await flag(globalEntry(page), 'amber')
    const freshRow = nav.getByRole('button').filter({ has: page.getByText('fresh', { exact: true }) })
    await freshRow.getByRole('img', { name: 'Rotate a token soon', exact: true }).waitFor()
    await shot(page, 'vault-open')
    const segment = await globalSettings(page)
    await flag(segment('Connections'), 'none')
    await flag(segment('Vault'), 'amber')
    await segment('Vault').click()
    await page.getByRole('article', { name: 'Deploy hook', exact: true }).waitFor()
    await shot(page, 'vault-settings')
    // The project's own tokens show on its Settings tab and Tokens section.
    await page.goto(local + '/?project=' + fresh + '&tab=settings')
    const tabs = page.getByRole('navigation', { name: 'Workspace' })
    await flag(tabs.getByRole('button', { name: 'Settings', exact: true }), 'amber')
    await flag(page.getByRole('group', { name: 'Settings sections' }).getByRole('button', { name: 'Tokens', exact: true }), 'amber')
    await flag(page.getByRole('group', { name: 'Settings sections' }).getByRole('button', { name: 'Connections', exact: true }), 'none')
    await shot(page, 'project-tokens')
    console.log('✓ Vault and project token expiry: amber Vault segment, project row, Settings tab and Tokens section')
  } else throw new Error('Unknown phase ' + phase)
  assert.deepEqual(issues, [])
} finally {
  await Promise.all(servers.map(s => s.close()))
  await browser.close()
}
