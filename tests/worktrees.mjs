// Driven by integration.py --worktrees: the line in Review about what was left
// in a merged run's worktree, with its download, in both themes.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, run } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
try {
  const page = await browser.newPage({ viewport: { width: 1180, height: 860 } })
  page.setDefaultTimeout(7500)
  for (const theme of ['Dark', 'Light']) {
    assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
    await page.goto(origin + '/?project=' + project + '&review=' + run)
    const line = page.locator('.leftover')
    await line.waitFor()
    assert.match((await line.innerText()).replace(/\s+/g, ' '), /^5 files left in the worktree after the merge · Download patch · kept 30 days$/)
    const file = await page.request.get(origin + await line.getByRole('link').getAttribute('href'))
    assert(file.ok() && (await file.text()).includes('extra.bin'))
    if (process.env.SF_SCREENSHOTS) {
      await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/worktrees-' + theme.toLowerCase() + '.png' })
    }
  }
  console.log('✓ Review shows what was left in one line with its download.')
} finally {
  await browser.close()
}
