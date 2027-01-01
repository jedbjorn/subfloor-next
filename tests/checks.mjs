// Driven by integration.py --checks against its disposable private host.
import { strict as assert } from 'node:assert'
import { collaborator } from './sharing.mjs'
import { moreOptions } from './launch_options.mjs'
import { launch } from './page.mjs'

const [port, phase, payload] = process.argv.slice(2)
const { project, other, guest, repo, verify, drive, extra, old, direct, blocked, build, sprint, original, repaired } = JSON.parse(payload)
const browser = await launch('--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1')
const origin = 'http://127.0.0.1:' + port
const projectURL = origin + '/?project=' + project
const admin = '&tab=admin&admin=Environments'
const desktop = { width: 1366, height: 900 }
const phone = { width: 390, height: 844 }
const page = await browser.newPage({ viewport: desktop, serviceWorkers: 'block' })
page.setDefaultTimeout(9000)
const issues = []
page.on('pageerror', e => issues.push(e.message))
const button = (name, scope = page) => scope.getByRole('button', { name, exact: true })
const dialog = page.getByRole('dialog')
const configure = button('Configure')
const save = button('Save changes', dialog)
const expand = dialog.locator('summary').filter({ hasText: 'Additional checks' })
const names = ['Verification', ...extra.map(c => c.label)]
const sequence = names.join(' → ')
const label = i => dialog.getByLabel('Check ' + i + ' name')
const script = i => dialog.getByLabel('Check ' + i + ' script')
const results = (scope = page) => scope.getByRole('list', { name: 'Verification results' })
const round = i => page.getByRole('article', { name: 'Round ' + i })
const go = id => page.goto(projectURL + '&review=' + id)
async function shot(name) {
  await page.evaluate(() => document.fonts.ready)
  const overflow = await page.locator('body, main, dialog, dialog .body, dialog .rows, .review, ol[aria-label="Verification results"], .record')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [])
  if (name && process.env.SF_SCREENSHOTS) {
    await page.mouse.move(0, 0)
    await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations: 'disabled' })
  }
}
// A form reads what is saved right before it sends.
const environments = r => r.request().method() === 'POST' && r.url().endsWith('/projects/' + project + '/environments')
async function configureChecks() {
  const member = await collaborator(browser, repo, guest)
  member.on('pageerror', e => issues.push(e.message))
  await member.goto('https://subfloor.example.ts.net/?project=' + project + admin)
  await button('Configure', member).click()
  const memberDialog = member.getByRole('dialog')
  await memberDialog.getByLabel(/Verification command/).fill('exit 1')
  await page.goto(projectURL + admin)
  await configure.click()
  const add = button('Add check')
  assert(!await add.isVisible())
  await expand.click()
  for (const [i, check] of [extra[1], extra[0], extra[2]].entries()) {
    await add.click()
    assert(await save.isDisabled())
    await label(i + 1).fill(check.label)
    await script(i + 1).fill(check.script)
  }
  await button('Move check 1 down').click()
  assert.equal(await script(2).inputValue(), extra[1].script)
  await button('Move check 2 up').click()
  await button('Move check 2 up').click()
  await add.click()
  for (let i = 5; i <= 12; i++) await add.click()
  assert(await add.isDisabled())
  for (let i = 12; i >= 5; i--) await button('Remove check ' + i).click()
  assert(await add.isEnabled())
  await script(4).fill('exit 0')
  for (const bad of ['Verification', 'Live drive', 'syntax ', '<button>', 'x'.repeat(41)]) {
    await label(4).fill(bad)
    assert(await save.isDisabled())
  }
  await label(4).fill('T'.repeat(40))
  assert(await save.isEnabled())
  await script(4).fill('é'.repeat(4097))
  assert(await save.isDisabled())
  await page.setViewportSize({ width: 320, height: 720 })
  await shot()
  await button('Remove check 4').click()
  await expand.getByText(sequence).waitFor()
  const primary = dialog.getByLabel(/Verification command/)
  await primary.fill('')
  assert(await save.isDisabled())
  await primary.fill(verify)
  await dialog.getByLabel(/Live drive script/).fill(drive)
  await page.setViewportSize(phone)
  await expand.evaluate(el => { el.scrollIntoView({ block: 'start' }); el.closest('.body').scrollBy(0, -16) })
  await shot('checks-configure-phone')
  await page.setViewportSize(desktop)
  await dialog.locator('.body').evaluate(el => el.scrollTop = 0)
  await shot('checks-configure')
  const [first] = await Promise.all([page.waitForResponse(environments), save.click()])
  const kept = first.request().postDataJSON()
  await dialog.waitFor({ state: 'hidden' })
  await page.getByText(sequence).waitFor()
  // A form that was opened before the other one saves the command it changed. The checks, the
  // order and the live drive saved meanwhile stay.
  assert.equal(await memberDialog.getByLabel(/Verification command/).inputValue(), 'exit 1')
  await button('Save changes', memberDialog).click()
  await memberDialog.waitFor({ state: 'hidden' })
  const both = (await (await page.request.get(origin + '/api/projects/' + project + '/environments')).json())
    .environments.find(e => e.id === kept.id)
  assert.deepEqual([both.verify, both.named_checks, both.live_drive], ['exit 1', kept.named_checks, kept.live_drive])
  await member.getByText(sequence).waitFor()
  assert((await page.request.post(origin + '/api/projects/' + project + '/environments', { data: kept })).ok())
  await member.getByText(sequence).waitFor()
  await button('Configure', member).click()
  await memberDialog.locator('summary').filter({ hasText: 'Additional checks' }).click()
  assert.equal(await memberDialog.getByLabel('Check 1 script').inputValue(), extra[0].script)
  const demote = await page.request.post(origin + '/api/projects/' + project + '/members', { data: { login: guest, role: 'user' } })
  assert(demote.ok())
  // Already the reading before the save is refused.
  const [refused] = await Promise.all([member.waitForResponse('**/projects/' + project + '/environments'),
    button('Save changes', memberDialog).click()])
  assert.equal(refused.status(), 403)
  await memberDialog.waitFor({ state: 'hidden' })
  await member.close()
  console.log('✓ Four-check limit, validation, order, concurrent edit and revoked project admin.')

  await button('Add-ons').click()
  for (const name of ['Add Linux', 'Remove Linux']) {
    await button(name).click()
    await button(name, dialog).click()
    await dialog.waitFor({ state: 'hidden' })
  }
  await page.goto(projectURL + '&tab=settings')
  await page.getByText(sequence).waitFor()
  const command = page.getByLabel('Verification command', { exact: true })
  await command.fill('')
  const formSave = button('Save changes', page.locator('form').filter({ has: command }))
  assert(await formSave.isDisabled())
  await command.fill(verify)
  await button('Small team').click()
  await formSave.click()
  await page.getByText('Saved', { exact: true }).waitFor()
  await page.goto(projectURL)
  await button('Build').click()
  await button('Review and Live drive').click()
  await dialog.getByText(sequence).waitFor()
  await button('Cancel', dialog).click()
  await page.goto(projectURL + '&tab=sprints')
  await button('Start sprint').click()
  await moreOptions(dialog)
  await dialog.getByText(sequence).waitFor()
  await shot('checks-sprint')
  await page.goto(origin + '/?project=' + other + admin)
  await configure.click()
  await expand.click()
  assert.equal(await label(1).count(), 0)
  assert.doesNotMatch(await page.locator('body').innerText(), /Regression tests|Negative inputs/)
  console.log('✓ Add-ons and Settings preserve the command, Live drive and checks. Build and Sprint previews show their order.')
}

