// Driven by integration.py --git-status: the Git icon of a chat and its list,
// the pull requests in Check in, and the connection in Settings.
import { strict as assert } from 'node:assert'
import { existsSync, mkdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { serve } from './serve.mjs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { pid, adopted, off, shared, run, several, socket, host, login } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const github = 'https://github.com/example/calculator'
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const issues = [], servers = []
async function open(base, viewport) {
  const page = await browser.newPage({ viewport })
  page.setDefaultTimeout(7500)
  page.on('pageerror', e => issues.push(e.message))
  await page.route('**/*', route => {
    if (new URL(route.request().url()).origin === base) return route.continue()
    issues.push(route.request().url())
    return route.abort()
  })
  return page
}
const page = await open(origin, { width: 1920, height: 1080 })
const shots = process.env.SF_SCREENSHOTS
if (shots) mkdirSync(shots, { recursive: true })
async function shot(name) {
  if (!shots) return
  for (const theme of ['Dark', 'Light']) {
    await page.evaluate(t => { document.documentElement.dataset.theme = t }, theme)
    await page.waitForTimeout(250)
    await page.screenshot({ path: `${shots}/${name}-${theme.toLowerCase()}.png` })
  }
}
const fits = async (width, height = 900) => {
  await page.setViewportSize({ width, height })
  const overflow = await page.locator('body, .threads, .thread, dialog, dialog .body, section.pulls, .git-list')
    .evaluateAll(rows => rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName))
  assert.deepEqual(overflow, [], 'overflow at ' + width)
}
const row = title => page.locator('.threads .thread').filter({ hasText: title })
const icon = title => row(title).locator('[data-git]').first()
const button = title => row(title).locator('.git-work > button')
const list = page.locator('.git-list')
const lines = () => list.locator('li').evaluateAll(rows => rows.map(li =>
  [li.querySelector('[data-git]').dataset.git, li.querySelector('.title').textContent, li.querySelector('small')?.textContent ?? '', li.querySelector('a')?.href ?? '']))

