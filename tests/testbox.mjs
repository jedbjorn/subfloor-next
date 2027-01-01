// Run only through integration.py --testbox-ui on the disposable local host.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { existsSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, json] = process.argv.slice(2)
const { project, missingSandbox } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const server = local + '/?project=' + project + '&tab=admin&admin=Server'
const environments = local + '/?project=' + project + '&tab=admin&admin=Environments'
const desktop = { width: 1280, height: 900 }
const phone = { width: 390, height: 844 }

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
const page = await browser.newPage({ viewport: desktop, reducedMotion: 'reduce' })
page.setDefaultTimeout(7500)
page.on('pageerror', e => issues.push(e.message))
await page.route(/^https?:\/\/(?!127\.0\.0\.1:)/, route => { issues.push(route.request().url()); return route.abort() })

async function shot(name) {
  if (process.env.SF_SCREENSHOTS) {
    await page.evaluate(() => document.fonts.ready)
    const card = block().locator('xpath=ancestor::article')
    await card.scrollIntoViewIfNeeded()
    await card.screenshot({ path: process.env.SF_SCREENSHOTS + '/testbox-' + name + '.png', animations: 'disabled' })
  }
}
async function theme(value) {
  const res = await page.request.post(local + '/api/preferences', { data: { theme: value } })
  assert(res.ok())
  await page.reload()
  await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
}
let boxName = 'box1'
const block = () => page.getByRole('region', { name: 'Test box ' + boxName, exact: true })
async function noOverflow() {
  const wide = await page.locator('main, article, section').evaluateAll(rows =>
    rows.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.getAttribute('aria-label') || el.className))
  assert.deepEqual(wide, [], 'horizontal overflow at ' + page.viewportSize().width)
}
async function views(name) {
  for (const [mode, size] of [['Light', desktop], ['Dark', desktop], ['Light', phone]]) {
    await page.setViewportSize(size)
    await theme(mode)
    await block().waitFor()
    await noOverflow()
    await shot(name + '-' + mode.toLowerCase() + (size === phone ? '-phone' : ''))
  }
  await page.setViewportSize(desktop)
}

