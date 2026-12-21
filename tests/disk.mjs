// Driven by integration.py --disk-ui on a loopback host and private proxy socket.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { openHelp } from './help.mjs'
import { collaborator } from './sharing.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, main, repo, owner, allocated, private: secrets } = JSON.parse(payload)
const url = 'http://127.0.0.1:' + port
const admin = '/?tab=admin&admin=Server&project=' + project
const path = '**/api/outputs/disk'
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const desktop = { width: 1366, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop, locale: 'en-US', colorScheme: 'dark', timezoneId: 'Pacific/Auckland' })
page.setDefaultTimeout(7500)
const issues = [], checks = [], releases = []
page.on('pageerror', e => issues.push(e.message))
page.on('request', r => {
  if (r.url().endsWith('/outputs/disk')) checks.push(r.postDataJSON())
  if (r.url().endsWith('/keep')) releases.push(r.postDataJSON())
})
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const report = page.getByRole('dialog', { name: 'Disk usage' })
const storage = page.getByRole('region', { name: 'Output storage' })
const start = button('Check disk usage')
const refresh = button('Refresh disk usage', report)
const bytes = n => n.toLocaleString('en-US') + ' B'

async function shot(name) {
  await page.evaluate(() => document.fonts.ready)
  const problems = await page.locator('body, main, .page-body, [aria-label="Output storage"], dialog, dialog .body, dialog section, dialog table, dialog p, dialog [role=alert]')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1 ||
      (el.matches('p,[role=alert]') && el.clientHeight > 3 * parseFloat(getComputedStyle(el).lineHeight) + 1))
      .map(el => el.innerText))
  assert.deepEqual(problems, [])
  const lines = await report.locator('section[aria-label="Server disk space"] p').evaluateAll(rows =>
    rows.reduce((n, el) => n + Math.round(el.clientHeight / parseFloat(getComputedStyle(el).lineHeight)), 0))
  assert(lines <= 3, 'Server guidance took ' + lines + ' lines')
  if (name && process.env.SF_SCREENSHOTS) {
    await page.mouse.move(0, 0)
    await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
  }
}

async function read() {
  const [response] = await Promise.all([page.waitForResponse(path), start.click()])
  assert.equal(response.status(), 200)
  await report.getByRole('table').waitFor()
  return response.json()
}

// Exercise UI edge states without filling or disabling a real filesystem.
async function simulate(json, status = 200) {
  await page.route(path, route => route.fulfill({ json, status }), { times: 1 })
  await Promise.all([page.waitForResponse(path), refresh.click()])
}

