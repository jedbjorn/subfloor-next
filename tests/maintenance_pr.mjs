// Only via integration.py --maintenance-pr-ui. Local server and fixture data only.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { collaborator } from './sharing.mjs'
import { openHelp } from './help.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, payload] = process.argv.slice(2)
const { project, repo, owner, member, repoId, installation, repository, item, head, base, tree,
  required, run, work, commit } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const admin = '/?project=' + project + '&tab=admin&admin=Maintenance'
const endpoint = origin + '/api/projects/' + project
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu',
  '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'] })
const small = { width:320, height:760 }
const phone = { width:390, height:844 }
const desktop = { width:1366, height:900 }
const page = await browser.newPage({ viewport:small, serviceWorkers:'block' })
page.setDefaultTimeout(9000)
const issues = []
const posts = []
page.on('pageerror', e => issues.push(e.message))
await page.route('**/*', route => {
  const request = route.request()
  const url = new URL(request.url())
  if (url.origin !== origin || /\/(connections|models\/refresh|maintenance\/import)$/.test(url.pathname)) {
    issues.push('Unexpected request')
    return route.abort()
  }
  if (request.method() === 'POST') posts.push(request.postDataJSON())
  return route.continue()
})
const button = (name, scope = page) => scope.getByRole('button', { name, exact:true })
const calc = page.getByRole('article', { name:'Calculator' })
const row = calc.getByRole('listitem').filter({ hasText:'PR #42' })
const verify = button('Verify PR', row)
const dialog = page.getByRole('dialog')
const confirm = button('Queue reviewed Build', dialog)
const events = calc.locator('details').filter({ hasText:'GitHub events' })
const action = events.getByLabel('On import')
const evidence = row.getByRole('link', {name:'View evidence'})
const ready = row.getByText('Ready for integration', {exact:true})
const review = page.getByRole('region', {name:'Build review'})
const start = button('Check integration on dev', dialog)
const merged = dialog.getByLabel('Merged PR number')
const guide = 'delivery.html#verify-a-dependabot-pr'
const align = locator => locator.evaluate(el => el.scrollIntoView({block:'start'}))

async function shot(name, anchor, view = page) {
  await view.evaluate(() => document.fonts.ready)
  if (anchor) await align(anchor)
  const overflow = await view.locator('body, main, .page-body, article, details, summary, dialog, dialog .body, li, .fields, .review, .panel')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.tagName + '.' + el.className))
  assert.deepEqual(overflow, [])
  assert.doesNotMatch(await view.locator('body').innerText(), /PRIVATE_|body_base64|sha256=|fixture-events/)
  if (name && process.env.SF_SCREENSHOTS) {
    await view.mouse.move(0, 0)
    await view.screenshot({path:process.env.SF_SCREENSHOTS + '/maintenance-pr-' + name + '.png', animations:'disabled'})
  }
}

// Count live lines, including a Docs link that wraps below the text.
async function short(locator) {
  await locator.first().waitFor()
  const failures = await locator.evaluateAll(items => items.filter(el => {
    const range = document.createRange()
    range.selectNodeContents(el)
    const centers = []
    for (const r of range.getClientRects()) {
      if (!r.width || !r.height) continue
      const y = r.top + r.height / 2
      if (centers.every(v => Math.abs(v - y) > 8)) centers.push(y)
    }
    return centers.length > 3
  }).map(el => el.innerText))
  assert.deepEqual(failures, [])
}

async function press(control, operation) {
  const [response] = await Promise.all([
    page.waitForResponse(r => r.url() === endpoint + '/maintenance' && r.request().method() === 'POST'),
    control.click(),
  ])
  assert(response.ok(), await response.text())
  const sent = response.request().postDataJSON()
  assert.equal(sent.operation, operation)
  if (operation === 'verify_pr') {
    assert.equal(sent.item, item)
    assert.deepEqual(Object.keys(sent).sort(), ['environment_revision','github_revision','item','model_revision','operation','request_id','revision'])
  }
  return (await response.json()).projects.find(p => p.id === project)
}

async function guest() {
  await calc.getByText(/PR verification needs local Linux/).waitFor()
  assert.equal(await verify.count(), 0)
  await events.locator('summary').click()
  assert.equal(await action.locator('option[value*=verify]').count(), 0)
  await button('Dev settings', calc).waitFor()
  assert.equal(posts.length, 0)
}

