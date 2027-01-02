// Driven by integration.py --releases: the one line on the chat page and
// Settings → Releases, in light, dark and on a phone, with screenshots when
// SF_SCREENSHOTS is set. The last view presses `press` on the line.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'
import { writeFileSync } from 'node:fs'
import { launch } from './page.mjs'
import { detailedPushes } from './pushes.mjs'
const [port, payload] = process.argv.slice(2)
const { project, name, version, line, buttons, settings, press, conversation, finishDrive } = JSON.parse(payload)
const origin = 'http://127.0.0.1:' + port
const browser = await launch()
const issues = []
const views = [['Light', 1180, 860, ''], ['Dark', 1180, 860, ''], ['Dark', 390, 844, '-phone'], ['Light', 390, 844, '-phone']]
if (finishDrive) {
  try {
    const page = await browser.newPage()
    const details = await detailedPushes(page, change => change.about === 'work' && change.chats?.includes(conversation))
    await page.goto(origin + '/?project=' + project + '&conversation=' + conversation)
    await details()
    const chat = page.getByRole('log', { name: 'Conversation' })
    const verdict = chat.getByText('Live drive of release ' + version + ': 1 point to fix.', { exact: true })
    await chat.getByText('Live drive of release ' + version, { exact: true }).waitFor()
    assert.equal(await verdict.count(), 0)
    writeFileSync(finishDrive, '')
    await verdict.waitFor()
  } finally {
    await browser.close()
  }
  process.exit(0)
}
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
    const shot = async where => {
      const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
      assert(over <= 1, `${name} ${where} ${theme}${suffix} is ${over} px too wide`)
      if (process.env.SF_SCREENSHOTS) {
        await page.screenshot({ path: `${process.env.SF_SCREENSHOTS}/release-${name}-${where}-${theme.toLowerCase()}${suffix}.png`, animations: 'disabled' })
      }
    }
    assert((await page.request.post(origin + '/api/preferences', { data: { theme } })).ok())
    await page.goto(origin + '/?project=' + project)
    await page.locator('[data-theme=' + theme + ']').first().waitFor()
    const bar = page.getByRole('group', { name: 'Release', exact: true })
    if (line) {
      await bar.getByText(line).waitFor()
      assert.deepEqual((await bar.getByRole('button').allTextContents()).map(s => s.trim()), ['Release ' + version, ...buttons])
      await shot('line')
      await bar.getByRole('button', { name: 'Release ' + version, exact: true }).click()
    } else {
      await page.goto(origin + '/?project=' + project + '&tab=settings&settings=releases')
    }
    const panel = page.getByRole('region', { name: 'Releases', exact: true })
    await panel.getByRole('button', { name: 'Log' }).first().waitFor()
    assert.equal(await page.getByText('Publishing deploys to a server', { exact: true }).count(), 0)
    await page.getByText('How it is made', { exact: true }).click()
    for (const text of settings) await page.getByText(text).first().waitFor()
    await panel.getByRole('button', { name: 'Log' }).first().click()
    await panel.locator('pre').getByText('building ').first().waitFor()
    await controls(page)
    await shot('settings')
    if (press && suffix && theme === 'Light') {
      await page.goto(origin + '/?project=' + project)
      await bar.getByRole('button', { name: press }).click()
      await bar.waitFor({ state: 'detached', timeout: 30_000 })
    }
    await page.close()
  }
  assert.deepEqual(issues, [])
} finally {
  await browser.close()
}
