// Run through integration.py --scheduler: a Small team with DEV 1 and DEV 2
// running and a third chat held for a seat.
import { strict as assert } from 'node:assert'

export async function scheduler(page, url, { project, held }) {
  const capture = async (locator, name) => {
    if (process.env.SF_SCREENSHOTS)
      await locator.screenshot({ path: process.env.SF_SCREENSHOTS + '/scheduler-' + name + '.png', animations: 'disabled' })
  }
  const theme = async value => {
    assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
    await page.reload()
    await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  for (const look of ['Light', 'Dark']) {
    const suffix = look.toLowerCase()
    // The held chat says why it waits.
    await page.goto(url + '/?project=' + project + '&conversation=' + held)
    await theme(look)
    await page.getByText('Waiting for a DEV seat').first().waitFor()
    await capture(page, 'held-' + suffix)

    // Check in lists both running turns, each with its seat.
    await page.getByRole('button', { name: 'Check in' }).click()
    const active = page.getByRole('region', { name: 'Active' })
    await active.locator('.mono', { hasText: 'DEV 1' }).waitFor()
    await active.locator('.mono', { hasText: 'DEV 2' }).waitFor()
    await active.getByText('Waiting for a DEV seat').waitFor()
    await capture(page.getByRole('dialog'), 'checkin-' + suffix)
    await page.keyboard.press('Escape')

    // Settings → Server: the caps in effect and the owner's turn cap.
    await page.goto(url + '/?global=server')
    const card = page.getByRole('region', { name: 'Turns at once' })
    await card.getByText('Up to 4 turns at once · 1 check · 1 background job').waitFor()
    await card.getByText('2 running · 1 waiting').waitFor()
    await card.getByText(/^Last 30 days: \d+ turns · 0 stalled · 0 died$/).waitFor()
    await capture(card, 'caps-' + suffix)
  }
  const card = page.getByRole('region', { name: 'Turns at once' })
  const cap = card.getByLabel('Turn cap')
  assert.deepEqual(await cap.locator('option').allTextContents(),
    ['Auto (4 on this computer)', '1', '2', '3', '4', '6', '8', '12', '16', '24', '32'])
  await cap.selectOption('6')
  await card.getByText('Up to 6 turns at once · 1 check · 1 background job').waitFor()
  await cap.selectOption('auto')
  await card.getByText('Up to 4 turns at once · 1 check · 1 background job').waitFor()
  console.log('✓ A held chat says it waits for a DEV seat; Check in shows DEV 1 and DEV 2; the owner sets the turn cap')
}
