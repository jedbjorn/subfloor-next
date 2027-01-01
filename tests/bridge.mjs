// Driven by integration.py --bridge-ui. Only loopback and the disposable fixture's private socket.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { collaborator } from './sharing.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, other, guest, repo, vm, spare, local, check } = JSON.parse(payload)
const url = 'http://127.0.0.1:' + port
const env = 'projects/' + project + '/environments'
const projectURL = '/?project=' + project + '&tab=admin&admin=Environments'
const guestURL = 'https://subfloor.example.ts.net' + projectURL
const serverURL = url + '/?project=' + other + '&tab=admin&admin=Server'
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const desktop = { width: 1440, height: 1040 }
const phone = { width: 390, height: 844 }
const narrow = { width: 320, height: 700 }
const owner = await browser.newPage({ viewport: desktop })
const admin = await collaborator(browser, repo, guest)
const issues = []
const probes = []
const privatePaths = []
for (const tab of [owner, admin]) {
  tab.setDefaultTimeout(7500)
  tab.on('pageerror', e => issues.push(e.message))
  tab.on('request', r => {
    const path = new URL(r.url()).pathname
    if (path.endsWith('/check')) probes.push(path)
    if (path.endsWith('/runs') && r.method() === 'POST') issues.push('Unexpected model turn')
    if (tab === admin && path.startsWith('/api/machines')) privatePaths.push(path)
  })
}
const button = (scope, name) => scope.getByRole('button', { name, exact: true })
const card = (scope, name) => scope.getByRole('article', { name, exact: true })
const dialog = tab => tab.getByRole('dialog')
const panel = admin.getByRole('region', { name: 'Dev machine request' })
const request = owner.getByRole('region', { name: 'Dev machine requests' })
const note = 'Include Git and a POSIX shell for the regression suite.'
const blocked = 'Pair a Windows device with Revit first.'
const answer = 'Save your test command and check the runner before switching.'
const shared = card(owner, 'Shared Linux')
const offered = card(admin, 'Shared Linux')
const message = admin.getByLabel('Message', { exact: true })
const draft = dialog(admin)
const review = dialog(owner)
async function api(path, data) {
  const res = data ? await owner.request.post(url + '/api/' + path, { data })
    : await owner.request.get(url + '/api/' + path)
  assert(res.ok(), await res.text())
  return res.json()
}
async function shot(tab, name) {
  await tab.evaluate(() => document.fonts.ready)
  const overflow = await tab.locator('body, main, .page-body, .record, .page-toolbar, dialog, dialog .body, .composer')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  if (name && process.env.SF_SCREENSHOTS) {
    await tab.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
  }
}
async function confirm(tab, name) {
  await button(dialog(tab), name).click()
  await dialog(tab).waitFor({ state: 'hidden' })
}
async function stale(tab, name) {
  await button(dialog(tab), name).click()
  await dialog(tab).getByRole('alert').waitFor()
  assert(await button(dialog(tab), name).isDisabled())
  await confirm(tab, 'Cancel')
}

