// Run only through integration.py --check-in-ui on the disposable local host.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { writeFileSync } from 'node:fs'
import { serve } from './serve.mjs'
import { chatMetadata } from './chat_marker.mjs'
import { pushes } from './pushes.mjs'
import { offerModels, pickModel, modelValue, keepUsual } from './model_field.mjs'
import { launch, until } from './page.mjs'

const [port, json] = process.argv.slice(2)
const { project, standstill, other, active, draft, question, stalled, socket, host, login, activity, releaseAnswer } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const servers = []
async function api(path, body, origin = local) {
  const res = await fetch(origin + '/api/' + path, body && {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body),
  })
  const data = await res.json()
  assert.equal(res.status, 200, path + ' · ' + (data.error || res.status))
  return data
}

const browser = await launch()
const issues = []
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } })
await offerModels(page, { codex: ['unapplied-model'], claude: ['unapplied-model'] })
page.setDefaultTimeout(7500)
page.on('pageerror', e => issues.push(e.message))
const button = name => page.getByRole('button', { name, exact: true })
const trigger = button('Check in')
// The header count: the sign that waits on the operator carries the number.
const waiting = page.locator('.shell > header [data-count=you]')
const panel = page.getByRole('dialog', { name: 'Check in' })
const launcher = page.locator('#workspace-home')
const navigation = page.getByRole('dialog', { name: 'Navigation' })
const projectSearch = navigation.getByRole('searchbox', { name: 'Search projects' })
const projectRow = name => navigation.getByRole('button').filter({ has: page.getByText(name, { exact: true }) })
const badge = (name, state) => projectRow(name).locator('..').getByRole('img', { name: state, exact: true })
async function openNavigation() {
  await launcher.click()
  await navigation.waitFor()
}
async function closeNavigation() {
  await page.keyboard.press('Escape')
  await navigation.waitFor({ state: 'hidden' })
  await page.waitForFunction(() => document.activeElement?.id === 'workspace-home')
}
const trayCheckIn = () => page.evaluate(() => {
  window.dispatchEvent(new Event('subfloor:check-in'))
  return new Promise(requestAnimationFrame)
})
const row = text => panel.getByRole('article').filter({ hasText: text })
const message = page.getByLabel('Message', { exact: true })
const asks = page.getByRole('complementary', { name: 'Questions from PLN, 1 open' })
const route = key => new URL(page.url()).searchParams.get(key)
const questionText = 'Should I round tax on each line or once on the invoice total?'
const shot = async name => {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({path: process.env.SF_SCREENSHOTS + '/' + name + '.png', animations:'disabled'})
}
const theme = async theme => {
  await api('preferences', {theme})
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme)
}
const fits = async (width, height = 844) => {
  await page.setViewportSize({width, height})
  await page.evaluate(() => document.fonts.ready)
  await button('More pages').waitFor({state: width <= 860 ? 'visible' : 'hidden'})
  const overflow = await page.locator('body, main, .shell > header, .shell > header .tools, .shell > header nav, .composer, .review, dialog, dialog .body, dialog article')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => [el.className || el.tagName, el.scrollWidth, el.clientWidth]))
  assert.deepEqual(overflow, [], 'overflow at ' + width + ' ' + JSON.stringify(overflow))
  const header = page.locator('.shell > header')
  await trigger.waitFor()
  assert(await header.evaluate(el => el.clientHeight < 96), 'wrapped header at ' + width)
  await launcher.waitFor()
  if (await navigation.isVisible()) {
    const box = await navigation.boundingBox()
    assert(box && Math.abs(box.x) <= 1 && box.width <= width + 1, 'left drawer at ' + width)
  }
}
const changes = await pushes(page)
let reads = 0, states = 0, badgeReads = 0
const started = Date.now()
const posts = [], repositories = []
page.on('request', req => {
  if (req.url().endsWith('/api/check-in')) reads++
  if (req.url().endsWith('/api/project-badges')) badgeReads++
  if (req.url().endsWith('/repository')) repositories.push(new URL(req.url()).pathname)
  if (req.url().includes('/api/state?')) states++
  if (req.method() === 'POST' && !req.url().endsWith('/new-chat') && !chatMetadata(req)) {
    posts.push({ path: new URL(req.url()).pathname, body: req.postDataJSON() })
  }
})

