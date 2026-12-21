// Driven by integration.py --diagnostics-ui with disposable loopback HTTP and a private fixture socket.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { collaborator } from './sharing.mjs'
import { openHelp, helpUrl } from './help.mjs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, data] = process.argv.slice(2)
const { project, other, guest, repo, revision, second } = JSON.parse(data)
const url = 'http://127.0.0.1:' + port
const services = id => '/?project=' + id + '&tab=admin&admin=Services'
const diagnostics = id => url + '/api/projects/' + id + '/diagnostics'
const runs = url + '/api/projects/' + project + '/runs'
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const desktop = { width: 1366, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop, serviceWorkers: 'block' })
page.setDefaultTimeout(7500)
const issues = []
const calls = []
const attempts = []
const marker = 'synthetic-unsafe-text@example.test'
page.on('pageerror', e => issues.push(e.message))
page.on('request', r => {
  if (r.url().includes('/diagnostics')) calls.push(r)
  if (r.url().endsWith('/runs')) attempts.push(r.postDataJSON())
})
await page.route('**/*', route => {
  const request = route.request()
  if (new URL(request.url()).origin === url) return route.continue()
  issues.push('Unexpected request outside fixture')
  return route.abort()
})
const dialog = page.getByRole('dialog')
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const click = name => button(name, dialog).click()
const preview = dialog.getByLabel('Message to ADM')
const ordinary = page.getByLabel('Message', { exact: true })
async function shot(name) {
  await page.evaluate(() => document.fonts.ready)
  const overflow = await page.locator('body, main, .page-body, .page-toolbar, dialog, dialog .body, dialog table, dialog pre')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  if (name && process.env.SF_SCREENSHOTS) {
    await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
  }
}
async function open() {
  await button('Production health').click()
  await dialog.getByRole('table').waitFor()
}
async function expectHidden() {
  await dialog.getByRole('alert').waitFor()
  assert(!await dialog.getByRole('table').count())
  assert(!await preview.count())
  assert(!await button('Ask ADM').count())
  assert(!(await dialog.innerText()).includes(marker))
}
async function refresh() {
  await click('Refresh summary')
  await dialog.getByRole('table').waitFor()
}

