import { strict as assert } from 'node:assert'
import { pickModel, modelValue, pickPreset } from './model_field.mjs'
import { moreOptions } from './launch_options.mjs'

// Runs against the real candidate, saved HTTP interaction and optional browser
// captures in sprint_report.py. The operator stays in the same authenticated tab.
export async function reportUI(page, url, { project, run, analytics = false }, shot) {
  const flagTitle = analytics ? 'Clarify the session count label' : 'Clarify the print label'
  const docTitle = analytics ? 'Cross-project token analytics' : 'Calculating an estimate'
  const specTitle = analytics ? 'Count sessions per project' : 'Two-line estimate totals'
  const link = url + '/?project=' + project + '&review=' + run
  const review = page.getByRole('region', { name: 'Sprint review' })
  const round = number => review.getByRole('article', { name: 'Round ' + number })
  await page.goto(link)
  await review.locator('.status').filter({ hasText: 'Sprint concluded' }).waitFor()
  await review.getByText(analytics ? /The dashboard shows 4 sessions and 48,000 tokens/ : /same two items.*€360.*€600/).waitFor()
  const flag = review.getByRole('button', { name: new RegExp('^Flag #\\d+ · ' + flagTitle + '$') })
  await flag.waitFor()
  await shot('sprint-summary')
  await page.setViewportSize({ width: 390, height: 844 })
  await shot('phone-sprint-summary')
  assert(await review.evaluate(el => el.scrollWidth <= el.clientWidth + 1))
  await page.setViewportSize({ width: 1366, height: 940 })
  await review.locator('summary').filter({ hasText: /Round 1/ }).click()
  const proofs = []
  const rounds = analytics
    ? [[2, 'Passed', 'Dashboard · 4 sessions · 48,000 tokens'], [1, 'Failed', 'Dashboard · 3 sessions · 36,000 tokens']]
    : [[2, 'Passed', 'Estimate total · €600'], [1, 'Failed', 'Estimate total · €360']]
  for (const [number, result, total] of rounds) {
    const item = round(number)
    const log = item.locator('summary').filter({ hasText: 'Interaction log' })
    assert((await log.innerText()).includes(result))
    await log.click()
    assert((await item.innerText()).includes(total))
    await log.click()
    if (await item.locator('a[data-output]').count()) {
      const file = item.locator('a[data-output]').filter({ hasText: analytics ? 'analytics.png' : 'estimate.png' })
      proofs.push(await file.getAttribute('data-output'))
      // Copy Link and a modified click use the actual href, unlike an
      // ordinary click which is intercepted by the workspace router.
      const target = new URL(await file.getAttribute('href'), page.url())
      assert.equal(target.searchParams.get('output'), proofs.at(-1))
      assert(!target.searchParams.has('review'), 'A proof cannot carry a second, conflicting review selector')
      const fresh = await page.context().browser().newPage({ viewport: { width: 390, height: 844 } })
      try {
        await fresh.goto(target.href)
        const image = fresh.locator('dialog img')
        await image.waitFor()
        assert.equal(await image.getAttribute('src'), '/api/outputs/' + proofs.at(-1))
        await fresh.waitForFunction(() => document.querySelector('dialog img')?.naturalWidth === 940)
      } finally {
        await fresh.close()
      }
      await file.click()
      await page.waitForFunction(() => document.querySelector('dialog img')?.naturalWidth === 940)
      await shot('sprint-proof-' + number)
      await page.getByRole('button', { name: 'Close', exact: true }).click()
      await review.waitFor()
      if (!await round(1).isVisible()) await review.locator('summary').filter({ hasText: /Round 1/ }).click()
    } else await item.getByText('No proof files captured.').waitFor()
  }
  if (proofs.length) assert.equal(new Set(proofs).size, 2)
  await round(2).evaluate(el => el.scrollIntoView())
  await shot('sprint-evidence')
  await flag.click()
  assert.equal(await page.getByLabel('Flag title').inputValue(), flagTitle)
  await page.goBack()
  await review.getByRole('button', { name: new RegExp('^Doc #\\d+ · ' + docTitle + '$') }).click()
  // The list and the document toolbar can repeat the title. Require the
  // actual document, which reads in MD Converter.
  const reader = page.frameLocator('.read iframe[title="MD Converter"]')
  await reader.locator('.brand-name').getByText(docTitle, { exact: true }).waitFor()
  await reader.getByText(analytics ? 'Session identity now includes the project' : 'Both fees count toward the total.', { exact: false }).waitFor()
  await page.goBack()
  await review.getByRole('button', { name: new RegExp('^Spec #\\d+ · ' + specTitle + ' · revision 1 · Frozen$') }).click()
  await reader.locator('.brand-name').getByText(specTitle, { exact: true }).waitFor()
  await page.getByRole('button', { name: 'New draft' }).waitFor()
  await shot('sprint-spec')
  await page.goBack()
  const report = review.getByRole('link', { name: 'Open report' })
  const save = review.getByRole('link', { name: 'Save offline' })
  assert.equal(await report.getAttribute('href'), '/api/runs/' + run + '/report')
  assert.equal(await save.getAttribute('href'), '/api/runs/' + run + '/report?download=true')
  const [online] = await Promise.all([page.context().waitForEvent('page'), report.click()])
  await online.getByText('Live drive passed', { exact: true }).waitFor()
  assert.equal(online.url(), url + '/api/runs/' + run + '/report')
  await online.close()
  const [download] = await Promise.all([page.waitForEvent('download'), save.click()])
  assert(download.suggestedFilename().endsWith('.html'))
  assert.equal(await download.failure(), null)
  console.log('✓ Concluded sprint links to original and repaired evidence, project flag, final docs, frozen spec and private report')
}