try {
  await admin.goto(guestURL)
  await admin.getByRole('button', { name: /^Switch project, current project / }).waitFor()
  assert.equal(await button(admin, 'Request a dev machine').count(), 0)
  assert.equal(await button(admin, 'Admin').count(), 0)
  await owner.goto(url + projectURL)
  await button(owner, 'Add environment').waitFor()
  await button(owner, 'Request a dev machine').click()
  await review.getByLabel(/Setup note/).fill('Local owner test')
  await confirm(owner, 'Send request')
  await button(owner, 'Review on Server').waitFor()
  await api('projects/' + project + '/members', { login: guest, role: 'admin' })
  await admin.goto(guestURL.replace('Environments', 'Server'))
  await panel.getByText('Local owner test').waitFor()
  assert.equal(await button(admin, 'Server').count(), 0)
  assert.equal(await button(admin, 'Add environment').count(), 0)
  await button(admin, 'Cancel request').click()
  await confirm(admin, 'Cancel request')
  await button(admin, 'Request a dev machine').waitFor()
  await button(owner, 'Change request').click()
  await stale(owner, 'Save changes')
  await button(owner, 'Request a dev machine').waitFor()
  assert.equal((await api(env)).request, null)
  console.log('✓ Member denial, local owner request, remote cancellation and stale editor protection.')

  await button(admin, 'Request a dev machine').click()
  await draft.getByLabel('Machine type').selectOption('tailscale')
  await draft.getByLabel('Operating system').selectOption('windows')
  await draft.getByLabel('Revit add-in').check()
  assert(await draft.getByRole('checkbox', { name: /Windows/ }).isChecked())
  assert(await draft.getByRole('checkbox', { name: /Windows/ }).isDisabled())
  assert.equal(await draft.getByLabel('PostgreSQL').count(), 0)
  await draft.getByLabel(/Setup note/).fill('Use a sandbox for the Revit add-in.')
  await draft.getByText(/project admins and server owner/).waitFor()
  await controls(admin)
  await shot(admin, 'phone-request')
  await admin.setViewportSize(narrow)
  await shot(admin)
  await admin.setViewportSize(phone)
  await confirm(admin, 'Send request')
  await panel.getByText(/Waiting for owner/).waitFor()
  assert.deepEqual((await api(env)).request.packs, ['revit', 'windows'])
  assert.equal((await api('projects/' + other + '/environments')).request, null)
  await owner.goto(serverURL)
  await request.getByText(/No additional Windows machines/).waitFor()
  await button(request, 'Needs setup').click()
  assert(await button(review, 'Send answer').isDisabled())
  await review.getByLabel(/Answer/).fill(blocked)
  await shot(owner, 'needs-setup')
  await confirm(owner, 'Send answer')
  await button(panel, 'Refresh request').click()
  await panel.getByText(new RegExp(blocked)).waitFor()
  await shot(admin, 'phone-needs-setup')
  await button(panel, 'Ask ADM').click()
  assert.match(await message.inputValue(), /Revit add-in/)
  assert.match(await message.inputValue(), new RegExp(blocked))
  assert.doesNotMatch(await message.inputValue(), /Invoices|private-|runner-fixture/)
  assert.equal(new URL(admin.url()).searchParams.get('draft'), 'ADM')
  assert(!admin.url().includes('Revit'))
  await shot(admin, 'phone-adm-draft')
  await message.fill('Preserve this private draft')
  await admin.goBack()
  await button(panel, 'Open ADM draft').click()
  assert.equal(await message.inputValue(), 'Preserve this private draft')
  await admin.goBack()
  console.log('✓ Compatible dependencies, audience disclosure, blocked response and unsent, editable ADM draft.')

  await button(panel, 'Ask again').click()
  await draft.getByLabel('Machine type').selectOption('vm')
  await draft.getByLabel('Operating system').selectOption('linux')
  await draft.getByRole('checkbox', { name: 'Linux' }).check()
  await draft.getByLabel(/Setup note/).fill('For tests')
  await confirm(admin, 'Send request')
  await button(panel, 'Change request').click()
  await draft.getByLabel(/Setup note/).fill(note)
  await confirm(admin, 'Save changes')
  await panel.getByText(note).waitFor()
  assert.deepEqual((await api(env)).request.packs, ['linux'])
  await shot(admin, 'phone-pending')
  await button(owner, 'Refresh counts').click()
  await request.getByText(note).waitFor()
  await button(request, 'Compare machines').click()
  assert.equal(new URL(owner.url()).searchParams.get('target'), project)
  const recommended = card(owner, 'Build lab')
  await recommended.getByText(/Recommended at last refresh/).waitFor()
  await shared.getByText(/Work assigned/).waitFor()
  const counts = shared.getByRole('row').filter({ hasText: 'Invoices' }).getByRole('cell')
  assert.deepEqual(await counts.allTextContents(), ['1', '0', '0'])
  const paused = card(owner, 'Tooling VM')
  await paused.getByText(/Missing Linux tools/).waitFor()
  await paused.getByText(/Installing the toolchain/).waitFor()
  assert.equal(await owner.getByText(/Recommended at last refresh/).count(), 1)
  assert.equal(await card(owner, 'Local').count(), 0)
  assert.doesNotMatch(await owner.getByRole('main').innerText(), /private-|Preserve this|calculator.py/)
  assert.deepEqual(probes, [])
  await shot(owner, 'compare')
  await owner.setViewportSize(phone)
  await shot(owner, 'phone-compare')
  await owner.setViewportSize(narrow)
  await shot(owner)
  await owner.setViewportSize(desktop)
  await owner.clock.setFixedTime(new Date(Date.now() + 301000))
  await recommended.getByText(/Check needed/).waitFor()
  assert.equal(await owner.getByText(/Recommended at last refresh/).count(), 0)
  await owner.clock.setFixedTime(new Date())
  await button(recommended, 'Offer machine').click()
  // A rename keeps revision 1. Changing the runner invalidates the open offer.
  const registration = { name: 'New lab', kind: 'tailscale', platform: 'linux', address: 'build-lab', runner: 'build-lab' }
  await api('machines/' + spare, { revision: 1, registration })
  await api('machines/' + spare, { revision: 1, registration: { ...registration, runner: 'new-runner' } })
  await stale(owner, 'Offer machine')
  await card(owner, 'New lab').getByText(/Check needed/).waitFor()
  assert.equal((await api(env)).environments.length, 1)
  console.log('✓ Cross-project comparison, checks, missing tools, pause, assignments, expiry and changed registration.')

  await button(shared, 'Offer machine').click()
  await review.getByLabel(/Answer/).fill(answer)
  await shot(owner, 'offer')
  await confirm(owner, 'Offer machine')
  await owner.getByText(/Shared Linux attached to Calculator/).waitFor()
  assert.deepEqual(probes, [])
  await button(panel, 'Refresh request').click()
  await panel.getByText(new RegExp(answer)).waitFor()
  await card(admin, 'Local').getByText('Active dev').waitFor()
  await offered.getByText('No verification command').waitFor()
  await offered.getByText('Not ready', { exact: true }).waitFor()
  const before = (await api(env)).environments
  assert.deepEqual(before.map(e => [e.id, e.verify, e.active, e.packs]), [[local, check, true, []], [vm, '', false, ['linux']]])
  assert.doesNotMatch(await admin.getByRole('main').innerText(), /Invoices|private-|runner-fixture|In flight|Follow-ups/)
  await shot(admin, 'phone-offered')
  await admin.setViewportSize(desktop)
  await shot(admin, 'offered')
  await button(panel, 'Set up check').click()
  await draft.getByLabel(/Verification command/).fill(check + '\necho shared-runner')
  await confirm(admin, 'Save changes')
  await offered.getByText(/echo shared-runner/).waitFor()
  await Promise.all([admin.waitForResponse('**/' + vm + '/check'), button(offered, 'Check Shared Linux').click()])
  await offered.getByText('Offline', { exact: true }).waitFor()
  await offered.getByText('The test box identity could not be verified.', { exact: true }).waitFor()
  assert.doesNotMatch(await offered.innerText(), /Test setup prepares and checks the runner/)
  assert.deepEqual(probes, ['/api/' + env + '/' + vm + '/check'])
  await button(offered, 'Use for dev').click()
  await confirm(admin, 'Use for dev')
  await offered.getByText('Active dev').waitFor()
  console.log('✓ Offer, Configure and Check preserve the dev target. Use for dev switches it.')

  // The private socket fixture has no push notifications. The open form must fail closed.
  await button(panel, 'Ask again').click()
  await draft.getByLabel(/Setup note/).fill('Outdated admin session')
  await api('projects/' + project + '/members', { login: guest, role: 'user' })
  const [denied] = await Promise.all([admin.waitForResponse('**/environments/request'), button(draft, 'Send request').click()])
  assert.equal(denied.status(), 403)
  await panel.waitFor({ state: 'hidden' })
  await draft.waitFor({ state: 'hidden' })
  assert.equal((await api(env)).request.answer, answer)
  assert(!(await admin.locator('body').innerText()).includes(answer))
  assert.deepEqual(privatePaths, [])
  assert.deepEqual(issues, [])
  console.log('✓ Demotion blocks a stale form and removes the project request from view.')
} catch (error) {
  console.error(issues, probes, privatePaths)
  for (const tab of [owner, admin]) console.error(tab.url(), (await tab.locator('body').innerText()).slice(-1800))
  throw error
} finally {
  await browser.close()
}
