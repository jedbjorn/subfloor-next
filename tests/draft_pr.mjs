// Driven by integration.py --draft-pr: the draft PR's marks while REV works,
// the one line when it is not there, and the project switch. Light, dark and
// phone, with screenshots when SF_SCREENSHOTS is set.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, payload] = process.argv.slice(2)
const { project, run, name, text } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args: ['--disable-dev-shm-usage', '--disable-gpu'] })
const issues = []
const views = [['Light', 1180, 860, ''], ['Dark', 1180, 860, ''], ['Light', 390, 844, '-phone']]
try {
  for (const [theme, width, height, suffix] of views) {
    const page = await browser.newPage({ viewport: { width, height } })
    page.setDefaultTimeout(7500)
    page.on('pageerror', e => issues.push(e.message))
    await page.route('**/*', route => {
      if (new URL(route.request().url()).origin === origin) return route.continue()
      issues.push(route.request().url())
      return route.abort()
    })
    assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
    const at = { settings: '&tab=settings&settings=github', board: '&tab=sprints' }[name] ?? '&review=' + run
    await page.goto(origin + '/?project=' + project + at)
    await page.locator('[data-theme=' + theme + ']').first().waitFor()
    if (name === 'settings') {
      const box = page.getByRole('checkbox', { name: text })
      await box.waitFor()
      assert.equal(await box.isChecked(), true)
      if (theme === 'Dark') {
        // Off and on again: saved at once, shown after a reload.
        for (const on of [false, true]) {
          const saved = page.waitForResponse(r => r.url().endsWith('/merge-settings') && r.request().method() === 'POST')
          await box.click()
          assert.equal((await (await saved).json()).draft_prs, on)
          await page.reload()
          await box.waitFor()
          await page.waitForFunction(on => document.querySelector('.panels input[type=checkbox]')?.checked === on, on)
        }
        // A project that deploys on merge keeps sprint merges with the person.
        const deploys = page.getByRole('checkbox', { name: 'Merging deploys to production' })
        await page.getByText('Until an admin answers, sprints leave their pull requests for you to merge.').waitFor()
        await page.getByRole('group', { name: 'Merging', exact: true }).getByRole('button', { name: 'No' }).click()
        await deploys.waitFor()
        assert.equal(await deploys.isChecked(), false)
        await page.getByText('A sprint merges each approved PR once its checks pass.').waitFor()
        await deploys.click()
        await page.getByText('A sprint leaves its pull requests for you to merge.').waitFor()
        await page.reload()
        await page.getByText('A sprint leaves its pull requests for you to merge.').waitFor()
        assert.equal(await deploys.isChecked(), true)
        await deploys.click()
        await page.getByText('A sprint merges each approved PR once its checks pass.').waitFor()
      }
      await box.evaluate(e => e.scrollIntoView({ block: 'center' }))
    } else {
      const chip = page.locator('.pr-chip').filter({ hasText: new RegExp(text) }).first()
      await chip.waitFor()
      await chip.evaluate(e => e.scrollIntoView({ block: 'center' }))
    }
    const wide = await page.locator('.pr-chip, .panels').evaluateAll(rows =>
      rows.filter(el => el.getBoundingClientRect().right > innerWidth + 1).map(el => el.className))
    assert.deepEqual(wide, [], theme + suffix)
    if (process.env.SF_SCREENSHOTS) {
      await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/draft-${name}-${theme.toLowerCase()}${suffix}.png`, animations: 'disabled' })
    }
    await page.close()
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
