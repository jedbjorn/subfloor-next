// Run by tests/integration.py --report against a disposable loopback host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { pathToFileURL } from 'node:url'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, run, sample, count] = process.argv.slice(2)
const url = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({executablePath, args:['--disable-dev-shm-usage','--disable-gpu']})
const page = await browser.newPage({viewport:{width:1280, height:990}})
const issues = []
const shots = process.env.SF_SCREENSHOTS
const screenshot = async name => {
  if (shots) await page.screenshot({path:shots+'/'+name+'.png', fullPage:true})
}
page.on('pageerror', e => issues.push(e.message))
page.on('dialog', async d => {issues.push('Unexpected dialog');await d.dismiss()})
page.on('requestfailed', r => issues.push(r.url()))
page.on('console', m => { if (m.type()==='error') issues.push(m.text()) })
page.setDefaultTimeout(5000)
async function inspectTitle() {
  const heading = await page.locator('h1').innerText()
  assert.match(heading, /^Sprint #\d+ · \S/)
  assert.equal(await page.title(), heading + ' · Subfloor sprint report')
  assert.ok(!(await page.locator('main').innerText()).includes(run))
}
async function inspect() {
  assert.equal(await page.locator('article').count(),2)
  assert.equal(await page.locator('script,iframe,form').count(),0)
  assert.equal(await page.locator('img').count(),Number(count))
  assert.ok(await page.evaluate(() => Array.from(document.images).every(i => i.complete && i.naturalWidth===940)))
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  assert.ok(await page.evaluate(() => Array.from(document.links).every(
    a => !a.hash || document.getElementById(a.hash.slice(1)))))
}
try {
  const local = pathToFileURL(sample).href
  await page.route('**/*', route => {
    const target = route.request().url()
    if (target.startsWith(url+'/') || target===local) return route.continue()
    issues.push(target)
    return route.abort()
  })
  if (port !== 'offline') {
    await page.goto(url+'/api/runs/'+run+'/report')
    await inspectTitle()
    await inspect()
    await screenshot('sprint-report')
    await page.getByText('Live drive passed', {exact:true}).click()
    assert.ok(page.url().endsWith('#drive-2'))
    await page.locator('#drive-2').getByRole('link',{name:'Round 2',exact:true}).click()
    assert.ok(page.url().endsWith('#round-2'))
  }
  await page.context().setOffline(true)
  await page.goto(local)
  await inspectTitle()
  await inspect()
  assert.ok(await page.evaluate(() => Array.from(document.links).every(a => a.getAttribute('href').startsWith('#'))))
  await screenshot('sprint-sample')
  await page.setViewportSize({width:360,height:800})
  await inspect()
  await screenshot('sprint-sample-phone')
  await page.emulateMedia({media:'print'})
  const pdf = await page.pdf({format:'A4',path:shots ? shots+'/sprint-sample.pdf' : undefined})
  assert.ok(pdf.byteLength>15000)
  await page.emulateMedia({media:'screen'})
  await page.evaluate(() => {
    for (const p of document.querySelectorAll('h1, .overline, h2 span, p, pre, code, figcaption')) {
      p.textContent = 'é'.repeat(1000)
    }
  })
  await inspect()
  assert.deepEqual(issues,[])
  console.log('✓ Chromium opened the report online and offline, with phone, print and long-text checks')
} finally {
  await browser.close()
}
