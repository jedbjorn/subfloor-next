// The rules at the top of Decisions, and the notice about instruction files.
// Run by integration.py --project-rules.
import { strict as assert } from 'node:assert'
import { collaborator } from './sharing.mjs'
import { settled, until } from './page.mjs'
import { pushes } from './pushes.mjs'

export async function projectRules(page, browser, url, data, shot) {
  const at = '/?project=' + data.project
  const section = (on = page) => on.getByRole('region', { name: 'Project rules' })
  const rows = (on = page) => section(on).getByRole('listitem')
  const dialog = page.getByRole('dialog')
  const decisions = async (on, host = url) => {
    await on.goto(host + at)
    await on.getByRole('button', { name: 'Decisions', exact: true }).first().click()
    await section(on).waitFor()
  }
  // The dialog closes on the answer; the list follows it.
  const count = wanted => until(async () => await rows().count() === wanted, async () => `${await rows().count()} rules, not ${wanted}`)
  const looks = async name => {
    for (const [width, height, suffix] of [[1366, 850, ''], [390, 844, '-phone']]) {
      await page.setViewportSize({ width, height })
      assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth), name + suffix + ' scrolls sideways')
      for (const value of ['Light', 'Dark']) {
        assert((await page.request.post(url + '/api/preferences', { data: { theme: value } })).ok())
        await page.waitForFunction(t => document.documentElement.dataset.theme === t, value)
        await settled(page)
        await shot(name + suffix + '-' + value.toLowerCase())
      }
    }
    await page.setViewportSize({ width: 1366, height: 850 })
  }

  const changes = await pushes(page)
  let reads = 0
  page.on('request', req => {
    if (req.method() === 'GET' && req.url().endsWith('/rules')) reads++
  })
  await decisions(page)
  await changes.hold()
  const before = reads
  changes.send({ about: 'machines', project: data.project })
  await changes.settled()
  assert.equal(reads, before)
  changes.release()
  assert.equal(await rows().count(), 2)
  assert.equal(await rows().first().locator('.body').innerText(), data.mail, 'plain text, as written')
  assert(await rows().first().locator('time').getAttribute('title'))
  await rows().nth(1).getByText('Proposed').waitFor()
  // Above the decisions.
  const [top, below] = await Promise.all([section(), page.getByText('Round half up.')].map(l => l.boundingBox()))
  assert(top.y < below.y)
  const notice = await page.getByText('Agents no longer read AGENTS.md.').boundingBox()
  assert(notice.y > top.y + top.height && notice.y < below.y + below.height, 'below the rules')
  await looks('rules')

  // ---- A proposal becomes a rule when an admin saves it, in the words they leave.
  await rows().nth(1).getByRole('button', { name: /^Review rule/ }).click()
  assert.equal(await dialog.getByLabel('Rule').inputValue(), data.cents)
  await dialog.getByLabel('Rule').fill(data.euros)
  await looks('rule-dialog')
  await dialog.getByRole('button', { name: 'Save rule' }).click()
  await dialog.waitFor({ state: 'detached' })
  await rows().nth(1).getByText(data.euros).waitFor()
  assert.equal(await section().getByText('Proposed').count(), 0)
  // It says nothing about code that is there: one look by REV is offered, never started.
  await section().getByText('Existing code has not been checked against it.').waitFor()
  await shot('rule-saved')
  await section().getByRole('button', { name: 'Have REV check it once' }).click()
  const composer = page.getByLabel('Message', { exact: true })
  assert.match(await composer.inputValue(), new RegExp('against this project rule[^]*' + data.euros))
  await shot('rule-check')
  await composer.fill('')

  await decisions(page)
  await rows().first().getByRole('button', { name: /^Remove rule/ }).click()
  await dialog.getByRole('button', { name: 'Remove rule' }).click()
  await dialog.waitFor({ state: 'detached' })
  await count(1)
  await section().getByRole('button', { name: 'Add rule' }).click()
  assert(await dialog.getByRole('button', { name: 'Save rule' }).isDisabled())
  await dialog.getByLabel('Rule').fill('Two')
  await dialog.getByRole('button', { name: 'Save rule' }).click()
  await dialog.waitFor({ state: 'detached' })
  await count(2)
  await rows().nth(1).getByRole('button', { name: /^Remove rule/ }).click()
  await dialog.getByRole('button', { name: 'Remove rule' }).click()
  await dialog.waitFor({ state: 'detached' })
  await count(1)
  await rows().first().getByRole('button', { name: /^Edit rule/ }).click()
  await dialog.getByLabel('Rule').fill(data.cents)
  await dialog.getByRole('button', { name: 'Save rule' }).click()
  await dialog.waitFor({ state: 'detached' })
  await rows().first().getByText(data.cents).waitFor()

  // ---- A member reads them and has no controls.
  const guest = await collaborator(browser, data.path, data.user)
  try {
    await guest.setViewportSize({ width: 1366, height: 850 })
    await decisions(guest, 'https://subfloor.example.ts.net')
    assert.equal(await rows(guest).count(), 1)
    assert.equal(await section(guest).getByRole('button').count(), 0)
    assert.equal(await guest.getByText('Agents no longer read').count(), 0)
  } finally { await guest.close() }
  console.log('✓ Rules stand above the decisions: an admin adds, edits, accepts and removes them, a member reads them')

  // ---- Instruction files: ADM goes through them, or the admin says it is not needed.
  await page.goto(url + at + '&draft=DEV')
  await page.getByRole('group', { name: 'Quick starts' }).waitFor()
  await page.waitForTimeout(500)
  assert.equal(await page.getByText('Agents no longer read').count(), 0, 'only ADM shows it')
  await page.goto(url + at + '&draft=ADM')
  await page.getByText('Agents no longer read AGENTS.md.').waitFor()
  // Writing hides it and moves nothing.
  const head = () => page.getByRole('heading', { name: 'What are we working on?' }).boundingBox()
  await settled(page)
  const rest = await head()
  await composer.fill('H')
  assert.deepEqual(await head(), rest)
  await composer.fill('')
  await looks('files')
  await page.getByRole('button', { name: 'Bring over what matters' }).click()
  assert.match(await composer.getAttribute('placeholder'), /instruction files/)
  await shot('files-adm')
  const sent = page.waitForRequest(r => r.method() === 'POST' && r.url().endsWith('/runs'))
  await page.getByRole('button', { name: 'Send message' }).click()
  assert.equal((await sent).postDataJSON().starter, 'read-instructions')
  for (let i = 0; i < 100; i++) {
    const left = await (await page.request.get(url + '/api/projects/' + data.project + '/instruction-files')).json()
    if (!left.files.length) break
    assert(i < 99, 'the notice stays after ADM went through them')
    await page.waitForTimeout(200)
  }
  await decisions(page)
  assert.equal(await page.getByText('Agents no longer read').count(), 0)
  console.log('✓ The notice about instruction files starts ADM on them and is gone once they were gone through')
}