async function hold() {
  await button('Set up reviewed fixes', calc).waitFor()
  assert.equal(await verify.count(), 0)
  const sync = await press(button('Sync GitHub', calc), 'sync')
  assert(!sync.items.some(i => i.run_id))
  await button('Set up reviewed fixes', calc).click()
  await dialog.getByLabel('Maintenance mode').selectOption('prepare')
  await press(button('Save mode', dialog), 'set')
  await verify.click()
  await dialog.getByText(/one paid Build/).waitFor()
  await dialog.getByText(/Up to one repair/).waitFor()
  assert.equal(await dialog.getByRole('checkbox').count(), 0)
  assert((await dialog.innerText()).includes(head.slice(0,10)))
  await short(dialog.locator('p').filter({hasText:'paid'}))
  await shot('confirm-320-dark')
  const help = await openHelp(page, dialog.getByRole('link', {name:'Docs'}), guide)
  await help.close()
  await button('Cancel', dialog).click()
  assert(!posts.some(p => p.operation === 'verify_pr'))
  await verify.click()
  const settings = await (await page.request.get(endpoint + '/github')).json()
  assert((await page.request.post(endpoint + '/github', {data:{...settings, ci:'required', required}})).ok())
  await dialog.getByText(/Settings or items changed/).waitFor()
  assert(await confirm.isDisabled())
  await button('Cancel', dialog).click()
  await verify.click()
  await dialog.getByText('CI · Required').waitFor()
  await press(confirm, 'verify_pr')
  await short(row.getByText(/required GitHub checks/))
  await shot('held-320-dark', calc.locator('.coverage'))
  assert.equal(await evidence.count(), 0)
  assert.equal(posts.filter(p => p.operation === 'verify_pr').length, 1)
  // A denied refresh must clear the old owner's actions and source details.
  await page.route(origin + '/api/maintenance', r => r.fulfill({ status:403, json:{error:'Access changed'} }))
  await button('Reload').click()
  await page.getByRole('alert').getByText(/Access changed/).waitFor()
  assert.equal(await calc.count(), 0)
  await page.unroute(origin + '/api/maintenance')
  await button('Reload').click()
  await verify.waitFor()
  console.log('✓ Local dev gating, sync, consent cancellation, stale selection and a required CI hold')
}

async function openReview() {
  await evidence.click()
  await button('Git handoff').waitFor()
  await review.getByRole('link', {name:'Dependabot PR #42 · minimist (npm)'}).waitFor()
  await review.getByText(/Locked 1.2.7.*1.2.8/).waitFor()
}

async function github() {
  await button('Git handoff').click()
  await button('GitHub PR', dialog).click()
  await dialog.getByRole('region', {name:'Pull request'}).waitFor()
}

async function manual() {
  await calc.getByText(/Alerts · incomplete/).waitFor()
  await verify.click()
  const result = await press(confirm, 'verify_pr')
  const original = result.items.find(i => i.id === item)
  await ready.waitFor({timeout:30000})
  const name = 'Mini-sprint #' + original.work_ref.number + ' · Dependabot PR #42 · minimist (npm)'
  assert.equal(await evidence.innerText(), 'View evidence · ' + name)
  assert.equal(await row.getByRole('link', {name:'PR #42 · minimist (npm)', exact:true}).getAttribute('href'),
    'https://github.com/' + repository + '/pull/42')
  assert.equal(await verify.count(), 0)
  await row.getByText(/CI · Off/).waitFor()
  await shot('verified-320-dark', calc.locator('.coverage'))
  // A partial local receipt can never advertise the original PR as ready.
  await page.route(origin + '/api/maintenance', async r => {
    const response = await r.fetch()
    const data = await response.json()
    data.projects.find(p => p.id === project).items.find(i => i.id === item).bot_pr.receipt = null
    await r.fulfill({response, json:data})
  })
  await button('Reload').click()
  await row.getByText('Recheck before integration').waitFor()
  assert.equal(await row.getByRole('link', {name:'Check integration'}).count(), 0)
  await page.unroute(origin + '/api/maintenance')
  await button('Reload').click()
  await ready.waitFor()
  await page.setViewportSize(desktop)
  await page.getByLabel('Filter projects').selectOption('integration')
  await page.getByRole('searchbox').fill('minimist')
  await ready.waitFor()
  await shot('verified-dark', calc)
  await openReview()
  await review.getByText('DEV assessment').waitFor()
  await review.getByText('Original PR source').click()
  for (const value of [base, head, tree]) await review.getByText(value, {exact:true}).first().waitFor()
  await shot('evidence-dark', review)
  await github()
  await dialog.getByText(/Handoff ready/).waitFor()
  assert.equal(await button('Switch PR', dialog).count(), 0)
  await button('Integration', dialog).click()
  await dialog.getByText(/Integrate the change first/).waitFor()
  assert(await start.isDisabled())
  await shot()
  assert.equal(posts.filter(p => p.operation === 'verify_pr').length, 1)
  for (const login of [member, owner]) {
    const remote = await collaborator(browser, repo, login)
    remote.on('request', r => { if (r.url().includes('/maintenance')) issues.push('Remote settings') })
    try {
      const host = 'https://subfloor.example.ts.net'
      await remote.goto(host + '/?review=' + original.run_id)
      if (login === member) {
        await remote.getByText(/review or output is unavailable/).waitFor()
        assert.doesNotMatch(await remote.locator('body').innerText(), /minimist/)
      } else {
        const panel = remote.getByRole('region', {name:'Build review'})
        await panel.getByText('DEV assessment').waitFor()
        await shot('owner-phone-dark', panel, remote)
        await remote.goto(host + admin)
        await button('Environments', remote).waitFor()
        assert.equal(await button('Maintenance', remote).count(), 0)
      }
    } finally { await remote.close() }
  }
  console.log('✓ Verified original source, incomplete alert coverage, private desktop and phone evidence')
}

