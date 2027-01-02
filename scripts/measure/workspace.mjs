#!/usr/bin/env node
// Run with generated example data in a disposable database.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { mkdtempSync, mkdirSync, openSync, readFileSync, rmSync } from 'node:fs'
import { createServer } from 'node:net'
import { join, resolve } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { chromium } from '../../web/node_modules/playwright-core/index.mjs'

const [binary, assets] = process.argv.slice(2).map(path => resolve(path))
if (!assets) throw Error('Usage: node scripts/measure/workspace.mjs DAEMON WEB-DIRECTORY')
const fixture = fileURLToPath(new URL('./workspace-fixture.sql', import.meta.url))
const root = mkdtempSync('/tmp/sfn-workspace-')
const state = join(root, 'state')
const pg = execFileSync('pg_config', ['--bindir'], { encoding: 'utf8' }).trim()
const project = '10000000-0000-0000-0000-000000000001'
const chat = '20000000-0000-0000-0000-000000000002'
const env = Object.fromEntries(Object.entries(process.env)
  .filter(([name]) => !/^(?:SF_|PG|XDG_)|^(?:DATABASE_URL|DBUS_SESSION_BUS_ADDRESS)$/.test(name)))
Object.assign(env, {
  PGHOST: root, PGUSER: 'example', PGPORT: '5432',
  SF_STATE: state, SF_WEB: assets, SF_SCRATCH_SERVER: '1',
  SF_CODEX: '/usr/bin/false', SF_CLAUDE: '/usr/bin/false', SF_OPENCODE: 'off',
  XDG_CONFIG_HOME: join(root, 'config'), XDG_CACHE_HOME: join(root, 'cache'),
  XDG_DATA_HOME: join(root, 'data'), XDG_STATE_HOME: join(root, 'xdg-state'),
})
const db = (tool, ...args) => execFileSync(join(pg, tool), args, { env, encoding: 'utf8' })
const sql = (...args) => db('psql', '-XAtq', '-v', 'ON_ERROR_STOP=1', '-d', 'postgres', ...args)
const now = () => performance.now()
const paint = page => page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))))

function observe(page) {
  const calls = []
  const pending = new Set()
  page.on('requestfinished', request => {
    if (!new URL(request.url()).pathname.startsWith('/api/')) return
    const sample = request.sizes().then(({ responseBodySize }) => {
      calls.push({ path: new URL(request.url()).pathname, bytes: responseBodySize, ms: request.timing().responseEnd })
    }).catch(() => {}).finally(() => pending.delete(sample))
    pending.add(sample)
  })
  return async (label, start, ready = now(), extra = {}) => {
    await Promise.all(pending)
    const result = {
      label, bytes: calls.reduce((sum, row) => sum + row.bytes, 0), ms: Math.round(ready - start),
      apiMs: Math.round(calls.reduce((sum, row) => sum + row.ms, 0)),
      state: calls.filter(row => row.path === '/api/state').length,
      plan: calls.filter(row => row.path.endsWith('/plan')).length,
      ...extra,
    }
    calls.length = 0
    if (label) console.log(JSON.stringify(result))
    return result
  }
}