try {
  const remote = await collaborator(browser, repo, guest)
  remote.on('pageerror', e => issues.push(e.message))
  remote.on('request', r => { if (r.url().includes('/diagnostics')) issues.push('Remote access') })
  await remote.goto('https://subfloor.example.ts.net' + services(project))
  await remote.getByRole('region', { name: 'Project inventory' }).waitFor()
  assert(!await button('Production health', remote).count())
  await remote.close()

  await page.goto(url + '/?project=' + project + '&draft=ADM')
  await ordinary.fill('Keep my existing question')
  await button('Admin').click()
  await button('Services').click()
  await button('Production health').waitFor()
  assert.equal(calls.length, 0)
  await open()
  assert.equal(calls.length, 1)
  await dialog.getByText(/Imported · 1h \d+m old at .* UTC/).waitFor()
  const rows = await dialog.getByRole('row').evaluateAll(rows => rows.map(row => [...row.cells].map(cell => cell.textContent)))
  assert.deepEqual(rows, [
    ['Errors', 'Latest', 'Prior', 'Change'],
    ['timeout', '19', '12', '+7'], ['upstream', '2', '3', '-1'], ['database', '9', '9', '0'],
    ['application', '3', '0', '+3'], ['other', '0', '1', '-1'],
  ])
  await shot('diagnostics')
  await page.setViewportSize(phone)
  await shot('phone-diagnostics')
  assert(!await dialog.locator('input[type=file]').count())
  assert.equal(calls.length, 1)
  console.log('✓ Manual local owner view, imported age, categorized changes and no browser upload or remote admin entry.')

  const endpoint = diagnostics(project)
  const summary = await (await page.request.get(endpoint)).json()
  await page.setViewportSize({ width: 320, height: 720 })
  const extreme = structuredClone(summary)
  for (const key of Object.keys(extreme.delta)) {
    extreme.current.errors[key] = 1000000
    extreme.previous.errors[key] = 0
    extreme.delta[key] = 1000000
  }
  await page.route(endpoint, route => route.fulfill({ json: extreme }), { times: 1 })
  await click('Refresh summary')
  await dialog.getByText('+1000000').first().waitFor()
  await shot()
  await page.setViewportSize(desktop)
  for (const json of [{ ...summary, project_id: other },
    { ...summary, current: { ...summary.current, version: marker } },
    { ...summary, delta: { ...summary.delta, timeout: marker } }]) {
    await page.route(endpoint, route => route.fulfill({ json }), { times: 1 })
    await click('Refresh summary')
    await expectHidden()
    await refresh()
  }
  await page.route(endpoint, route => route.fulfill({ status: 403, json: { error: marker } }), { times: 1 })
  await click('Ask ADM')
  await expectHidden()
  await refresh()
  console.log('✓ Invalid values, cross-project data and lost access hide the report without reflecting payloads.')

  await click('Ask ADM')
  await preview.waitFor()
  const draft = await preview.inputValue()
  assert.match(draft, /Imported production summary · 1h \d+m old at .* UTC/)
  assert.match(draft, /timeout \+7, upstream -1, database 0, application \+3, other -1/)
  for (const forbidden of [project, other, revision, repo, guest, 'Keep my existing question', marker]) {
    assert(!draft.includes(forbidden))
  }
  assert(!(await page.evaluate(() => JSON.stringify([location.href, history.state, sessionStorage, localStorage]))).includes('2.4.0'))
  await dialog.getByText(/Model fees may apply.*stays in private chat/).waitFor()
  await shot('diagnostics-draft')
  await click('Discard draft')
  await click('Close')
  await button('Chats').click()
  await ordinary.waitFor()
  assert.equal(await ordinary.inputValue(), 'Keep my existing question')
  await button('Admin').click()
  await button('Services').click()
  await open()
  await click('Ask ADM')
  await preview.fill('')
  assert(await button('Send to ADM').isDisabled())
  const edited = draft + '\nWhich test should I start with?'
  await preview.fill(edited)
  const docs = 'admin.html#bring-in-a-production-health-summary'
  const guide = await openHelp(page, dialog.locator('a[href="' + helpUrl(docs) + '"]'), docs)
  await guide.getByText(/cli diagnostics import/).first().waitFor()
  await guide.close()
  assert.equal(await preview.inputValue(), edited)
  assert.equal(attempts.length, 0)
  assert(calls.every(request => request.method() === 'GET'))

  // No automatic resend. The explicit retry checks the source again and reuses the same ID.
  await page.route(runs, route => route.abort(), { times: 1 })
  const before = calls.length
  await click('Send to ADM')
  await button('Retry original request').waitFor()
  assert.equal(attempts.length, 1)
  assert.equal(calls.length, before + 1)
  const [submitted] = await Promise.all([page.waitForResponse(runs), click('Retry original request')])
  assert(submitted.ok())
  const receipt = await submitted.json()
  await page.waitForURL(u => u.searchParams.get('conversation') === receipt.conversation_id)
  assert.equal(calls.length, before + 2)
  assert.equal(attempts.length, 2)
  assert.deepEqual(attempts[1], attempts[0])
  const { prompt, kind, role, conversation_id, wake_on_jobs } = attempts[1]
  assert.deepEqual([prompt, kind, role, conversation_id, wake_on_jobs], [edited, 'ask', 'ADM', null, false])
  await button('New chat').click()
  await ordinary.waitFor()
  assert.equal(await ordinary.inputValue(), 'Keep my existing question')
  console.log('✓ Isolated editable draft, explicit send and retry of one private ADM Ask. Existing draft preserved.')

  const light = await page.request.post(url + '/api/preferences', { data: { theme: 'Light' } })
  assert(light.ok())
  await page.goto(url + services(project))
  await page.locator('[data-theme=Light]').first().waitFor()
  await open()
  await shot('diagnostics-light')
  await page.setViewportSize(phone)
  await click('Clear summary')
  await dialog.getByText(/permanently.*Private chats and external exports stay/).waitFor()
  await shot('phone-diagnostics-clear')
  await click('Cancel')
  assert(calls.every(request => request.method() === 'GET'))
  await page.route(endpoint + '/clear', route => route.fulfill({ status: 409, json: { error: marker } }), { times: 1 })
  await click('Clear summary')
  await click('Clear summary')
  await expectHidden()
  await dialog.getByText(/changed or expired/).waitFor()
  await refresh()
  await click('Clear summary')
  const [clear] = await Promise.all([page.waitForRequest(endpoint + '/clear'), click('Clear summary')])
  assert.deepEqual(clear.postDataJSON(), { revision })
  await dialog.getByText('Summary cleared.').waitFor()
  assert(!await button('Ask ADM').count())
  assert.equal(await dialog.locator('pre, details').count(), 0)
  await dialog.getByText(/No logs, credentials or personal data/).waitFor()
  await shot('phone-diagnostics-empty')
  const current = await (await page.request.get(endpoint)).json()
  await page.evaluate(() => {
    window.copied = []
    Object.defineProperty(navigator, 'clipboard', { value: {
      writeText: async text => {
        if (window.copied.length === 2) throw Error('Clipboard unavailable')
        window.copied.push(text)
      },
    } })
  })
  await click('Copy import command')
  await click('Copy example')
  const [command, sample] = await page.evaluate(() => window.copied)
  assert.equal(command, './scripts/subfloor cli diagnostics import ' + project + ' --revision ' + current.revision + ' < safe-export.json')
  assert.equal(JSON.parse(sample).project_id, project)
  await click('Copy import command')
  await dialog.getByText(/Copy failed/).waitFor()
  assert.deepEqual(await dialog.locator('code').allTextContents(), [project, current.revision])
  await click('Close')
  await button('Production health').click()
  await dialog.getByText(/No imported summary/).waitFor()
  assert(!await dialog.getByRole('table').count())

  await page.goto(url + services(other))
  await open()
  await dialog.getByText(/counter reset or incomplete coverage/).waitFor()
  assert(!await dialog.getByRole('columnheader', { name: 'Change' }).count())
  await shot('phone-diagnostics-coverage')
  await click('Ask ADM')
  await preview.waitFor()
  const incomplete = await preview.inputValue()
  assert.match(incomplete, /availability unknown · coverage partial/)
  assert.match(incomplete, /No comparison/)
  assert(!incomplete.includes('2.4.0'))
  await shot('phone-diagnostics-draft')
  // An operator cleared the source after the preview was opened.
  const forget = await page.request.post(diagnostics(other) + '/clear', { data: { revision: second } })
  assert(forget.ok())
  await click('Send to ADM')
  await expectHidden()
  await dialog.getByText(/changed or expired/).waitFor()
  assert.equal(attempts.length, 2)
  assert(!calls.some(request => request.url().endsWith('/import')))
  assert.deepEqual(issues, [])
  console.log('✓ Clear confirmation, expiry guidance, coverage caveats and stale draft rejection on phone and desktop.')
} finally {
  await browser.close()
}