// Each result is one mark in the row; its word is the accessible name.
const marks = list => list.locator('strong [data-status]').evaluateAll(nodes => nodes.map(node => node.getAttribute('aria-label')))

// reviewed: what failed was red before the change too, and REV judges it, so
// the next check still ran. Without a review the rest is skipped.
async function verifyResults(scope, passed, reviewed = true) {
  const list = results(scope)
  await list.waitFor()
  assert.deepEqual(await list.locator('bdi').allTextContents(), names)
  assert.deepEqual(await marks(list), passed ? names.map(() => 'Passed') : ['Passed', 'Passed', 'Failed', reviewed ? 'Passed' : 'Skipped'])
  const elapsed = await list.locator('li > span').allTextContents()
  assert(elapsed.slice(0, passed || reviewed ? 4 : 3).every(text => /\d+ ?m?s/.test(text)))
  if (!passed && !reviewed) assert.equal(elapsed[3], '—')
  assert(await list.locator('time').evaluateAll(nodes => nodes.length === 4 && nodes.every(n => Date.parse(n.dateTime))))
  assert(!await list.getByText('private-step').count())
}

async function reviewChecks() {
  await go(old)
  await page.getByLabel('Select run').waitFor()
  assert.equal(await results().count(), 0)
  await go(blocked)
  await results().waitFor()
  assert.deepEqual(await marks(results()), ['Blocked', 'Skipped', 'Skipped', 'Skipped'])
  await go(direct)
  await verifyResults(page, false, false)
  await page.getByText(/Candidate tree ·/).waitFor()
  await shot('checks-direct')
  const log = page.getByText('Passed <img src=invalid>', { exact: false })
  assert(!await log.isVisible())
  await page.getByText('Verification log', { exact: true }).click()
  await log.waitFor()
  assert.equal(await page.locator('img[src=invalid]').count(), 0)
  assert(!await button('Git handoff').count())
  await go(build)
  await page.getByRole('region', { name: 'Build review' }).waitFor()
  await verifyResults(round(2), true)
  const earlier = page.locator('summary').filter({ hasText: 'Round 1 · Changes requested' })
  await earlier.click()
  await verifyResults(round(1), false)
  await round(1).getByText('Regression tests failed before this change too.').waitFor()
  await round(2).evaluate(el => el.scrollIntoView({ block: 'start' }))
  await shot('checks-build')
  console.log('✓ Legacy results stay unchanged. Real failure and skipped steps survive misleading log text and a successful repair.')

  assert((await page.request.post(origin + '/api/preferences', { data: { theme: 'Light' } })).ok())
  await page.setViewportSize(phone)
  await go(sprint)
  await page.locator('[data-theme=Light]').first().waitFor()
  await page.getByRole('region', { name: 'Sprint review' }).waitFor()
  await verifyResults(round(2), true)
  await earlier.click()
  await verifyResults(round(1), false)
  await round(2).getByText(/Live drive · Passed/).waitFor()
  for (const [i, tree] of [[1, original], [2, repaired]]) {
    await round(i).getByText(new RegExp('Candidate ' + tree.slice(0, 10))).waitFor()
  }
  await round(1).evaluate(el => el.scrollIntoView({ block: 'start' }))
  await shot('checks-original-phone')
  await round(2).evaluate(el => el.scrollIntoView({ block: 'start' }))
  await shot('checks-repair-phone')
  await page.setViewportSize({ width: 320, height: 720 })
  await shot()
  await page.setViewportSize(desktop)
  await round(2).evaluate(el => el.scrollIntoView({ block: 'start' }))
  await shot('checks-review')
  await button('Git handoff').click()
  const after = dialog.getByRole('region', { name: 'Check after the merge' })
  await after.getByText('Dev check passed').waitFor()
  await verifyResults(after, true)
  await after.getByText('Live drive log · Passed').waitFor()
  await shot('checks-integration')
  await page.setViewportSize(phone)
  await after.evaluate(el => el.scrollIntoView({ block: 'start' }))
  await shot('checks-integration-phone')
  console.log('✓ Sprint rounds keep their own receipts. The check after the merge is shown apart with separate Live drive.')

  await page.goto(projectURL + admin)
  await configure.click()
  await expand.click()
  assert.equal(await script(2).inputValue(), extra[1].script)
  assert.equal(await dialog.getByLabel(/Live drive script/).inputValue(), drive)
  for (let i = 3; i; i--) await button('Remove check ' + i).click()
  await save.click()
  await dialog.waitFor({ state: 'hidden' })
  await go(sprint)
  await verifyResults(round(2), true)
  await page.getByText(/The dev target changed/).waitFor()
  console.log('✓ CLI updates reach Configure. Removing the checks preserves recorded evidence.')
}

try {
  if (phase === 'configure') await configureChecks()
  else await reviewChecks()
  assert.deepEqual(issues, [])
} catch (error) {
  console.error(page.url(), issues, (await page.locator('body').innerText()).slice(-1800))
  throw error
} finally {
  await browser.close()
}
