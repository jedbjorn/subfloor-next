// Run only through integration.py --test-files-ui on the disposable local host.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { existsSync, readFileSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, json] = process.argv.slice(2)
const { project, picked } = JSON.parse(json)
const local = 'http://127.0.0.1:' + port
const wide = { width: 1920, height: 1080 }
const narrow = { width: 640, height: 900 }
const issues = []
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined),
  args: ['--disable-dev-shm-usage', '--disable-gpu'],
})

try {
  const page = await browser.newPage({ viewport: wide, reducedMotion: 'reduce' })
  page.setDefaultTimeout(10000)
  page.on('pageerror', e => issues.push(e.message))
  await page.goto(local + '/?project=' + project + '&tab=admin&admin=' + encodeURIComponent('Test files'))
  const row = name => page.locator(`li[aria-label="${name}"]`)
  const report = page.locator('.report')
  const open = (...folders) => folders.reduce((before, folder) => before.then(() =>
    page.getByRole('button', { name: 'Open ' + folder, exact: true }).click()), Promise.resolve())

  // Every look: wide and narrow, light and dark, nothing wider than the page.
  async function views(name, ready) {
    for (const [mode, size] of [['Light', wide], ['Dark', wide], ['Light', narrow], ['Dark', narrow]]) {
      await page.setViewportSize(size)
      assert((await page.request.post(local + '/api/preferences', { data: { theme: mode } })).ok())
      await page.reload()
      await page.waitForFunction(t => document.documentElement.dataset.theme === t, mode)
      await ready()
      const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
      assert(over <= 0, name + ' is ' + over + ' px too wide at ' + size.width)
      if (process.env.SF_SCREENSHOTS) {
        await page.evaluate(() => document.fonts.ready)
        await page.screenshot({ animations: 'disabled', path: process.env.SF_SCREENSHOTS + '/test-files-' + name +
          '-' + mode.toLowerCase() + '-' + size.width + '.png' })
      }
    }
    await page.setViewportSize(wide)
  }

  // Folders start closed. The tree with sizes, the total, who and when, and a
  // folder's note.
  await row('fams').waitFor()
  await controls(page)
  assert.equal(await page.locator('li[aria-label]').count(), 2, 'only the folders at the top')
  await open('fams')
  await row('fams/Door.rfa').waitFor()
  await page.getByText('3 files · 3.0 MB').waitFor()
  await row('fams').getByText('Revit families the door tests open').waitFor()
  await row('samples').getByText(/3\.0 MB · 1 file/).waitFor()
  await views('tree', async () => {
    await open('fams')
    await row('fams/Door.rfa').waitFor()
  })
  await page.getByRole('button', { name: 'Close fams' }).click()
  assert.equal(await row('fams/Door.rfa').count(), 0)
  await open('fams')

  // A folder keeps its tree; a file goes to the top.
  await page.getByLabel('Folder to add').setInputFiles(picked + '/scans')
  await report.getByText('Added 2.').waitFor()
  await open('scans', 'scans/site')
  await row('scans/site/floor plan.pdf').waitFor()
  await page.getByLabel('Files to add').setInputFiles([picked + '/Table.rfa', picked + '/what?.txt'])
  await report.getByText('Added 1.').waitFor()
  await report.getByText('what?.txt has a character Windows does not allow.').waitFor()
  await views('added', async () => {
    await open('fams', 'scans', 'scans/site')
    await row('scans/site/floor plan.pdf').waitFor()
  })

  // A note on a file.
  await page.getByRole('button', { name: 'Note on Table.rfa' }).click()
  await page.getByRole('dialog').getByRole('textbox').fill('For the table test')
  await page.getByRole('button', { name: 'Save note' }).click()
  await row('Table.rfa').getByText('For the table test').waitFor()

  // Download is the original.
  const [download] = await Promise.all([page.waitForEvent('download'),
    page.getByRole('link', { name: 'Download fams/Door.rfa' }).click()])
  assert.equal(download.suggestedFilename(), 'Door.rfa')
  assert.equal(readFileSync(await download.path(), 'utf8'), 'door v1')

  // Replace asks first.
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'),
    page.getByRole('button', { name: 'Replace fams/Door.rfa' }).click()])
  await chooser.setFiles(picked + '/Door.rfa')
  const replacing = page.getByRole('dialog', { name: 'Replace this test file?' })
  await replacing.getByRole('button', { name: 'Replace' }).click()
  await report.getByText('Added 0, replaced 1.').waitFor()

  // Remove asks first and takes a folder whole. What was replaced is not said
  // after that next action.
  await page.getByRole('button', { name: 'Remove samples', exact: true }).click()
  const removing = page.getByRole('dialog', { name: 'Remove this folder?' })
  await removing.getByText('samples/ · 1 file · 3.0 MB').waitFor()
  await report.getByText('Added 0, replaced 1.').waitFor()
  await removing.getByRole('button', { name: 'Remove', exact: true }).click()
  await row('samples').waitFor({ state: 'detached' })
  assert.equal(await report.count(), 0, 'the report of an earlier action is gone')
  await page.getByText(/^5 files/).waitFor()
  await views('remove', async () => {
    await page.getByRole('button', { name: 'Remove scans', exact: true }).click()
    await removing.waitFor()
  })
  await removing.getByRole('button', { name: 'Cancel' }).click()
  assert.deepEqual(issues, [])
} catch (e) {
  if (process.env.SF_SCREENSHOTS) for (const [n, p] of browser.contexts().flatMap(c => c.pages()).entries())
    await p.screenshot({ path: process.env.SF_SCREENSHOTS + '/test-files-failed-' + n + '.png' })
  throw e
} finally {
  await browser.close()
}