try {
  await page.goto(url + admin)
  await storage.getByText(/of 1 GiB/).waitFor()
  await Promise.all([page.waitForResponse('**/api/outputs/usage'), button('Refresh storage').click()])
  await storage.getByText(/of 256 MiB/).waitFor()
  assert.deepEqual(checks, [])
  const disk = await read()
  assert.deepEqual(checks, [{ project_id: project }])
  for (const value of secrets) assert(!(await report.innerHTML()).includes(value))
  const rows = report.getByRole('row')
  const trees = report.getByRole('region', { name: 'My storage in this project' })
  const first = 'Mini-sprint #2 · Repair rounding errors'
  assert.deepEqual(await trees.getByRole('link').allInnerTexts(), [first, 'Chat · Export invoice summaries'])
  assert.match(await trees.innerText(), /Partial/)
  assert.match(await report.innerText(), /4 of 4 measured/)
  assert.match(await report.innerText(), /files or worktrees were skipped/)
  const date = await report.locator('time').getAttribute('datetime')
  assert.equal(date, disk.checked_at)
  const local = new Date(disk.next_expiry).toLocaleString('en-US', {
    day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit', timeZone: 'Pacific/Auckland',
  })
  await report.getByText('Next expiry · ' + local).waitFor()
  await shot('disk')
  await page.setViewportSize(phone)
  await page.emulateMedia({ colorScheme: 'light' })
  await page.locator('[data-theme=Light]').waitFor()
  await shot('disk-phone-light')
  const help = await openHelp(page, report.getByRole('link', { name: 'Docs', exact: true }), 'admin.html#check-disk-usage')
  await help.close()
  await button('Show bytes').click()
  for (const n of [...allocated, disk.database_bytes, disk.state_available_bytes]) {
    await report.getByText(bytes(n), { exact: true }).first().waitFor()
  }
  for (const [label, count, size] of [
    ['Expired', disk.due_count, disk.due_bytes], ['Next 24 hours', 1, 16384],
    ['Later', 1, 2048], ['Kept', 3, 21505], ['All outputs', 5 + disk.due_count, 39937 + disk.due_bytes],
  ]) {
    const cells = rows.filter({ hasText: label }).getByRole('cell')
    assert.deepEqual(await cells.allInnerTexts(), [String(count), bytes(size)])
  }
  await page.setViewportSize({ width: 320, height: 740 })
  await shot('disk-bytes-small')
  assert.equal(checks.length, 1)
  await trees.getByRole('link').first().click()
  await page.getByRole('heading', { name: first }).waitFor()
  assert.equal(new URL(page.url()).searchParams.get('conversation'), main)
  await page.goBack()
  await start.waitFor()
  assert.equal(checks.length, 1)
  await read()
  await button('My kept outputs').click()
  await page.getByText('1–2 of 2').waitFor()
  assert.equal(await page.getByLabel('Retention').inputValue(), 'kept')
  assert.equal(await page.getByLabel('Sort outputs').inputValue(), 'size')
  assert.deepEqual(await page.locator('article a[data-output]').allTextContents(), ['summary.md', 'table.md'])
  const release = button('Release', page.getByRole('article', { name: 'summary.md' }))
  const confirm = page.getByRole('dialog', { name: 'Release kept file?' })
  await release.click()
  await confirm.getByText(/immediately and permanently/).waitFor()
  await button('Cancel', confirm).click()
  assert.deepEqual(releases, [])
  await release.click()
  await button('Release permanently', confirm).click()
  await page.getByText('1–1 of 1').waitFor()
  assert.equal(releases.length, 1)
  assert.equal(releases[0].confirm_expired, true)
  await page.goBack()
  const after = await read()
  assert.equal(after.kept_bytes, disk.kept_bytes - 8193)
  console.log('✓ On-demand owner totals, exact expiry windows, local times, sorted chat links and confirmed Release')

  const empty = { ...after, bytes: 0, count: 0, kept_bytes: 0, kept_count: 0, next_expiry: null,
    due_bytes: 0, due_count: 0, day_bytes: 0, day_count: 0, later_bytes: 0, later_count: 0,
    database_bytes: null, state_available_bytes: null,
    worktrees: { count: 1, measured: 0, bytes: 0, partial: true, largest: [] } }
  await simulate(empty)
  await report.getByText('Next expiry · None scheduled').waitFor()
  assert.equal(await report.getByText('Unknown', { exact: true }).count(), 3)
  assert.equal(await report.getByRole('alert').count(), 0)
  assert.equal(await trees.getByRole('link').count(), 0)
  await shot()
  const mib = 1024 * 1024
  const pressure = room => ({
    ...empty, state_available_bytes: room, bytes: disk.limit - room, kept_bytes: disk.kept_limit - room / 2,
    count: 32, kept_count: 8, day_count: 24, day_bytes: disk.limit - disk.kept_limit - room / 2,
    next_expiry: disk.next_expiry,
  })
  const alert = report.getByRole('alert')
  await simulate(pressure(64 * mib))
  await report.getByText('960 MiB', { exact: true }).waitFor()
  assert.equal(await alert.count(), 0)
  await simulate(pressure(64 * mib - 2))
  await report.getByText('Under 32 MiB left for Keep.').waitFor()
  assert.match(await alert.innerText(), /Under 64 MiB free.*Under 64 MiB left for outputs/s)
  await shot()
  await button('Show bytes').click()
  await simulate(pressure(0))
  await report.getByText('Keep limit reached.').waitFor()
  assert.match(await alert.innerText(), /Under 64 MiB free.*Output limit reached/s)
  await shot()
  await simulate({ error: 'Hidden detail' }, 409)
  await report.getByText(/Refresh shortly/).waitFor()
  assert.equal(await report.getByRole('table').count(), 0)
  await simulate({ error: 'Hidden detail' }, 403)
  await report.getByText(/Check access/).waitFor()
  assert(!(await report.innerText()).includes('Hidden detail'))
  await refresh.click()
  await trees.getByRole('link').first().waitFor()
  await page.keyboard.press('Escape')
  await report.waitFor({ state: 'hidden' })
  await storage.getByText(/of 1 GiB/).waitFor()
  await shot()
  const proxy = await collaborator(browser, repo, owner)
  await proxy.goto('https://subfloor.example.ts.net' + admin)
  await proxy.getByText(/of 1 GiB/).waitFor()
  assert.equal(await button('Check disk usage', proxy).count(), 0)
  await proxy.close()
  assert.deepEqual(issues, [])
  console.log('✓ Partial and unknown readings, synthetic full quotas, retry, linked owner isolation and phone layouts')
} catch (error) {
  console.error(page.url(), issues, (await page.locator('body').innerText()).slice(-1400))
  throw error
} finally {
  await browser.close()
}