try {
  if (phase === 'look') {
    await page.goto(server)
    const card = block()
    await card.getByText('Test box · Rolling', { exact: true }).waitFor()
    await card.getByText('Needs a look', { exact: true }).waitFor()
    await card.getByText('Box left changes after a run.', { exact: true }).waitFor()
    await card.getByText('Review', { exact: true }).click()
    await card.getByText('listening port added: tcp 0.0.0.0:8080 nginx', { exact: true }).waitFor()
    await card.getByText("Agent's note: nginx was installed before this run", { exact: true }).waitFor()
    await page.getByRole('button', { name: 'Server' }).locator('.badge').waitFor()
    assert.equal(await card.locator('a').count(), 0, 'no help links in the block')
    await views('look')
    // The server does not know which VM it is: the owner can say.
    await card.getByRole('button', { name: 'Is this a VM on this server?' }).click()
    await card.getByLabel("This machine's VM").locator('option', { hasText: 'other-vm · On' }).waitFor({ state: 'attached' })
    await card.getByRole('button', { name: 'Cancel' }).click()
    // Cleaning up is the first choice; accepting the changes is the second.
    assert.match(await card.getByRole('button', { name: 'Clean up with DevOps' }).getAttribute('class'), /\bprimary\b/)
    assert.doesNotMatch(await card.getByRole('button', { name: 'Accept as normal' }).getAttribute('class'), /\bprimary\b/)
    await card.getByRole('button', { name: 'Clean up with DevOps' }).click()
    const message = page.getByLabel('Message DevOps')
    await message.waitFor()
    await page.waitForFunction(() => document.querySelector('textarea[aria-label="Message DevOps"]')?.value)
    assert.equal(await message.inputValue(), 'Test box box1 has changes left after a run. Help me clean it up.')
    await page.goto(server)
    await block().getByRole('button', { name: 'Accept as normal' }).click()
    await block().getByText('Idle', { exact: true }).waitFor()
    await block().getByText(/^Accepted as normal · \d+ min ago$/).waitFor()
    console.log('✓ Needs a look shows the review and both choices; Accept returns the box to Idle')
  } else if (phase === 'temporary') {
    // Serve the previous genuine reading until the first click. Both
    // accepts and the refreshed inventory go through the real server.
    const { machine, first, latest } = JSON.parse(json)
    const endpoint = local + '/api/machines/' + machine + '/test-box/accept'
    const posts = []
    page.on('request', r => { if (r.url() === endpoint) posts.push(r.postDataJSON()) })
    await page.route(local + '/api/machines', async route => {
      if (posts.length) return route.continue()
      const response = await route.fetch()
      const data = await response.json()
      data.machines.find(m => m.id === machine).box = first
      return route.fulfill({ response, json: data })
    })
    await page.goto(server)
    const card = block()
    const accept = card.getByRole('button', { name: 'Accept listed removals' })
    await accept.waitFor()
    assert.equal(await card.getByRole('button', { name: 'Accept as normal' }).count(), 0)
    await card.getByText(first.look.residue[0], { exact: true }).waitFor()
    const old = await accept.elementHandle()
    const rejected = page.waitForResponse(r => r.url() === endpoint)
    await accept.click()
    assert.equal((await rejected).status(), 409)
    for (const item of latest.look.residue) await card.getByText(item, { exact: true }).waitFor()
    assert.equal(await old.evaluate(el => el.isConnected), false)
    assert.deepEqual(posts, [{ revision: first.revision }])
    await page.setViewportSize(phone)
    await noOverflow()
    await accept.click()
    await card.getByText('Idle', { exact: true }).waitFor()
    assert.deepEqual(posts, [{ revision: first.revision }, { revision: latest.revision }])
    await page.reload()
    await block().getByText(/^Accepted as normal · \d+ min ago$/).waitFor()
    console.log('✓ A stale click refreshes the visible removal list. Only a new click accepts the new revision')
  } else if (phase === 'setup') {
    await page.goto(server)
    const card = block()
    await card.getByText('Setup needs attention', { exact: true }).waitFor()
    await card.getByText('Start the guest network service.', { exact: true }).waitFor()
    assert.equal(await card.getByRole('button', { name: /Accept as normal|Clean up with DevOps/ }).count(), 0)
    await views('setup')
    await card.getByRole('button', { name: 'Check again' }).click()
    await card.getByText('Idle', { exact: true }).waitFor()
    await card.getByText('Guest maintenance', { exact: true }).click()
    assert.equal(await card.getByLabel('Guest maintenance action').inputValue(), 'prepare')
    await page.setViewportSize(phone)
    await noOverflow()
    await card.getByRole('button', { name: 'Run when idle' }).click()
    await card.getByText(/^Guest setup verified/).waitFor()
    console.log('✓ Setup shows one direct check, with no chat or change acceptance')
  } else if (phase === 'account') {
    boxName = 'bench'
    await page.goto(server)
    await block().getByRole('button', { name: 'Change box account' }).click()
    const form = page.getByRole('region', { name: 'Use bench as a test box' })
    assert.equal(await form.getByLabel('Reset').count(), 0)
    const input = form.getByLabel('Box account')
    assert.equal(await input.inputValue(), 'sf-test')
    await input.fill('tester')
    await form.getByRole('button', { name: 'Save' }).click()
    await form.waitFor({ state: 'detached' })
    console.log('✓ A blocked first request can continue with the correct account')
  } else if (phase === 'managed-repair') {
    boxName = 'box2'
    await page.goto(server)
    const card = block()
    await card.getByText('Check the package source.', { exact: true }).waitFor()
    assert.equal(await card.getByRole('button', { name: /Accept as normal|Clean up with DevOps|Check again/ }).count(), 0)
    await card.getByRole('button', { name: 'Reset now' }).click()
    await card.getByText('Off, starts when needed', { exact: true }).waitFor({ timeout: 60000 })
    console.log('✓ A managed repair failure offers direct recovery with no chat')
  } else if (phase === 'register') {
    boxName = 'box2'
    await page.goto(server)
    const machine = page.getByRole('article', { name: 'box2', exact: true })
    await machine.getByRole('button', { name: 'Edit machine' }).click()
    const edit = page.getByRole('dialog')
    await edit.getByText(/Leave this blank to use the shared box account/).waitFor()
    await edit.getByLabel('Dev runner SSH alias (optional)').fill('private-dev')
    await edit.getByText(/For a private dev connection/).waitFor()
    await edit.getByRole('button', { name: 'Cancel' }).click()
    await machine.getByRole('button', { name: 'Configure test box' }).click()
    const form = page.getByRole('region', { name: 'Use box2 as a test box' })
    await form.getByLabel('Reset').selectOption('snapshots')
    await form.getByLabel('VM', { exact: true }).locator('option', { hasText: 'testbox1 · Off' }).waitFor({ state: 'attached' })
    await form.getByLabel('VM', { exact: true }).selectOption('testbox1')
    await form.getByLabel('Start from snapshot').locator('option[value="clean"]').waitFor({ state: 'attached' })
    assert.equal(await form.getByLabel('Start from snapshot').locator('option[value="live-state"]').count(), 0)
    await form.getByText('The VM is reset to this snapshot after every run. The snapshot itself is never changed.').waitFor()
    await controls(page)
    await page.setViewportSize(phone)
    await noOverflow()
    if (process.env.SF_SCREENSHOTS) {
      await form.screenshot({ path: process.env.SF_SCREENSHOTS + '/testbox-register-light-phone.png', animations: 'disabled' })
    }
    await page.setViewportSize(desktop)
    await form.getByLabel('Start from snapshot').selectOption('clean')
    await form.getByRole('button', { name: 'Save' }).click()
    const card = block()
    await card.getByText('Test box · Snapshots', { exact: true }).waitFor({ timeout: 60000 })
    await card.getByText('Off, starts when needed', { exact: true }).waitFor()
    await card.getByText('Fresh 3 h', { exact: true }).waitFor()
    await card.getByText('VM testbox1 · recovery clean', { exact: true }).waitFor()
    await views('snapshots-idle')
    // A box that is not used for dev shows no dev runner hints or actions.
    const article = page.getByRole('article', { name: 'box2', exact: true })
    await article.getByText('Off between runs', { exact: true }).waitFor()
    await article.getByText(/The host starts this guest automatically/).waitFor()
    assert.doesNotMatch(await article.innerText(), /Pair a dev runner|Runner setup|Runner version/)
    await page.goto(environments)
    await block().getByText('Fresh 3 h', { exact: true }).waitFor()
    const env = page.getByRole('article', { name: 'box2', exact: true })
    assert.equal(await env.getByRole('button', { name: 'Use for dev' }).count(), 0)
    assert.doesNotMatch(await env.innerText(), /Pair a dev runner|Runner setup|VM testbox1/)
    await views('snapshots-member')
    await page.getByRole('button', { name: 'Add environment' }).click()
    const formDev = page.getByRole('dialog')
    const shared = formDev.locator('option', { hasText: 'box1 · Shared test machine' })
    await formDev.getByLabel('Machine').selectOption(await shared.getAttribute('value'))
    await formDev.getByText(/The machine stays shared/).waitFor()
    await formDev.getByRole('button', { name: 'Add environment' }).click()
    const dev = page.getByRole('article', { name: 'box1', exact: true })
      .filter({ has: page.getByRole('button', { name: 'Use for dev' }) })
    await dev.getByRole('button', { name: 'Use for dev' }).waitFor()
    await dev.getByText(/Test setup prepares and checks it on this guest/).waitFor()
    await dev.getByText('Online on Tailscale', { exact: true }).waitFor()
    assert.doesNotMatch(await dev.innerText(), /Pair a dev runner|Runner setup|SSH host key/)
    await dev.getByRole('button', { name: 'Manage add-ons' }).click()
    const linux = page.getByRole('article', { name: 'Linux', exact: true })
    await linux.getByRole('button', { name: 'Add Linux' }).click()
    await formDev.getByText(/Test setup prepares and checks the runner/).waitFor()
    assert.doesNotMatch(await formDev.innerText(), /Install tools separately|did not report support|pair the runner/)
    await formDev.getByRole('button', { name: 'Add Linux' }).click()
    await linux.getByText(/Test setup prepares and checks the runner/).waitFor()
    await linux.getByRole('button', { name: 'Test setup' }).click()
    await linux.getByText('Test passed', { exact: true }).waitFor({ timeout: 60000 })
    await page.goto(environments)
    await dev.getByRole('button', { name: 'Check box1' }).waitFor()
    writeFileSync(missingSandbox, '')
    await dev.getByRole('button', { name: 'Check box1' }).click()
    await dev.getByText(/Test setup can restore Bubblewrap/).waitFor()
    await dev.getByRole('button', { name: 'Linux', exact: true }).click()
    await linux.getByText(/Test setup can restore Bubblewrap/).waitFor()
    await linux.getByRole('button', { name: 'Test setup' }).click()
    await linux.getByText('Test passed', { exact: true }).waitFor({ timeout: 60000 })
    await page.goto(environments)
    await dev.getByRole('button', { name: 'Detach' }).click()
    await page.getByRole('dialog').getByRole('button', { name: 'Detach environment' }).click()
    await dev.waitFor({ state: 'detached' })
    await page.getByRole('region', { name: 'Test box box1', exact: true }).waitFor()
    console.log('✓ A shared guest can keep optional project dev checks and stays in the pool after detaching')
    console.log('✓ The owner adopts a snapshot from the live lists; the card shows image age and power, no dev hints')
  } else if (phase === 'unknown') {
    boxName = 'box2'
    await page.goto(server)
    const card = block()
    await card.getByText('Needs a look', { exact: true }).waitFor()
    await card.getByText('The host could not confirm the last reset.', { exact: true }).waitFor()
    await card.getByText('Fresh 3 h · Power unknown', { exact: true }).waitFor()
    assert.match(await card.getByRole('button', { name: 'Reset now' }).getAttribute('class'), /\bprimary\b/)
    await card.getByRole('button', { name: 'Clean up with DevOps' }).waitFor()
    assert.equal(await card.getByRole('button', { name: 'Accept as normal' }).count(), 0)
    await views('snapshots-unknown')
    await card.getByRole('button', { name: 'Reset now' }).click()
    await card.getByText('Off, starts when needed', { exact: true }).waitFor({ timeout: 60000 })
    await card.getByText(/^Reset to its image · \d+ min ago$/).waitFor()
    await card.getByText('Fresh 3 h', { exact: true }).waitFor()
    console.log('✓ An unknown reset shows one fixed sentence with Reset now first; Reset now returns the box to Idle')
  } else {
    await page.goto(server)
    const card = block()
    await card.getByText(/^In use · DEV · Installer check · \d+ min left$/).waitFor()
    await card.getByText('1 waiting', { exact: true }).waitFor()
    await card.getByText('Invoices · local · installer check', { exact: true }).waitFor()
    await card.getByRole('button', { name: 'Release' }).waitFor()
    await views('owner-in-use')
    await page.goto(environments)
    const mine = block()
    await mine.getByText(/^Another project · \d+ min left$/).waitFor()
    assert.doesNotMatch(await mine.innerText(), /Installer check|Invoices|installer check|local/)
    assert.equal(await mine.getByRole('button').count(), 0, 'project admins see state only')
    await views('another-project')
    console.log('✓ The owner sees the holder; another project sees only that it is held and for how long')
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
