// Run through integration.py --limits-policy: a chat turn held at the usage
// reserve, then the owner's reserve and file room, and a research run's size.
import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'

export async function limits(page, url, { project, held }) {
  const shot = async name => {
    const wide = await page.locator('body, main').evaluateAll(rows => rows.some(el => el.scrollWidth > el.clientWidth + 1))
    assert(!wide, name + ' scrolls sideways')
    if (process.env.SF_SCREENSHOTS)
      await page.screenshot({ path: process.env.SF_SCREENSHOTS + '/limits-' + name + '.png', animations: 'disabled' })
  }
  const theme = async value => {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.reload()
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  const over = page.getByRole('button', { name: 'Go over 90%', exact: true })
  const reserve = page.getByRole('slider', { name: 'Hold new work at' })
  const chat = url + '/?project=' + project + '&conversation=' + held
  const looks = [['Light', 'light', 1440, 1000], ['Dark', 'dark', 1440, 1000], ['Light', 'phone', 390, 844]]
  for (const [look, name, width, height] of looks) {
    await page.setViewportSize({ width, height })
    await page.goto(chat)
    await theme(look)
    await over.waitFor()
    await shot('held-' + name)
    await page.goto(url + '/?global=server')
    await reserve.waitFor()
    await controls(page)
    await page.getByRole('region', { name: 'Chat files' }).scrollIntoViewIfNeeded()
    await shot('server-' + name)
    await page.goto(url + '/?project=' + project + '&research=1')
    await page.getByLabel('Searches').waitFor()
    await controls(page)
    await shot('research-' + name)
  }
  await page.goto(url + '/?global=server')
  assert.equal(await reserve.inputValue(), '90')
  await reserve.press('ArrowLeft')
  await page.getByText(/Past 85% of a plan’s usage/).waitFor()
  await page.waitForFunction(() => !document.querySelector('#usage-reserve').disabled)
  await reserve.press('ArrowRight')
  await page.getByText(/Past 90% of a plan’s usage/).waitFor()
  const files = page.getByRole('region', { name: 'Chat files' })
  const all = files.getByLabel('All files, GB'), kept = files.getByLabel('Kept files, GB')
  assert.deepEqual([await all.inputValue(), await kept.inputValue()], ['10', '5'])
  await all.fill('20')
  const saved = page.waitForResponse(r => r.url().endsWith('/server/limits') && r.request().method() === 'POST')
  await all.press('Tab')
  assert.equal((await (await saved).json()).files_gb, 20)
  await page.goto(chat)
  await over.click()
  await over.waitFor({ state: 'detached' })
  console.log('✓ The person goes over the reserve from the chat; the owner moves the reserve in fives and sets the file room')
}