async function advisory() {
  await row.getByText('Outdated snapshot', {exact:false}).waitFor()
  await openReview()
  await github()
  await dialog.getByText('Outdated snapshot', {exact:false}).waitFor()
  await button('Refresh PR', dialog).click()
  await dialog.getByText(/Handoff ready/).waitFor()
  await dialog.getByText('failure', {exact:true}).waitFor()
  await page.goto(origin + admin)
  await row.getByText('Recheck before integration').waitFor()
  assert.equal(await ready.count(), 0)
  assert.equal(await row.getByRole('link', {name:'Check integration'}).count(), 0)
  await page.getByLabel('Filter projects').selectOption('integration')
  assert.equal(await calc.count(), 0)
  assert.deepEqual(posts.map(p => p.number), [42])
}

async function drift() {
  await row.getByText(/PR changed/).waitFor()
  await row.getByRole('link', {name:'PR #42 · ' + repository}).waitFor()
  await row.getByText(/Earlier · minimist/).waitFor()
  assert.equal(await ready.count(), 0)
  assert.match(await evidence.getAttribute('href'), new RegExp('review=' + run))
  assert(await verify.isEnabled())
  await shot('changed-320-dark', calc.locator('.coverage'))
  await openReview()
  await github()
  await dialog.getByText(/Outdated snapshot/).waitFor()
  await button('Refresh PR', dialog).click()
  await button('Refresh PR', dialog).waitFor()
  assert.equal(await dialog.getByText(/Handoff ready/).count(), 0)
  assert.equal(posts.filter(p => p.operation).length, 0)
  console.log('✓ Explicit GitHub recheck, informational failures, incomplete PR scan and changed head')
}

async function repair() {
  await short(row.getByText(/Local repair differs/))
  await shot('repair-320-light', calc.locator('.coverage'))
  await openReview()
  await review.getByText('Local repair approved').waitFor()
  await short(review.getByText(/REV approved a local repair/))
  const status = review.getByRole('article', {name:'Round 2'}).getByText('Check passed', {exact:true})
  assert(await status.evaluate(el => el.clientHeight <= parseFloat(getComputedStyle(el).lineHeight) + 1))
  await review.getByText('Round 1 · Changes requested').click()
  await review.getByText(/Live drive · Failed/).waitFor()
  await review.getByText(/Live drive · Passed/).waitFor()
  await shot('review-320-light', review)
  await github()
  const number = dialog.getByLabel('PR number')
  assert.equal(await number.inputValue(), '')
  await number.fill('42')
  assert(await button('Check PR', dialog).isDisabled())
  await dialog.getByText(/original PR excludes/).waitFor()
  await button('Integration', dialog).click()
  assert.equal(await merged.inputValue(), '')
  await merged.fill('42')
  assert(await start.isDisabled())
  await merged.fill('43')
  assert(await start.isEnabled())
  await button('GitHub PR', dialog).click()
  await number.fill('43')
  await button('Check PR', dialog).click()
  await dialog.getByText(/Handoff ready/).waitFor()
  await dialog.getByText('PR #43 · ' + repository).waitFor()
  assert.deepEqual(posts.map(p => p.number), [43])
  await page.setViewportSize(phone)
  await shot('separate-phone-light')
  console.log('✓ Live drive repair has its own evidence, handoff and PR number')
}

