// Run only through integration.py --evidence-ui on the disposable local host.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, phase, json] = process.argv.slice(2)
const { project, name, totals, export: exportCard, spec } = JSON.parse(json)
const url = 'http://127.0.0.1:' + port
const wide = { width: 1920, height: 1080 }
const narrow = { width: 640, height: 900 }
const names = ['clip.webm', 'notes.md', 'proof.png', 'slides.html']

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})
const issues = []
const page = await browser.newPage({ viewport: wide, reducedMotion: 'reduce' })
page.setDefaultTimeout(7500)
page.on('pageerror', e => issues.push(e.message))

async function theme(value) {
  assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
  await page.locator('html[data-theme=' + value + ']').waitFor()
}
// Both sizes, light and dark, and nothing wider than the window.
async function shots(label) {
  for (const look of ['Light', 'Dark']) {
    await theme(look)
    for (const size of [wide, narrow]) {
      await page.setViewportSize(size)
      const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
      assert(over <= 0, label + ' overflows by ' + over + ' at ' + size.width)
      if (process.env.SF_SCREENSHOTS) {
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/evidence-${label}-${size.width}-${look.toLowerCase()}.png`,
          animations: 'disabled' })
      }
    }
  }
  await page.setViewportSize(wide)
}
const evidence = scope => scope.locator('details.evidence')
const card = feature => url + '/?project=' + project + '&tab=roadmap&feature=' + feature

try {
  if (phase === 'open') {
    await page.goto(card(totals))
    const view = evidence(page.getByRole('dialog', { name: 'Feature' }))
    await view.getByText('kept while the work goes on').waitFor()
    assert.equal(await view.getAttribute('open'), null, 'Folded while there is no date')
    await view.locator('summary').click()
    for (const file of names) await view.getByRole('link', { name: file, exact: true }).waitFor()
    await view.getByText('Deleted 7 days after the work is done.', { exact: false }).waitFor()
    assert.equal(await view.getByRole('button', { name: 'Move all' }).count(), 0, 'No date, no Move all')
    await shots('held')
    console.log('✓ A feature with open work shows its files folded, with no date')
  } else {
    await page.goto(url + '/?project=' + project)
    // The header counts the reminder that has a day left, and opens Check in.
    const red = page.locator('[data-count=blocked]')
    await red.waitFor()
    await page.locator('#workspace-home').click()
    const nav = page.getByRole('dialog', { name: 'Navigation' })
    const row = nav.getByRole('button').filter({ has: page.getByText(name, { exact: true }) })
    await row.locator('.badge.settings.red').waitFor()
    await row.getByRole('img', { name: 'Files will be deleted', exact: true }).waitFor()
    await shots('drawer')
    await nav.getByRole('button', { name: 'Close' }).click()

    await red.click()
    const checkIn = page.getByRole('dialog', { name: 'Check in' })
    const reminders = checkIn.getByRole('region', { name: 'Files to be deleted' })
    await reminders.getByRole('article').nth(1).waitFor()
    const text = await reminders.innerText()
    assert.match(text, /Export[\s\S]*4 files · [\d.]+ (B|KiB|MiB) · deleted on [\s\S]*Totals[\s\S]*4 files/)
    await shots('reminder')
    await reminders.getByRole('article').filter({ hasText: 'Totals' }).getByRole('button', { name: 'Open' }).click()

    // The reminder lands on the feature with its files, their date and Move all.
    const dialog = page.getByRole('dialog', { name: 'Feature' })
    const view = evidence(dialog)
    await view.getByText(/deleted on /).waitFor()
    assert.equal(await view.getAttribute('open'), '', 'Unfolded once there is a date')
    for (const file of names) {
      await view.getByRole('link', { name: file, exact: true }).waitFor()
      assert.match(await view.getByRole('link', { name: 'Download ' + file }).getAttribute('href'), /^\/api\/outputs\//)
    }
    await view.getByText('Downloading does not stop the deletion.', { exact: false }).waitFor()
    await view.getByText('Move all saves them to ~/Subfloor evidence/' + name + '/', { exact: false }).waitFor()
    await shots('due')

    // The same at the spec, folded so the spec stays readable.
    await page.goto(url + '/?project=' + project + '&tab=docs&doc=' + spec)
    const atSpec = evidence(page)
    await atSpec.getByText(/deleted on /).waitFor()
    assert.equal(await atSpec.getAttribute('open'), null)
    await atSpec.locator('summary').click()
    await atSpec.getByRole('button', { name: 'Move all', exact: true }).waitFor()
    await shots('spec')

    await page.goto(card(totals))
    await view.getByRole('button', { name: 'Move all', exact: true }).click()
    await view.getByText('Moved to ~/Subfloor evidence/' + name + '/', { exact: false }).nth(3).waitFor()
    assert.equal(await view.getByRole('button', { name: 'Move all' }).count(), 0)
    assert.equal(await view.getByText(/deleted on /).count(), 0)
    assert.equal(await view.getByRole('link').count(), 0)
    await shots('moved')

    // Its reminder is gone; the other card's stays.
    await page.goto(url + '/?project=' + project)
    await page.locator('[data-count=blocked]').click()
    await reminders.getByRole('article').filter({ hasText: 'Export' }).waitFor()
    assert.equal(await reminders.getByRole('article').count(), 1)
    await page.goto(card(exportCard))
    await evidence(dialog).getByText(/deleted on /).waitFor()
    console.log('✓ Drawer, header and Check in remind; the reminder opens the files, sizes, date and Move all')
  }
  await theme('Dark')
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