let daemon, browser
try {
  const test = createServer()
  await new Promise(done => test.listen(0, '127.0.0.1', done))
  const { port } = test.address()
  await new Promise(done => test.close(done))
  assert.notEqual(port, 39170)
  const base = 'http://127.0.0.1:' + port
  mkdirSync(join(root, 'example'))
  db('initdb', '-D', join(root, 'pg'), '-U', 'example', '-A', 'trust', '--no-locale', '-E', 'UTF8')
  db('pg_ctl', '-D', join(root, 'pg'), '-l', join(root, 'pg.log'), '-o', "-k " + root + " -h ''", '-w', 'start')
  const log = openSync(join(root, 'daemon.log'), 'a')
  daemon = spawn(binary, [], { cwd: root, stdio: ['ignore', log, log],
    env: { ...env, SF_PORT: String(port), SF_DATABASE_URL: 'postgresql://example@localhost/postgres?host=' + encodeURIComponent(root) } })
  let headers
  for (let i = 0; i < 400 && !headers; i++) {
    if (daemon.exitCode !== null) throw Error('Fixture daemon exited')
    try {
      const token = readFileSync(join(state, 'owner/token'), 'utf8').trim()
      const response = await fetch(base + '/', { headers: { authorization: 'Bearer ' + token } })
      if (response.ok && (await response.text()).includes('/assets/')) {
        headers = { authorization: 'Bearer ' + token, 'content-type': 'application/json' }
      }
    } catch { }
    if (!headers) await sleep(50)
  }
  assert(headers, 'Fixture daemon is ready')
  sql('-v', 'project=' + project, '-v', 'chat=' + chat, '-v', 'project_path=' + join(root, 'example'), '-f', fixture)
  const flag = sql('-c', "SELECT id FROM flags WHERE title='Example flag 4'").trim()
  const link = await fetch(base + '/api/local/link', { method: 'POST', headers, body: '{"desktop":true}' })
  assert(link.ok)
  const landing = await fetch((await link.json()).url, { redirect: 'manual' })
  const [name, value] = landing.headers.get('set-cookie').split(';')[0].split('=')
  browser = await chromium.launch({ executablePath: env.CHROMIUM || '/usr/bin/chromium',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-background-networking'] })

  const open = async (tab, selector, query = '') => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } })
    await context.addCookies([{ name, value, url: base }])
    const page = await context.newPage()
    page.setDefaultTimeout(12000)
    const sample = observe(page)
    const start = now()
    await page.goto(base + '/?project=' + project + '&tab=' + tab + query)
    await page.locator(selector).first().waitFor()
    await paint(page)
    const ready = now()
    await sleep(1800) // Include the socket's cold follow-up and initial badges.
    return { context, page, sample, start, ready }
  }
  const screens = [
    ['chats', '.transcript .prompt', '&conversation=' + chat],
    ['roadmap', '[data-status=near_term] .card'],
    ['decisions', 'article[id^=decision-]'],
    ['settings', 'h1:has-text("Settings")'],
  ]
  for (const [tab, selector, query] of screens) {
    for (let attempt = 0; attempt < 3; attempt++) {
      const view = await open(tab, selector, query)
      await view.sample(tab, view.start, view.ready)
      await view.context.close()
    }
  }

  const roadmap = await open('roadmap', '[data-status=near_term] .card')
  await roadmap.sample(null, now())
  const moveStart = now()
  const card = roadmap.page.getByRole('button', { name: /Feature #\d+ · Example card 1$/ })
  const destination = roadmap.page.locator('[data-status=in_progress]')
  await card.dragTo(destination)
  await destination.getByRole('button', { name: /Feature #\d+ · Example card 1$/ }).waitFor()
  await paint(roadmap.page)
  const moved = now()
  await sleep(1500)
  await roadmap.sample('card move', moveStart, moved)
  await roadmap.context.close()

  const flags = await open('flags', 'button:has-text("Raise flag")')
  const saveFlag = async title => {
    const response = await fetch(base + '/api/projects/' + project + '/flags', {
      method: 'POST', headers, body: JSON.stringify({ id: flag, title,
        body: 'Example observation.', next_up: 'you', resolved: false }),
    })
    assert(response.ok)
    return (await response.arrayBuffer()).byteLength
  }
  await flags.sample(null, now())
  const flagStart = now()
  const saveBytes = await saveFlag('Example changed flag')
  await flags.page.getByText('Example changed flag', { exact: false }).first().waitFor()
  await paint(flags.page)
  const changed = now()
  await sleep(1500)
  await flags.sample('changed flag', flagStart, changed, { saveBytes })

  // Emulate the browser's visibility signal without background timer throttling.
  const visibility = hidden => flags.page.evaluate(hidden => {
    Object.defineProperty(document, 'hidden', { value: hidden, configurable: true })
    document.dispatchEvent(new Event('visibilitychange'))
  }, hidden)
  await visibility(true)
  const hiddenAt = now()
  for (let i = 1; i <= 20; i++) {
    await saveFlag('Example hidden flag ' + i)
    await sleep(Math.max(0, hiddenAt + i * 3000 - now()))
  }
  await flags.sample('hidden for one minute', hiddenAt)
  const returnAt = now()
  await visibility(false)
  await flags.page.getByText('Example hidden flag 20', { exact: false }).first().waitFor()
  await paint(flags.page)
  const shown = now()
  await sleep(1500)
  await flags.sample('shown again', returnAt, shown)
  await flags.context.close()
} catch (error) {
  try { console.error(readFileSync(join(root, 'daemon.log'), 'utf8').split('\n').slice(-14).join('\n')) } catch { }
  throw error
} finally {
  await browser?.close()
  if (daemon && daemon.exitCode === null) {
    const exited = new Promise(done => daemon.once('exit', done))
    daemon.kill()
    if (!await Promise.race([exited.then(() => true), sleep(3500, false, { ref: false })])) {
      daemon.kill('SIGKILL')
      await exited
    }
  }
  try { db('pg_ctl', '-D', join(root, 'pg'), '-m', 'fast', '-w', 'stop') } catch { }
  rmSync(root, { force: true, recursive: true })
}
