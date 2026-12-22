// Run through integration.py --local-access: a link in a real browser, and
// what an agent's dev server on another port can take from that browser.
import { createServer } from 'node:http'
import { createRequire } from 'node:module'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, link, project] = process.argv.slice(2)
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const context = await browser.newContext({ viewport: { width: 1280, height: 800 } })
const page = await context.newPage()
page.setDefaultTimeout(10000)
const shot = async name => {
  if (process.env.SF_SCREENSHOTS) await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/local-access-' + name + '.png' })
}
const seen = []
const dev = createServer((req, res) => {
  seen.push(req.headers.cookie || '')
  res.setHeader('content-type', 'text/html')
  res.end('<title>dev server</title>')
}).listen(0)
await new Promise(done => dev.once('listening', done))
try {
  for (const colorScheme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme })
    assert.equal((await page.goto('http://127.0.0.1:' + port)).status(), 403)
    await page.getByRole('heading', { name: 'Open Subfloor with its link' }).waitFor()
    await shot(colorScheme)
  }
  await page.setViewportSize({ width: 390, height: 844 })
  await shot('phone')
  await page.setViewportSize({ width: 1280, height: 800 })

  const socket = page.waitForEvent('websocket')
  await page.goto(link)
  const home = new URL(link).origin
  assert.equal(new URL(page.url()).origin, home)
  assert.ok(!page.url().includes('code='))
  await page.getByRole('button', { name: 'Decisions', exact: true }).waitFor()
  assert.ok((await socket).url().startsWith(home.replace('http', 'ws') + '/api/events'))
  assert.equal(await page.evaluate(() => document.cookie), '')
  await page.reload()
  await page.getByRole('button', { name: 'Decisions', exact: true }).waitFor()
  await shot('signed-in')

  // Every address an agent can name reaches its page without the cookie.
  const other = dev.address().port
  for (const host of ['127.0.0.1', 'localhost', 'subfloor.localhost', 'x.localhost']) {
    await page.goto(`http://${host}:${other}/`)
  }
  assert.ok(seen.length >= 4 && seen.every(cookie => !cookie.includes('subfloor=')), seen.join('|'))
  // Its page cannot act on the server through the signed-in browser either.
  const status = await page.evaluate(async url => {
    try { return (await fetch(url, { method: 'POST', credentials: 'include', body: '{"mode":"full"}' })).status } catch { return 'blocked' }
  }, home + '/api/server/commands')
  assert.ok(status === 'blocked' || status === 403, String(status))
  await page.goto(home + '/?project=' + project)
  await page.getByRole('button', { name: 'Decisions', exact: true }).waitFor()
  assert.equal(await page.evaluate(async () => (await (await fetch('/api/state')).json()).commands_default), 'approve')
  await page.goto(link)
  assert.ok(page.url().startsWith(home + '/') && !page.url().includes('code='), page.url())
} finally {
  dev.close()
  await browser.close()
}
console.log('✓ In Chromium the link signs in, live events connect, and a dev server on another port gets neither the cookie nor a way in')
