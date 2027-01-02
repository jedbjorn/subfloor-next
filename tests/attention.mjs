// Run only through integration.py --attention-ui on the disposable local host.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { serve } from './serve.mjs'
import { pushes } from './pushes.mjs'
import { launch } from './page.mjs'

const [port, phase, json] = process.argv.slice(2)
const { project, socket, host, member, fresh } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const servers = []
const labels = { red: 'Needs attention now', amber: 'Needs attention soon', blue: 'Work running',
  green: 'Work finished', none: 'Nothing to report' }

const browser = await launch()
const issues = []
async function open(origin, path, viewport = { width: 1280, height: 860 }) {
  const page = await browser.newPage({ viewport, reducedMotion: 'reduce' })
  page.setDefaultTimeout(7500)
  page.on('pageerror', e => issues.push(e.message))
  page.pushes = await pushes(page)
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
    const hidden = await browser.newPage()
    const hide = Promise.withResolvers()
    const reads = { attention: 0, exposure: 0 }
    await hidden.route(/\/api\/(attention$|exposure\?open=true$)/, async route => {
      const { pathname } = new URL(route.request().url())
      const name = pathname.split('/').at(-1)
      const response = await route.fetch()
      const json = await response.json()
      if (++reads[name] === 1) {
        await hide.promise
        json.refresh_in = 200
      }
      await route.fulfill({ response, json })
    })
    await hidden.goto(local + '/?project=' + project)
    await hidden.getByRole('button', { name: 'New chat', exact: true }).first().waitFor()
    await hidden.evaluate(() => Object.defineProperty(document, 'hidden', { value: true }))
    hide.resolve()
    await hidden.waitForFunction(() => performance.getEntriesByType('resource').filter(
      entry => entry.name.includes('/api/exposure?open=true')).length >= 2 &&
      performance.getEntriesByType('resource').filter(
        entry => entry.name.endsWith('/api/attention')).length >= 2)
    await hidden.close()
  } else if (phase === 'running') {
    const page = await open(local, '/?project=' + project)
    await dot(page, 'blue')
    await drawer(page)
    const row = navigation(page).locator('.item').filter({ hasText: 'Calculator' })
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
      const row = navigation(page).locator('.item').filter({ hasText: 'Calculator' })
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
      await controls(page)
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
    const freshRow = nav.locator('.item').filter({ hasText: 'fresh' })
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
  } else if (phase === 'grouped') {
    const { asks } = JSON.parse(json)
    const page = await open(local, '/?tab=settings&project=' + fresh)
    const nav = await drawer(page)
    const row = nav.locator('.item').filter({ hasText: 'Calculator' })
    const questions = row.locator('.signal.needs')
    const files = row.locator('.signal.files')
    const results = row.locator('.signal.result')
    const details = nav.getByRole('tooltip')
    await questions.waitFor()
    assert.equal(await questions.innerText(), '2')
    assert.equal(await results.innerText(), '2')
    assert.equal(await files.innerText(), '')
    assert.equal(await row.locator('.signal.failed').count(), 1)
    assert.equal(await row.locator('.signal.running').count(), 1)
    const star = row.locator('.star')
    const before = page.url()
    // The host closes finished chats every few seconds, which reads everything again.
    await page.pushes.hold()
    const reads = []
    page.on('request', r => { if (r.url().includes('/api/')) reads.push(new URL(r.url()).pathname) })
    await questions.hover()
    await details.waitFor()
    assert.deepEqual((await details.locator('div').allTextContents()).sort(),
      ['PLN 1 · Waiting for your answer', 'REV 1 · Waiting for your answer'])
    await results.focus()
    await details.getByText('PLN 1 · New file').first().waitFor()
    assert.equal(await details.locator('div').count(), 2)
    await files.click()
    await details.getByText(/Feature #.*Files will be deleted/).waitFor()
    assert.equal(page.url(), before)
    assert.equal(await star.getAttribute('aria-pressed'), 'false')
    assert.deepEqual(reads, [])
    page.pushes.release()
    for (const width of [1280, 320]) {
      await page.setViewportSize({ width, height: 800 })
      // A narrower list wraps its signs away from the resting pointer, which closes the details.
      await files.hover()
      await page.waitForFunction(() => {
        const box = document.querySelector('[role=tooltip]')?.getBoundingClientRect()
        return box && box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight
      })
      const [personal, shared] = await nav.locator('.item').evaluateAll(rows => rows.map(row => {
        const bounds = node => node.getBoundingClientRect()
        const label = bounds(row.querySelector('.sharing'))
        const icons = Array.from(row.querySelectorAll('.signal'), bounds)
        const star = bounds(row.querySelector('.star'))
        return [label.width, label.height, icons[0].left, icons.every(i => i.right <= star.left)]
      }))
      assert.deepEqual(personal, shared)
      assert(personal.at(-1), 'each icon fits before its own star')
      await shot(page, 'grouped-' + width)
    }
    for (const [i, id] of asks.entries()) {
      const res = await page.request.post(local + '/api/runs/' + id + '/set-aside', { data: {} })
      assert(res.ok())
      if (i) await questions.waitFor({state:'hidden'})
      else await row.getByRole('button', { name: 'Needs you', exact: true }).waitFor()
      assert.equal(await files.innerText(), '')
      assert.equal(await results.innerText(), '2')
    }
    const phone = await browser.newPage({ viewport: {width: 320, height: 700}, hasTouch: true, isMobile: true })
    await phone.goto(local + '/?tab=settings&project=' + fresh)
    const phoneNav = await drawer(phone)
    const address = phone.url()
    await phoneNav.locator('.signal.result').tap()
    await phoneNav.getByRole('tooltip').waitFor()
    assert.equal(phone.url(), address)
    assert.equal(await phoneNav.getByRole('tooltip').locator('div').count(), 2)
    await shot(phone, 'inspect-phone')
    console.log('✓ Distinct authorized questions, files and failures, grouped and inspected by pointer, keyboard and touch')
  } else if (phase === 'pages') {
    const { older, current } = JSON.parse(json)
    const chat = id => '/?project=' + fresh + '&conversation=' + id
    const page = await open(local, chat(current))
    const row = page.locator('.threads button[title="Old invoices"]')
    const mark = row.locator('[data-activity=result]')
    await mark.waitFor()
    const planner = page.locator('.rail .seat[data-activity=result]').filter({ hasText: 'PLN 1' })
    await planner.waitFor()
    const nav = await drawer(page)
    const results = nav.locator('.item').filter({ hasText: 'fresh' }).locator('.signal.result')
    const details = nav.locator('.details[role=region]')
    const reads = []
    page.on('request', r => {
      if (r.url().includes('/activity?') || r.url().endsWith('/seen')) reads.push(new URL(r.url()).search)
    })
    const before = page.url()
    await results.hover()
    await details.getByText('1–100 of 205').waitFor()
    assert.equal(await details.locator('li').count(), 100)
    await results.focus()
    await page.keyboard.press('Tab')
    await page.keyboard.press('Tab')
    assert.equal(await page.locator(':focus').innerText(), 'Next')
    assert.deepEqual(reads, [])
    await page.keyboard.press('Enter')
    await details.getByText('101–200 of 205').waitFor()
    assert.equal(await details.locator('li').count(), 100)
    await details.getByText('Next').click()
    await details.getByText('201–205 of 205').waitFor()
    assert.equal(await details.locator('li').count(), 5)
    assert.equal(await details.locator('li').last().innerText(), 'PLN 1 · New file')
    await details.getByText('Previous').click()
    await details.getByText('101–200 of 205').waitFor()
    await details.getByText('Previous').click()
    await details.getByText('1–100 of 205').waitFor()
    assert.deepEqual(reads, [100, 200, 100].map(n => '?state=result&offset=' + n))
    assert.equal(page.url(), before)
    await page.keyboard.press('Escape')
    if (await nav.isVisible()) await page.keyboard.press('Escape')
    await nav.waitFor({state:'hidden'})
    await mark.waitFor()
    const phone = await browser.newPage({ viewport: {width: 320, height: 700}, hasTouch: true, isMobile: true })
    await phone.goto(local + '/?tab=settings&project=' + fresh + '&conversation=' + current)
    const phoneNav = await drawer(phone)
    const address = phone.url()
    await phoneNav.locator('.item').filter({ hasText: 'fresh' }).locator('.signal.result').tap()
    const phoneDetails = phoneNav.locator('.details[role=region]')
    await phoneDetails.getByText('Next').tap()
    await phoneDetails.getByText('101–200 of 205').waitFor()
    assert.equal(phone.url(), address)
    assert(await phoneDetails.evaluate(el => el.scrollWidth <= el.clientWidth))
    await phone.close()
    const second = await open(local, chat(older))
    await second.locator('.threads button[title="Old invoices"][aria-current=true]').waitFor()
    await planner.waitFor({state:'detached'})
    await mark.waitFor({state:'detached'})
    await row.waitFor()
    assert.equal(page.url(), before)
    console.log('✓ All 205 results inspectable on demand, old history and agent update after a separate window reads one')
  } else throw new Error('Unknown phase ' + phase)
  assert.deepEqual(issues, [])
} finally {
  await Promise.all(servers.map(s => s.close()))
  await browser.close()
}