async function optin() {
  const summary = events.locator('summary')
  const id = events.getByLabel('Repository ID')
  const enable = button('Turn on events', events)
  await summary.click()
  assert.equal(await action.inputValue(), 'sync')
  await id.fill(repoId)
  for (const [value, label, scope] of [
    ['verify_pr', 'Verify supported PRs', /Alerts only sync/],
    ['prepare_and_verify', 'Fixes + PR verification', /Eligible alerts or supported npm PRs/],
  ]) {
    await action.selectOption(value)
    await short(events.getByText(scope))
    await events.getByText(/one paid Build per project per UTC day/).waitFor()
    assert.equal(posts.length, value === 'verify_pr' ? 0 : 2)
    if (value === 'verify_pr') {
      const help = await openHelp(page, events.getByRole('link', {name:'Docs'}).last(),
        'delivery.html#respond-to-events-from-github')
      await help.close()
      assert.equal(await action.inputValue(), value)
    }
    await shot(value === 'verify_pr' ? 'events-320-light' : 'combined-320-light', summary)
    await enable.click()
    await summary.getByText(label, {exact:true}).waitFor()
    await summary.getByText(/0 of 1/).waitFor()
    assert.equal(posts.at(-1).action, value)
    assert.equal(posts.at(-1).repository_id, repoId)
    assert.equal(posts.at(-1).installation_id, installation)
    if (value === 'verify_pr') {
      await summary.click()
      assert.equal(await action.count(), 0)
      await button('Turn off events').click()
      await summary.getByText('Off', {exact:true}).waitFor()
      await summary.click()
      assert.equal(await action.inputValue(), 'sync')
      assert.equal(await id.inputValue(), '')
      await id.fill(repoId)
    }
  }
  assert.deepEqual(posts.map(p => p.action), ['verify_pr','off','prepare_and_verify'])
  console.log('✓ Separate authorization for PRs alone and combined with alert fixes')
}

async function integration() {
  const last = calc.getByRole('status').filter({hasText:'Last import'})
  await events.getByText(/1 of 1/).waitFor()
  await last.getByRole('link', {name:'PR #42 · minimist (npm)', exact:true}).waitFor()
  assert.equal(await last.getByRole('link', {name:'Open review'}).getAttribute('href'), '?review=' + run)
  assert((await last.innerText()).includes('Mini-sprint #' + work + ' · Dependabot PR #42 · minimist (npm)'))
  await ready.waitFor()
  await row.getByText(/CI · Required/).waitFor()
  await row.getByText(/2 of 2 passed/).waitFor()
  await shot('automatic-320-light', events)
  await page.setViewportSize(phone)
  const link = row.getByRole('link', {name:'Check integration'})
  assert.equal(await link.getAttribute('href'), '?review=' + run + '&integration=1')
  await link.click()
  assert.equal(await merged.inputValue(), '42')
  await merged.fill('43')
  assert(await start.isDisabled())
  await merged.fill('')
  assert(await start.isDisabled())
  await button('Use PR #42 · minimist (npm)').click()
  await dialog.getByText(head, {exact:true}).waitFor()
  await shot('integration-phone-light')
  await start.click()
  const latest = dialog.getByRole('region', {name:'Latest check'})
  await latest.getByText('Dev check passed').waitFor({timeout:30000})
  await latest.getByText(/merged PR matches the integrated commit/).waitFor()
  assert.equal(posts.length, 1)
  assert.equal(posts[0].number, 42)
  assert.equal(posts[0].commit, commit)
  await shot('passed-phone-light', latest)
  await page.goto(origin + admin)
  await events.locator('summary').click()
  await button('Turn off events', events).click()
  await events.locator('summary').getByText('Off', {exact:true}).waitFor()
  await press(button('Sync GitHub', calc), 'sync')
  await calc.getByText(/Recently closed/).click()
  await row.getByText('No longer open').waitFor()
  assert.equal(await verify.count(), 0)
  assert.equal(await ready.count(), 0)
  await evidence.waitFor()
  console.log('✓ Signed import links, original merged PR, integrated CI and preserved closed evidence')
}

try {
  await page.goto(origin + admin)
  await row.waitFor()
  await ({guest, hold, manual, advisory, drift, repair, optin, integration})[phase]()
  assert.deepEqual(issues, [])
} catch (error) {
  console.error(phase, issues, (await page.locator('body').innerText()).slice(-1200))
  throw error
} finally {
  await browser.close()
}