try {
  // Start without opening a delivered result, so every finished chat is still unread.
  await page.goto(origin + '/?project=' + pid + '&draft=DEV&lane=1')
  await page.getByRole('heading', { name: 'DEV 1 history', exact: true }).waitFor()
  await row('Add a tax rate').waitFor()
  const states = {
    'Add a tax rate': ['ready', '#101 · Ready to merge'],
    'Round to cents': ['failed', '#102 · Checks failed · Tests'],
    'Sum by client': ['unstable', '#103 · Draft · Not reviewed'],
    'Export as CSV': ['merged', '#104 · Merged'],
    'Print layout': ['closed', '#105 · Closed without merging'],
    'Split the invoice export': ['failed', '3 pull requests · Checks failed · Lint'],
    'Correct addition': ['missing', 'No pull request'],
  }
  for (const [title, [state, name]] of Object.entries(states)) {
    assert.equal(await icon(title).getAttribute('data-git'), state, title)
    assert.equal(await button(title).getAttribute('aria-label'), name)
    // The unread result is distinct from Git. No additional completion check.
    const status = row(title).locator('.item [data-status]')
    assert.equal(await status.getAttribute('data-status'), 'result', title)
    assert.equal(await status.getAttribute('aria-label'), 'DEV 1 · Finished work', title)
  }
  // Work that stopped keeps its sign; a question and work without a pull request have no icon.
  assert.equal(await icon('Speed up totals').getAttribute('data-git'), 'ready')
  assert.equal(await row('Speed up totals').locator('.item [data-status]').getAttribute('data-status'), 'blocked')
  for (const title of ['Which currency is used?', 'Fix the header']) {
    await row(title).waitFor()
    assert.equal(await row(title).locator('[data-git]').count(), 0, title)
  }
  assert.equal(await page.locator('.threads button button, .threads a button, .threads button a').count(), 0)
  await fits(1920, 1080)
  await shot('chats')
  // Reading the result leaves only the Git icon in the finished chat.
  const finished = row('Add a tax rate')
  await finished.locator('.item').click()
  await finished.locator('.item [data-status]').waitFor({ state: 'detached' })
  assert.equal(await icon('Add a tax rate').getAttribute('data-git'), 'ready')
  assert.equal(await button('Add a tax rate').getAttribute('aria-label'), '#101 · Ready to merge')
  console.log('✓ Every state has its icon in the row; a chat that needs the person keeps its sign')

  // Pointing shows the list and does not open the chat; leaving puts it away.
  const at = page.url()
  await button('Split the invoice export').hover()
  await list.waitFor()
  assert.deepEqual(await lines(), [
    ['unstable', '#108 Name the files by month', 'Merge conflicts', github + '/pull/108'],
    ['failed', '#107 Keep the old columns', 'Checks failed · Lint', github + '/pull/107'],
    ['merged', '#106 Split the export', 'Merged', github + '/pull/106'],
  ])
  const link = list.getByRole('link').first()
  assert.equal(await link.getAttribute('target'), '_blank')
  assert.equal(await link.getAttribute('rel'), 'noopener noreferrer')
  await link.hover()
  await page.waitForTimeout(400)
  assert(await list.isVisible())
  await page.mouse.move(1300, 700)
  await list.waitFor({ state: 'detached' })
  // A click keeps it; a click elsewhere ends it.
  await button('Split the invoice export').click()
  await list.waitFor()
  await page.mouse.move(1300, 700)
  await page.waitForTimeout(400)
  assert.equal(await button('Split the invoice export').getAttribute('aria-expanded'), 'true')
  await shot('chats-list')
  await page.mouse.click(1300, 700)
  await list.waitFor({ state: 'detached' })
  // The same with the keyboard.
  await button('Split the invoice export').focus()
  await page.keyboard.press('Enter')
  await list.waitFor()
  await page.keyboard.press('Tab')
  assert.equal(await page.evaluate(() => document.activeElement?.href), github + '/pull/108')
  await page.keyboard.press('Escape')
  await list.waitFor({ state: 'detached' })
  assert(await button('Split the invoice export').evaluate(el => el === document.activeElement))
  assert.equal(page.url(), at)
  // Work without a pull request leads to where one is opened.
  await button('Correct addition').click()
  await list.getByRole('button', { name: /No pull request/ }).click()
  await page.waitForURL(url => url.searchParams.get('review') === run)
  await page.getByRole('button', { name: 'Git handoff', exact: true }).waitFor()
  console.log('✓ The list opens by pointing, click and Enter, links to GitHub, and closes with Escape')

  await page.goto(origin + '/?project=' + pid)
  await row('Add a tax rate').waitFor()
  for (const width of [390, 320]) {
    await page.goto(origin + '/?project=' + pid + '&inbox=1')
    await page.setViewportSize({ width, height: 844 })
    await row('Split the invoice export').waitFor()
    await fits(width, 844)
    await button('Split the invoice export').click()
    await list.waitFor()
    await fits(width, 844)
    const box = await list.boundingBox()
    assert(box.x >= 0 && box.x + box.width <= width, JSON.stringify(box))
    if (width === 390) await shot('phone-chats')
    await page.keyboard.press('Escape')
  }
  await page.setViewportSize({ width: 1920, height: 1080 })

  // Check in: the last section, this project first.
  await page.goto(origin + '/?project=' + pid)
  const checkIn = page.getByRole('button', { name: 'Check in', exact: true })
  const panel = page.getByRole('dialog', { name: 'Check in' })
  const pulls = panel.getByRole('region', { name: 'Pull requests' })
  const line = text => pulls.locator('.pull').filter({ hasText: text })
  await checkIn.click()
  await line('Bump left-pad').waitFor()
  assert.equal(await panel.locator('section').last().getAttribute('aria-label'), 'Pull requests')
  assert.equal(await pulls.getByRole('button', { name: 'This project' }).getAttribute('aria-pressed'), 'true')
  for (const [text, state, words] of [
    ['Correct addition', 'missing', 'No pull request'],
    ['#103', 'unstable', 'Not reviewed'],
    ['#101', 'ready', 'Ready to merge'],
    ['#102', 'failed', 'Checks failed'],
    ['#120', 'unstable', 'Not reviewed · dependabot'],
    ['#121', 'ready', 'Ready to merge · teammate'],
    ['#122', 'unstable', 'New commits since approval · teammate'],
  ]) {
    assert.equal(await line(text).locator('[data-git]').getAttribute('data-git'), state, text)
    assert((await line(text).locator('small').innerText()).startsWith(words), text)
  }
  assert.equal(await line('#120').getAttribute('href'), github + '/pull/120')
  assert.equal(await pulls.getByRole('link', { name: '4 more on GitHub' }).getAttribute('href'), github + '/pulls')
  await line('Bump left-pad').scrollIntoViewIfNeeded()
  await shot('checkin')
  await pulls.getByRole('button', { name: 'All projects' }).click()
  const project = name => pulls.getByRole('group', { name, exact: true })
  await project('readonly').getByText('GitHub not connected').waitFor()
  assert.match(await project('readonly').innerText(), /can’t push/)
  await project('Calculator').getByText('Bump left-pad').waitFor()
  await fits(1920, 1080)
  await pulls.getByRole('button', { name: 'All projects' }).scrollIntoViewIfNeeded()
  await shot('checkin-all')
  await panel.locator('section').last().evaluate(el => el.scrollIntoView({ block: 'end' }))
  await shot('checkin-all-end')
  // The choice stays, on a phone too.
  await page.reload()
  await page.setViewportSize({ width: 390, height: 844 })
  await checkIn.click()
  await project('readonly').waitFor()
  await fits(390, 844)
  await page.setViewportSize({ width: 1920, height: 1080 })
  await pulls.getByRole('button', { name: 'Open the chat of #107' }).click()
  await page.waitForURL(url => url.searchParams.get('conversation') === several)
  await checkIn.click()
  await project('readonly').getByRole('button', { name: 'Connect' }).click()
  await page.waitForURL(url => url.searchParams.get('project') === off && url.searchParams.get('settings') === 'github')
  console.log('✓ Check in lists this project or all of them, remembers which, and leads to GitHub, the chat and the connection')

  // Not connected: the repository of the folder stands ready, and the reason.
  const field = page.getByLabel('GitHub.com repository')
  await field.waitFor()
  assert.equal(await field.inputValue(), 'example/readonly')
  await page.getByText('The server’s GitHub sign-in can’t push to this repository.').waitFor()
  await shot('settings-github-off')
  await page.goto(origin + '/?project=' + off)
  assert.equal(await button('Read the notes').getAttribute('aria-label'), 'GitHub not connected · The server’s GitHub sign-in can’t push to this repository')
  assert.equal(await icon('Read the notes').getAttribute('data-git'), 'off')
  await shot('chats-off')
  await button('Read the notes').click()
  await page.waitForURL(url => url.searchParams.get('settings') === 'github')
  await page.goto(origin + '/?project=' + off + '&tab=settings')
  const card = page.locator('form.fields')
  await card.getByLabel('Project folder').waitFor()
  await card.getByText('Not connected').waitFor()
  assert.equal(await card.locator('[data-git=off]').count(), 1)
  await shot('settings-general-off')
  await card.getByRole('button', { name: 'GitHub settings' }).click()
  await page.waitForURL(url => url.searchParams.get('settings') === 'github')
  // Connected by itself: the repository, and one short note.
  await page.goto(origin + '/?project=' + adopted + '&tab=settings')
  const name = card.getByRole('link', { name: 'example/ledger' })
  assert.equal(await name.getAttribute('href'), 'https://github.com/example/ledger')
  await card.getByText('Found in the project folder.').waitFor()
  await shot('settings-general')
  await page.goto(origin + '/?project=' + adopted + '&tab=settings&settings=github')
  await page.getByText('Found in the project folder.').waitFor()
  await shot('settings-github')

  // Another member: the same icon, and who can connect it.
  const remote = await serve(socket, host, login, servers)
  const member = await open(remote, { width: 1366, height: 900 })
  await member.goto(remote + '/?project=' + shared)
  const theirs = member.locator('.threads .thread').filter({ hasText: 'Their own change' })
  await theirs.waitFor()
  const mark = theirs.locator('[data-git=off]')
  assert.match(await mark.getAttribute('title'), /^GitHub not connected · .* · Only the server owner can connect it$/)
  assert.equal(await theirs.locator('.git-work button').count(), 0)
  console.log('✓ Settings name the repository or why there is none; a member sees who can connect it')
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
  for (const server of servers) await server.close()
}