// A tiny, real loopback request to the candidate through the local dev runner.
const interaction = `python3 -B - <<'PY'
from calculator import add
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Thread
from urllib.request import urlopen
class Calculator(BaseHTTPRequestHandler):
    def do_GET(self):
        _, x, y = self.path.split("/")
        self.send_response(200)
        self.end_headers()
        self.wfile.write(str(add(int(x), int(y))).encode())
with HTTPServer(("127.0.0.1", 0), Calculator) as http:
    Thread(target=http.handle_request, daemon=True).start()
    with urlopen(f"http://127.0.0.1:{http.server_port}/2/3", timeout=5) as response:
        result = response.read().decode()
        print("HTTP result", result)
        assert response.status == 200 and result == "5"
PY`

// Exercise optional review from Solo, bypass PLN explicitly from Team and check
// that another tab's unsubmitted correction never crosses the repair boundary.
export async function roleFlow(page, browser, shot) {
  const button = name => page.getByRole('button', { name, exact: true })
  const review = page.getByRole('region', { name: 'Sprint review' })
  const prompt = page.getByLabel('Message', { exact: true })
  const project = new URL(page.url()).searchParams.get('project')
  const url = new URL(page.url()).origin
  const path = url + '/api/projects/' + project
  const get = async endpoint => (await page.request.get(endpoint)).json()
  const state = () => get(url + '/api/state?project=' + project)
  const projectInfo = async () => (await state()).projects.find(p => p.id === project)
  const environment = async () => {
    const { machine_id } = await projectInfo()
    return (await get(path + '/environments')).environments.find(e => e.id === machine_id)
  }
  const setMode = async mode => {
    const { name, dev, machine_id, environment_revision, verify } = await projectInfo()
    assert((await page.request.post(path, { data: { name, dev, mode, target_id: machine_id, verify, environment_revision } })).ok())
  }
  const setDrive = async live_drive => {
    const { id, settings_revision, packs, verify } = await environment()
    const result = await page.request.post(path + '/environments',
      { data: { action: 'configure', activate: true, id, revision: settings_revision, packs, verify, live_drive } })
    assert(result.ok(), await result.text())
  }
  const initial = await projectInfo()
  const viewport = page.viewportSize()
  const options = button('Review and Live drive')
  const dialog = page.getByRole('dialog')
  const checked = name => dialog.getByRole('checkbox', { name })
  const drive = checked(/Live drive/)
  const independent = checked(/Independent review/)
  const planning = checked(/Plan and conclude/)
  const repairs = dialog.getByRole('checkbox', { name: 'Automatic repair' })
  const post = () => page.waitForRequest(r => r.url().endsWith('/runs') && r.method() === 'POST')
  const card = name => page.locator('.board article').filter({ hasText: name })
  try {
    await page.setViewportSize({ width: 1366, height: 850 })
    await setMode('solo')
    const newChat = () => page.goto(url + '/?project=' + project + '&draft=DEV')
    await newChat()
    await button('Build').click()
    await options.click()
    assert(await drive.isDisabled())
    assert(!await independent.isChecked())
    await dialog.getByRole('tooltip').filter({ hasText: 'Set up dev environment for Live drive' }).waitFor()
    await button('Open Admin').waitFor()
    await button('Cancel').click()
    await setDrive(interaction)
    await newChat()
    await button('Build').click()
    await pickPreset(page, 'quick')
    assert.equal(await button('Build').getAttribute('aria-pressed'), 'true')
    assert.equal(await options.getAttribute('aria-pressed'), 'false')
    await prompt.fill('Check addition directly and through the local calculator.')
    await options.click()
    await drive.check()
    assert(await independent.isChecked())
    assert.equal(await planning.count(), 0)
    // Live drive and repair are two choices.
    assert(await repairs.isChecked())
    await repairs.uncheck()
    await dialog.getByText('Stops at the first request for changes.').waitFor()
    assert(await drive.isChecked())
    await repairs.check()
    await button('Choose REV model').click()
    await dialog.getByRole('combobox', { name: 'Provider' }).selectOption('claude')
    await pickModel(dialog, 'sonnet')
    await button('Use this model').click()
    await dialog.getByText('About 8 model turns for a typical 4 review rounds').waitFor()
    await shot('build-live-drive')
    await page.setViewportSize({ width: 390, height: 844 })
    assert(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth + 1))
    await shot('phone-build-live-drive')
    await button('Apply options').click()
    assert.equal(await options.getAttribute('aria-pressed'), 'true')
    assert.match(await options.innerText(), /Claude Code.*Live drive.*About 8 turns/)
    await shot('phone-build')
    const sending = post()
    await button('Send message').click()
    const quick = (await sending).postDataJSON()
    assert.equal(quick.kind, 'build')
    assert.equal(quick.planner, undefined)
    assert.equal(quick.live_drive, true)
    assert.equal(quick.repairs, 1)
    assert.equal(quick.reviewer.expected.provider, 'claude')
    assert.equal(quick.reviewer.expected.model, 'sonnet')
    assert(!Object.hasOwn(quick, 'wake_on_jobs'))
    await button('Review changes').waitFor({ timeout: 20000 })
    assert.equal(await options.getAttribute('aria-pressed'), 'false')
    await button('Review changes').click()
    const built = page.getByRole('region', { name: 'Build review' })
    await built.getByText('Review approved', { exact: true }).waitFor()
    assert.equal(await built.getByRole('link', { name: 'Open report' }).count(), 0)
    await built.locator('summary').filter({ hasText: 'Interaction log' }).click()
    assert.match(await built.innerText(), /HTTP result 5/)
    await shot('phone-build-review')
    console.log('✓ Solo one-build opt-in with Claude REV, real HTTP Live drive, one included repair, no PLN and no recurring review')

    await setMode('small')
    await page.setViewportSize({ width: 1366, height: 850 })
    await page.goto(url + '/?tab=sprints&project=' + project)
    const start = async (name, marker, plan = true) => {
      await button('Start sprint').click()
      await dialog.getByLabel('Scope', { exact: true }).fill(name + '\n' + marker)
      await dialog.getByLabel('Acceptance criteria').fill('Two plus three returns five.')
      await moreOptions(dialog)
      if (!plan) await planning.uncheck()
      assert(await independent.isChecked())
      assert(await repairs.isChecked())
      await dialog.getByText('About ' + (plan ? 10 : 8) + ' model turns for a typical 4 review rounds').waitFor()
      const sending = post()
      await dialog.getByRole('button', { name: 'Start sprint' }).click()
      const sprint = (await sending).postDataJSON()
      assert.equal(!!sprint.planner, plan)
      assert(sprint.reviewer)
      assert.equal(sprint.repairs, 1)
      return card(name)
    }
    const steered = await start('Cover positive and negative inputs', 'REV_TWO REV_REPAIR_STEER', false)
    await steered.getByRole('button', { name: 'Steer DEV' }).click({ timeout: 20000 })
    await page.getByText(/Live · Codex · DEV repair 1/).waitFor({ timeout: 20000 })
    const phone = await browser.newPage({ viewport: { width: 390, height: 844 } })
    try {
      await phone.goto(page.url())
      const correction = 'Cover a negative input and finish now'
      await phone.getByLabel('Message', { exact: true }).fill(correction)
      await prompt.fill('Keep the original test and finish now')
      await button('Steer agent').click()
      await phone.getByText(/Live · Codex · DEV repair 2/).waitFor({ timeout: 20000 })
      const send = phone.getByRole('button', { name: 'Steer agent' })
      assert(await send.isDisabled())
      await phone.getByRole('button', { name: 'Use for repair' }).click()
      // Closing the phone after request dispatch can cancel the correction.
      // Wait for this update's receipt and the provider's acceptance.
      const steer = phone.waitForResponse(r => r.url().endsWith('/steer') && r.request().method() === 'POST')
      await send.click()
      const response = await steer
      const update = response.request().postDataJSON()
      assert.equal(update.round, 3)
      assert.equal(response.status(), 200)
      assert.equal((await response.json()).id, update.id)
      const repair = phone.locator('.update').filter({ hasText: 'DEV repair 2' }).filter({ hasText: correction })
      await repair.getByLabel('Accepted by Codex', { exact: true }).waitFor()
    } finally { await phone.close() }
    await button('Review changes').click({ timeout: 20000 })
    await review.getByText('Review approved', { exact: true }).waitFor()
    await review.getByRole('article', { name: 'Round 3' }).waitFor()
    await review.locator('summary').filter({ hasText: /Requirements · 2 accepted updates/ }).click()
    for (const n of [1, 2]) assert((await review.innerText()).includes('DEV repair ' + n + ' · codex'))
    assert.equal(await review.getByRole('link', { name: 'Open report' }).count(), 0)
    console.log('✓ Explicit DEV → REV sprint with two authorized repairs, safe phone retargeting and attributed updates')

    for (const [name, marker, label, inRun = label] of [
      ['Check the testing environment', 'PLN_IMPOSSIBLE', 'PLN found a blocker'],
      ['Investigate missing evidence', 'REV_STALL', 'REV stalled'],
      ['Reject a material regression', 'REV_FAIL', 'REV rejected'],
      ['Document the calculator', 'PLN_BAD_DOCS', 'Question for you', 'Waiting for you'],
    ]) {
      await button('Sprints').click()
      const stopped = await start(name, marker)
      await stopped.locator('.status').and(page.getByLabel(label)).waitFor({ timeout: 20000 })
      await stopped.getByRole('button', { name: 'Review run' }).click()
      await review.locator('.status').filter({ hasText: inRun }).waitFor()
      assert.equal(await review.getByRole('link', { name: 'Open report' }).count(), 0)
      assert.equal(await review.locator('article').count(), marker === 'PLN_IMPOSSIBLE' ? 0 : 1)
      if (marker === 'PLN_BAD_DOCS') await review.getByText('REV evidence · Approved').waitFor()
      if (marker === 'REV_STALL') await shot('sprint-stalled')
    }
    console.log('✓ Infeasible plan, immediate REV stall or rejection, and interrupted conclusion stay distinct with no false close')
  } finally {
    await setMode(initial.mode)
    await setDrive(initial.live_drive)
    await page.setViewportSize(viewport)
  }
}