async function checkStandstill() {
  await page.goto(local + '/?project=' + project)
  await trigger.click()
  const questions = panel.getByRole('region', {name:'Questions for you'})
  const card = questions.getByRole('group', {name:/unit 2 stopped/})
  await card.waitFor()
  const actions = card.getByRole('button')
  assert.equal(await waiting.locator('.sig-n').innerText(), '1')
  assert.match(await questions.locator('h3').innerText(), /Questions for you\s+1/)
  for (const mode of ['Light', 'Dark']) {
    await theme(mode)
    for (const width of [1920, 390]) {
      await fits(width)
      assert.match(await card.innerText(), /Sprint #1 · unit 2 stopped · \d\d:\d\d UTC.*The invoice check ran out of disk space.*Unit 1 landed. Unit 3 waits for unit 2./s)
      assert.deepEqual(await actions.allInnerTexts(), ['Go on with unit 2', 'Leave it out', 'Stop the sprint'])
      assert.equal(await card.locator('button.primary,button:focus,[aria-pressed=true]').count(), 0)
      const link = card.getByRole('link', {name:'Open work'})
      assert.equal(await link.getAttribute('href'), '?project=' + project + '&review=' + standstill)
      const path = (process.env.SF_SCREENSHOTS || 'target/screenshots') + '/standstill-' + width + '-' + mode + '.png'
      await page.screenshot({path, animations:'disabled'})
    }
  }
  // An answer already sent elsewhere: disable all three while sending,
  // keep the refusal visible after the refresh removes the settled card.
  await page.route('**/standstills/*/answer', async route => {
    assert.equal(await card.locator('button:disabled').count(), 3)
    const first = await route.fetch()
    assert(first.ok())
    await route.continue()
  })
  await actions.first().click()
  await panel.getByRole('alert').filter({hasText:'already settled'}).waitFor()
  await card.waitFor({state:'hidden'})
  await page.waitForFunction(() => document.getElementById('question-count')?.textContent === '0 questions')
  assert.deepEqual(issues, [])
  console.log('✓ One counted standstill at both widths and themes; only the first answer counts')
}

async function checkIn() {
  await page.goto(local + '/?conversation=' + draft)
  await message.waitFor()
  await page.evaluate(() => document.fonts.ready)
  assert.equal(reads, 0)
  // The bar reads its count after the panel did.
  await until(async () => await waiting.getAttribute('aria-label') === '1 question for you', 'the count in the bar')
  assert.equal(await waiting.locator('.sig-n').innerText(), '1')
  await trigger.click()
  await row(questionText).waitFor()
  await row('Check the export environment').waitFor()
  await row('Handle discounts').waitFor()
  assert.match(await row('Handle discounts').innerText(), /stall/i)
  assert.match(await row(questionText).innerText(), /Calculator.*PLN/is)
  assert.doesNotMatch(await panel.innerText(), /rounding\.|private|I’m checking|CHECK_IN_/)
  await controls(page)
  await shot('checkin')
  await theme('Light')
  await controls(page)
  await shot('checkin-light')
  await page.keyboard.press('Escape')
  await panel.waitFor({state:'hidden'})
  await trigger.press('Enter')
  await row(questionText).waitFor()
  await page.keyboard.press('Escape')
  await panel.waitFor({state:'hidden'})
  assert(await trigger.evaluate(el => el === document.activeElement))
  const original = page.url()
  await message.fill('Save this draft for exports')
  await trayCheckIn()
  await row(questionText).waitFor()
  assert(await panel.evaluate(el => el.contains(document.activeElement)))
  await button('Close').focus()
  // A change on the server reads the panel again too.
  await changes.hold()
  const opened = reads
  await trayCheckIn()
  assert(await button('Close').evaluate(el => el === document.activeElement))
  assert.equal(reads, opened)
  await page.keyboard.press('Escape')
  await panel.waitFor({state:'hidden'})
  assert(await message.evaluate(el => el === document.activeElement))
  await button('Choose lead model').click()
  await pickModel(page, 'unapplied-model')
  await trayCheckIn()
  assert.equal(await panel.count(), 0)
  assert.equal(await modelValue(page), 'unapplied-model')
  await page.keyboard.press('Escape')
  await button('DevOps').click()
  const serverMessage = page.getByLabel('Message DevOps')
  await serverMessage.fill('Save this draft for DevOps')
  await trayCheckIn()
  await row(questionText).waitFor()
  await page.keyboard.press('Escape')
  await panel.waitFor({state:'hidden'})
  assert.equal(await serverMessage.inputValue(), 'Save this draft for DevOps')
  assert(await serverMessage.evaluate(el => el === document.activeElement))
  await button('Back from DevOps').click()
  assert.equal(await message.inputValue(), 'Save this draft for exports')
  assert.equal(page.url(), original)
  // One read by the panel, one by the DevOps screen for its reference.
  assert.equal(reads, opened + 2)
  changes.release()
  assert.deepEqual(posts, [])
  console.log('✓ Tray check-in preserves the composer, existing drawer, model editor and DevOps view')
  // Both projects are visible to the owner, but their activity belongs to
  // different conversations. Switching via navigation preserves the draft.
  // The closed drawer's dot reads badges at most once per 15 seconds.
  assert(badgeReads >= 1 && badgeReads <= 1 + Math.ceil((Date.now() - started) / 15_000), 'badge reads ' + badgeReads)
  await openNavigation()
  await badge('Calculator', 'Needs you').waitFor()
  await badge('Invoice export', 'Running').waitFor()
  assert.equal(await projectRow('Invoice export').getAttribute('aria-current'), 'true')
  for (const name of ['Global settings', 'Add project', 'Server machines', 'DevOps']) {
    await navigation.getByRole('button', { name, exact: true }).waitFor()
  }
  await navigation.getByRole('link', { name: 'Switch server' }).waitFor()
  assert.equal(await navigation.getByRole('tab').count(), 0)
  assert.equal(await navigation.getByRole('button', { name: 'Home', exact: true }).count(), 0)
  await closeNavigation()
  await openNavigation()
  await page.mouse.click(1430, 100)
  await navigation.waitFor({ state: 'hidden' })
  await page.waitForFunction(() => document.activeElement?.id === 'workspace-home')
  await openNavigation()
  await projectSearch.fill('no-such-project-908703')
  await navigation.getByText('No matching projects.').waitFor()
  await controls(page)
  assert.equal(await projectRow('Calculator').count(), 0)
  await navigation.getByRole('button', { name: 'Clear search', exact: true }).click()
  await projectRow('Calculator').waitFor()
  assert(await projectSearch.evaluate(el => el === document.activeElement))
  await projectSearch.fill('calculator')
  await projectRow('Calculator').waitFor()
  assert.equal(await projectRow('Invoice export').count(), 0)
  await projectRow('Calculator').click()
  await page.waitForURL(url => url.searchParams.get('project') === project)
  await button('Switch project, current project Calculator').waitFor()
  assert.deepEqual(repositories, [])
  const status = page.getByRole('dialog', { name: 'Status' })
  const repo = status.getByRole('link', { name: 'Repository', exact: true })
  await button('Status').click()
  assert.equal(await repo.getAttribute('href'), 'https://github.com/example/calculator')
  assert.equal(await repo.getAttribute('rel'), 'noopener noreferrer')
  await page.keyboard.press('Escape')
  await status.waitFor({ state: 'hidden' })
  await openNavigation()
  await projectRow('Invoice export').click()
  await page.waitForURL(url => url.searchParams.get('project') === other)
  await page.waitForURL(url => url.searchParams.get('conversation') === draft)
  await message.waitFor()
  assert.equal(route('conversation'), draft)
  assert.equal(await message.inputValue(), 'Save this draft for exports')
  await button('Status').click()
  await status.getByRole('button', { name: 'Copy path' }).waitFor()
  await controls(page)
  assert.equal(await repo.count(), 0)
  assert.deepEqual(repositories, ['/api/projects/' + project + '/repository', '/api/projects/' + other + '/repository'])
  await page.keyboard.press('Escape')
  await status.waitFor({ state: 'hidden' })
  assert.equal(await message.inputValue(), 'Save this draft for exports')
  console.log('✓ On-demand project badges and repository lookup, hosted link to local path after switching')
  // An unsent non-default role draft must also survive a drawer switch.
  await page.locator('.rail').getByRole('button', { name: /^ADM\b/ }).click()
  await button('New chat').click()
  await keepUsual(page)
  await message.fill('Retain this ADM draft during project navigation')
  assert.equal(route('draft'), 'ADM')
  await openNavigation()
  await projectRow('Calculator').click()
  await page.waitForURL(url => url.searchParams.get('project') === project)
  await button('Switch project, current project Calculator').waitFor()
  await openNavigation()
  await projectRow('Invoice export').click()
  await page.waitForURL(url => url.searchParams.get('project') === other && url.searchParams.get('draft') === 'ADM')
  await message.waitFor()
  assert.equal(await message.inputValue(), 'Retain this ADM draft during project navigation')
  // The seeded CSV conversations predate numbered assignments.
  await page.locator('.rail').getByRole('button', {name: /^DEV · Unnumbered\b/}).click()
  await page.locator('.threads .item').filter({ hasText: 'Check the CSV layout' }).click()
  await page.waitForURL(url => url.searchParams.get('conversation') === draft)
  assert.equal(await message.inputValue(), 'Save this draft for exports')
  assert.deepEqual(posts, [])
  console.log('✓ Left navigation badges, project lookup, owner tools, focus restoration and drafts across project switches')
  const data = await api('state?project=' + other)
  const current = data.projects.find(p => p.id === other)
  const longName = 'Invoice export and reconciliation across currencies'
  await api('projects/' + other, {...current,name:longName})
  await page.getByRole('button',{name:'Switch project, current project ' + longName}).waitFor()
  for (const width of [320,360,390,461,768,861,960,961,1024,1081,1100,1200,1231,1366,1411,1440,1531,1920]) {
    await fits(width)
  }
  await api('projects/' + other, current)
  await fits(390)
  await page.emulateMedia({reducedMotion:'reduce'})
  await message.fill('Save this draft for exports')
  await trigger.click()
  await row(questionText).waitFor()
  await fits(320,680)
  await fits(390)
  await controls(page)
  await shot('checkin-phone')
  await row(questionText).getByRole('button', {name:'Answer in chat'}).click()
  await asks.getByText(questionText).waitFor()
  assert.equal(route('project'), project)
  assert.equal(route('conversation'), question)
  assert.deepEqual(posts, [])
  await asks.getByLabel('Comment on question 1').fill('Round half up.')
  await fits(390)
  await shot('phone-reply')
  await asks.getByRole('button', {name:/Fold the questions away/}).click()
  await page.getByRole('button', {name:'PLN asks 1 question'}).waitFor()
  assert.equal(await message.inputValue(), '')
  console.log('✓ On demand, light and dark, responsive navigation and cross-project question beyond 500 chats')
  // Switching via check-in must preserve drafts, even with a search active.
  await page.goBack()
  await message.waitFor()
  assert.equal(await message.inputValue(), 'Save this draft for exports')
  await button('Back to chats').click()
  const courtesy = page.locator('.threads .item').filter({ hasText: 'Check the CSV layout' })
  assert.match(await courtesy.innerText(), /Anything else\?/)
  assert.equal(await courtesy.locator('.preview.question').count(), 0)
  await page.getByRole('searchbox').fill('zz no match')
  await trigger.click()
  await row('Handle discounts').getByRole('button', {name:'Review'}).click()
  await page.getByLabel('Select run').waitFor()
  assert.equal(route('review'), stalled)
  assert.match(await page.locator('.review').innerText(), /REV stalled/)
  await trigger.click()
  await row(questionText).getByText('1 answer not sent').waitFor()
  // Opening the stalled sprint dismissed it.
  assert.equal(await row('Handle discounts').count(), 0)
  assert.deepEqual(posts.splice(0), [{ path: '/api/runs/' + stalled + '/set-aside', body: {} }])
  await row(questionText).getByRole('button', {name:'Answer in chat'}).click()
  await asks.waitFor()
  assert.equal(await asks.getByLabel('Comment on question 1').inputValue(), 'Round half up.')
  // The answer starts a turn at once beside the other project's running ADM turn.
  const sent = page.waitForResponse(r => new URL(r.url()).pathname === '/api/questions/submit')
  await asks.getByRole('button', {name:'Submit 1 answer'}).click()
  assert.equal((await sent).status(), 200)
  assert.equal(posts.length, 1)
  assert.equal(posts[0].body.conversation, question)
  assert.deepEqual(posts[0].body.answers.map(a => a.comment), ['Round half up.'])
  await asks.waitFor({state:'detached'})
  await waiting.waitFor({state:'detached'})
  await trigger.click()
  await panel.getByText('No questions waiting.').waitFor()
  await row('Plan tax rounding').getByLabel(/running/i).waitFor()
  assert.equal(await row('Plan tax rounding').getByLabel(/queued/i).count(), 0)
  await row('Check the export environment').getByRole('button', {name:'Open chat'}).click()
  await button('Steer agent').waitFor()
  assert.equal(route('conversation'), active.conversation_id)
  assert.equal(await message.inputValue(), '')
  console.log('✓ Drafts, plain courtesy preview, exact stalled review, an answer beside a running turn and question clearance')

  // Only transient activity may be fetched for incoming assistant fragments.
  await trigger.click()
  await row('Check the export environment').waitFor()
  const steer = body => api('runs/' + active.id + '/steer', {id:crypto.randomUUID(), body})
  await changes.hold()
  const scoped = reads
  changes.send({ about: 'machines' })
  await changes.settled()
  changes.send({ about: 'decisions', project })
  await changes.settled()
  assert.equal(reads, scoped)
  console.log('✓ Open Check in rereads 0 times for a machine event and a decision event')
  const before = [reads, states]
  await steer('Stream private samples')
  await page.locator('.reply .activity').filter({hasText:/Private sample 8\b/}).waitFor()
  assert.deepEqual([reads, states], before)
  changes.release()
  assert.doesNotMatch(await panel.innerText(), /Private sample/)
  writeFileSync(releaseAnswer, 'finish')
  await steer('finish now')
  await panel.getByText('No runs in progress.').waitFor()
  console.log('✓ Open check-in updates on completion with zero panel or workspace reads for streamed text')
  await page.keyboard.press('Escape')
  await panel.waitFor({ state: 'hidden' })
  await Promise.all([page.waitForResponse(r => r.url().endsWith('/api/attention') && r.ok()), openNavigation()])
  await navigation.locator('[aria-busy="false"]').waitFor()
  await badge('Calculator', 'New result · 4').waitFor()
  assert.equal(await projectRow('Invoice export').locator('..').locator('.signal.result').count(), 0,
    'ordinary replies are not new work results')
  assert.equal(await navigation.locator('.signal.result').count(), 1, 'only the four files, even after Review')
  const ask = await api('projects/' + other + '/runs', {
    prompt:'Check export permissions\nCHECK_IN_QUESTION Which account owns these exports?', kind:'ask', role:'ADM',
  })
  await badge('Invoice export', 'Needs you').waitFor()
  await closeNavigation()
  await trigger.click()
  await row('Which account owns').waitFor()
  const build = await api('projects/' + project + '/runs', {
    prompt:'Adjust discount limits\nCHECK_IN_QUESTION Which discount limit applies?',
    kind:'build', reviewer:{provider:'codex', workload:'medium'},
  })
  const buildRow = row('Which discount limit applies?')
  await buildRow.waitFor()
  await fits(320)
  await buildRow.getByRole('button',{name:'Review',exact:true}).click()
  await page.getByLabel('Select run').waitFor()
  assert.equal(route('review'), build.id)
  await button('Reply in chat').click()
  await page.locator('.reply-note').waitFor()
  assert.equal(route('conversation'), build.conversation_id)
  assert.match(await page.locator('.reply-note').innerText(), /new paid Build turn.*previous review stays stopped/is)
  const lines = await page.locator('.reply-note span').evaluate(el => {
    const range = document.createRange()
    range.selectNodeContents(el)
    return new Set([...range.getClientRects()].filter(r => r.width > 0).map(r => Math.round(r.top))).size
  })
  assert(lines > 0 && lines <= 3, `Question reply guidance used ${lines} lines at 320px`)
  assert.equal(await message.inputValue(), '')
  await button('Ask').click()
  assert.match(await page.locator('.reply-note').innerText(), /new paid Ask turn/)
  await trigger.click()
  await buildRow.getByRole('button', {name:'Set aside'}).click()
  await buildRow.waitFor({state:'hidden'})
  await row('Which account owns').waitFor()
  assert.equal(await row('Adjust discount limits').count(), 0)
  assert.deepEqual(posts.slice(1), [{path:'/api/runs/' + build.id + '/set-aside', body:{}}])
  await button('Close').click()
  await until(async () => await waiting.getAttribute('aria-label') === '1 question for you', 'the header count after setting aside the build')
  assert.equal(await waiting.locator('.sig-n').innerText(), '1')
  assert.equal(await page.locator('.reply-note').count(), 0)
  assert.match(await page.getByRole('log').innerText(), /Which discount limit applies\?/)
  await page.reload()
  await message.waitFor()
  await trigger.click()
  await row('Which account owns').waitFor()
  assert.equal(await row('Adjust discount limits').count(), 0)
  const { questions: [open] } = await api('questions?project=' + other)
  assert.equal(open.run_id, ask.id)
  await api('questions/submit', {id:crypto.randomUUID(), answers:[], defer:[{id:open.id, version:open.version}]})
  await panel.getByText('No questions waiting.').waitFor()
  console.log('✓ Reviewed build, mode, empty composer, exact set-aside and dismissal across reloads')

  // A stale check-in may have been fully decoded before access was revoked.
  const guestUrl = await serve(socket, host, login, servers)
  const guest = await browser.newPage({viewport:{width:360,height:800}})
  guest.setDefaultTimeout(7500)
  guest.on('pageerror', e => issues.push(e.message))
  await guest.goto(guestUrl + '/?project=' + other)
  await guest.getByRole('button', {name:'Check in'}).click()
  const guestPanel = guest.getByRole('dialog',{name:'Check in'})
  await guestPanel.getByText('No questions waiting.').waitFor()
  assert.equal(await guestPanel.getByRole('article').count(), 0)
  await api('projects/' + project + '/runs', {
    prompt:'Check the layout\nCHECK_IN_QUESTION Private review request?', kind:'ask', role:'REV',
  }, guestUrl)
  await guestPanel.getByText('Private review request?').waitFor()
  assert.doesNotMatch(await panel.innerText(), /Private review request/)
  await guest.evaluate(() => {
    const fetch = window.fetch
    window.fetch = async (path, options) => {
      if (path !== '/api/check-in') return fetch(path, options)
      window.fetch = fetch
      const data = await (await fetch(path, options)).json()
      await new Promise(resolve => { window.release = resolve })
      return Response.json(data)
    }
  })
  await guest.getByRole('button', {name:'Refresh check-in'}).click()
  await guest.waitForFunction(() => !!window.release)
  await api('projects/' + project + '/members', {login, role:'remove'})
  await guestPanel.getByText('No questions waiting.').waitFor()
  await guest.evaluate(async () => { window.release(); await new Promise(requestAnimationFrame) })
  assert.doesNotMatch(await guestPanel.innerText(), /Private review request/)
  await api('projects/' + other + '/members', {login, role:'remove'})
  await guest.getByRole('heading', {name:'Project access needed'}).waitFor()
  assert.equal(await guest.getByRole('button',{name:'Check in'}).count(), 0)
  console.log('✓ Fixed login per browser, membership revocation during delayed check-in and last access removal')

  // The only distinguishing text on these two questions is the end of
  // each project name. A phone has no hover tooltip to recover it.
  await page.bringToFront()
  await theme('Dark')
  const europe = 'Customer invoicing integration Europe'
  const america = 'Customer invoicing integration North America'
  const projects = (await api('state')).projects
  const rename = (id, name) => api('projects/' + id, { ...projects.find(p => p.id === id), name })
  const both = panel.getByRole('region', {name:'Questions for you'})
  const visibleName = async (container, name) => {
    const label = container.getByText(name, {exact:true})
    await label.waitFor()
    assert(await label.evaluate(el => el.clientWidth > 0 && el.scrollWidth <= el.clientWidth + 1 &&
      el.scrollHeight <= el.clientHeight + 1 && el.getBoundingClientRect().left >= 0 &&
      el.getBoundingClientRect().right <= innerWidth), 'clipped name: ' + name)
  }
  const matching = []
  for (const [id, name] of [[project, europe], [other, america]]) {
    await rename(id, name)
    const turn = await api('projects/' + id + '/runs', {kind:'ask', prompt:'Choose layout\nCHECK_IN_QUESTION Which layout?'})
    matching.push({ id, name, turn })
    await both.getByRole('article').filter({hasText:name}).getByText('Which layout?').waitFor()
  }
  for (const width of [1366, 390, 320]) {
    await fits(width)
    for (const { name } of matching) await visibleName(both, name)
    await shot('checkin-similar-' + width)
  }
  for (const { id, name, turn } of matching) {
    await both.getByRole('article').filter({hasText:name}).getByRole('button', {name:'Answer in chat'}).click()
    await page.getByRole('complementary', {name:'Questions from DEV, 1 open'}).getByText('Which layout?').waitFor()
    assert.equal(route('project'), id)
    assert.equal(route('conversation'), turn.conversation_id)
    await page.keyboard.press('Escape')
    if (id === project) await trigger.click()
  }
  await openNavigation()
  for (const width of [1366, 390, 320]) {
    await fits(width)
    for (const { id, name } of matching) {
      await visibleName(navigation, name)
      const { shared, path } = projects.find(p => p.id === id)
      await projectRow(name).locator('..').getByText(shared ? 'Shared' : 'Personal', { exact: true }).waitFor()
      assert(!(await projectRow(name).locator('..').innerText()).includes(path))
    }
    await shot('switcher-similar-' + width)
  }
  await projectSearch.fill('north america')
  await projectRow(america).waitFor()
  assert.equal(await projectRow(europe).count(), 0)
  await projectSearch.fill(projects.find(p => p.id === project).path)
  await projectRow(europe).waitFor()
  assert.equal(await projectRow(america).count(), 0)
  await projectSearch.fill('')
  await projectRow(europe).click()
  await button('Switch project, current project ' + europe).waitFor()
  assert.equal(route('project'), project)
  const unbroken = 'CustomerInvoicing'.repeat(7)
  await rename(project, unbroken)
  await button('Switch project, current project ' + unbroken).click()
  await visibleName(navigation, unbroken)
  await fits(320)
  await closeNavigation()
  await trigger.click()
  await visibleName(both, unbroken)
  await fits(320)
  assert.deepEqual(issues, [])
  console.log('✓ Matching questions show both full project names, exact chat targets and unbroken names at 320px')
}

async function checkActivity({ question, pause, file, work, holds }) {
  const projectURL = local + '/?project=' + project
  const chat = id => projectURL + '&conversation=' + id
  const planner = page.locator('.rail .seat').filter({ hasText: 'PLN 1' })
  const agent = async (state, selected = false) => {
    const target = state ? '[data-activity=' + state + ']' : ':not([data-activity])'
    await page.locator('.rail .seat' + target).filter({ hasText: 'PLN 1' }).waitFor()
    assert.equal(await planner.getAttribute('aria-pressed'), String(selected))
    // A request or a result is the one sign at the right. Work and a pause are the glow behind the icon.
    const marks = planner.getByRole('img')
    const sign = { needs: 'question', result: 'result' }[state]
    assert.equal(await marks.count(), sign ? 1 : 0)
    if (sign) assert(await marks.getAttribute('aria-label') && await marks.getAttribute('data-status') === sign)
    const glow = await planner.getAttribute('data-ripple')
    if (state === 'running') assert.equal(glow, 'working')
    if (state === 'paused') assert.equal(glow, 'paused')
    if (!state) assert.equal(glow, null)
    assert.equal((await planner.boundingBox()).height, 40)
    assert.equal(await planner.innerText(), 'PLN 1')
  }
  const count = async n => {
    const snapshot = (await api('attention')).activity[project]
    assert.equal(snapshot?.result?.total ?? 0, n)
  }
  const observed = id => page.waitForResponse(r => r.url().endsWith('/conversations/' + id + '/seen') && r.ok())
  const selection = {provider: 'codex', workload: 'medium'}
  const start = (prompt, feature_id) => api('projects/' + project + '/runs', {kind:'ask', role:'PLN', lane:1, prompt, selection, feature_id})
  const spec = (title, feature) => start(title + '\nBENCH ' + JSON.stringify({call:[['update_project_record',
    { action:'save_document', title, document_kind:'spec', body:'Check each invoice amount.' }]]}), feature)
  const row = projectRow('Receipts').locator('..')
  const results = n => row.getByRole('button', { name:'New result' + (n > 1 ? ' · ' + n : ''), exact:true })

  // A verified build still has a foreground receipt, but no notice.
  await count(1)
  await Promise.all([observed(work.chat), page.goto(chat(work.chat))])
  await count(1)
  await agent('needs')
  await page.goto(local + '/?project=' + other + '&tab=settings')
  await openNavigation()
  await results(1).waitFor()
  await row.locator('.signal.paused').waitFor()
  const saved = await spec('Export spec')
  await results(2).waitFor({ timeout: 59_000 })
  await results(2).focus()
  const details = navigation.getByRole('tooltip')
  assert.deepEqual((await details.locator('div').allTextContents()).sort(), ['PLN 1 · New file', 'PLN 1 · Saved spec'])
  assert.equal(route('project'), other)
  await closeNavigation()

  // Keep the new spec on screen in a hidden document. Loading the file
  // above the viewport in a foreground document must not clear it either.
  await page.addInitScript(id => {
    if (new URL(location.href).searchParams.get('conversation') === id) {
      Object.defineProperty(document, 'visibilityState', { value: 'hidden' })
      Object.defineProperty(document, 'hidden', { value: true })
    }
  }, saved.conversation_id)
  await page.goto(chat(saved.conversation_id))
  const receipt = page.locator('[role=log] li[data-result]')
  await receipt.waitFor()
  await receipt.scrollIntoViewIfNeeded()
  await page.waitForTimeout(500)
  await count(2)
  await page.goto(chat(file.chat))
  const link = page.locator('[role=log] [data-output][data-result]')
  await link.waitFor()
  await page.waitForFunction(() => document.querySelector('[data-output][data-result]').getBoundingClientRect().bottom < 0)
  await page.waitForTimeout(500)
  await count(2)
  await agent('needs', true)
  const chats = page.locator('.history .thread .chat-activity [data-activity=result]')
  assert.equal(await chats.count(), 2)
  await Promise.all([observed(file.chat), link.scrollIntoViewIfNeeded()])
  await count(1)
  await chats.filter({ hasText: 'New file' }).waitFor({ state:'detached' })
  await chats.filter({ hasText: 'Saved spec' }).waitFor()
  assert.equal(await chats.count(), 1)
  await openNavigation()
  await results(1).waitFor()
  assert.equal(await results(1).innerText(), '')
  await closeNavigation()
  await Promise.all([observed(saved.conversation_id), chats.filter({ hasText: 'Saved spec' }).click()])
  await count(0)
  await agent('needs', true)

  // A second save, a pause and ordinary running work share one agent.
  // Even an unselected card shows exactly one state, in priority order.
  await page.goto(projectURL + '&draft=ADM')
  await agent('needs')
  const another = await spec('Billing spec')
  await openNavigation()
  await results(1).waitFor()
  const live = await start('Long running statement check')
  await row.locator('.signal.running').waitFor()
  await closeNavigation()
  await agent('needs')
  await shot('activity-priority')
  await api('runs/' + question.id + '/set-aside', {})
  await agent('result')
  await Promise.all([observed(another.conversation_id), page.goto(chat(another.conversation_id))])
  await page.goto(projectURL + '&draft=ADM')
  await agent('paused')
  await api('runs/' + pause.id + '/cancel', {})
  await agent('running')
  await api('runs/' + live.id + '/steer', {id:crypto.randomUUID(), body:'finish now'})
  await agent(undefined)
  await count(0)
  assert.deepEqual(posts, [])
  console.log('✓ Private foreground-only receipts, old results, project refresh and unselected agent priority')

  // Named stages hand the glow off with the seat: sprint work looks like any other work.
  // Observe the actual conductor, including a mini-sprint in a numbered DEV conversation.
  await api('projects/' + project + '/team', {mode: 'small'})
  const active = page.locator('.rail .seat[data-ripple=working][data-activity=running]')
  const stage = async (role, text) => {
    const marked = active.filter({hasText: role})
    await marked.waitFor({ timeout: 25_000 })
    assert.equal(await active.count(), 1)
    assert((await marked.getAttribute('aria-label')).split('\n')[1].startsWith(text + ' · '))
    assert.equal(await marked.getByRole('img').count(), 0)
    assert.equal(await page.locator('.rail .striped').count(), 0)
  }
  const reviewer = {provider:'claude', workload:'medium', model:'sonnet'}
  const finished = (turn, status) => page.waitForFunction(async ([chat, status]) => {
    const data = await (await fetch('/api/state?conversation=' + chat)).json()
    return data.runs[0].status === status
  }, [turn.conversation_id, status], {polling:500, timeout:25_000})
  for (const [kind, name] of [['sprint', 'Sprint'], ['build', 'Mini-sprint']]) {
    const feature = await api('projects/' + project + '/features', {title:'Totals ' + kind, status:'next'})
    const plan = await spec('Amounts ' + kind, feature.id)
    // The receipt arrives during the turn. Let PLN finish before counting active seats.
    await finished(plan, 'complete')
    await openNavigation()
    await results(1).waitFor()
    await closeNavigation()
    const turn = await api('projects/' + project + '/runs', {
      kind, feature_id:feature.id, prompt:'Add the two invoice amounts REV_SLOW HOLD:activity-' + kind, lane:1, selection, planner:reviewer, reviewer,
    })
    await stage('DEV 1', name + ' · Development')
    await shot('activity-' + kind)
    writeFileSync(holds + '/activity-' + kind, 'finish')
    await stage('REV 1', name + ' · Review')
    // Both receive the feature's specs, but only the sprint builds them.
    await openNavigation()
    await finished(turn, 'verified')
    if (kind === 'sprint') await row.locator('.signal.result').waitFor({state:'detached'})
    else await results(1).waitFor()
    await closeNavigation()
    // Nothing here was seen working live, so DEV 1 asks once about the card. Its next work
    // would glow behind that sign. Answered, the seat is quiet again.
    const seat = page.locator('.rail .seat').filter({ hasText: 'DEV 1' })
    await seat.and(page.locator('[data-activity=needs]')).getByRole('img', { name: 'Ship the card?' }).waitFor()
    await api('runs/' + turn.id + '/card', { choice: 'ship' })
    await seat.and(page.locator(':not([data-activity]):not([data-ripple])')).waitFor()
    await count(kind === 'sprint' ? 0 : 1)
    if (kind === 'build') await Promise.all([observed(plan.conversation_id), page.goto(chat(plan.conversation_id))])
    await page.goto(projectURL + '&draft=ADM')
  }
  assert.deepEqual(issues, [])
  console.log('✓ Only the active DEV and REV seats glow for sprint and mini-sprint work')
}

try {
  if (standstill) await checkStandstill()
  else if (activity) await checkActivity(activity)
  else await checkIn()
} finally {
  await Promise.all([browser.close(), ...servers.map(server => server.close())])
}
