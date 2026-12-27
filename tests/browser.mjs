import { docsUrl, serveDocs, githubMarkdown } from './help.mjs'
import { live, receipts } from './live.mjs'
import { progress } from './progress.mjs'
import { converter } from './converter.mjs'
import { retries } from './retries.mjs'
import { delivery } from './delivery.mjs'
import { roleFlow, reportUI } from './role-flow.mjs'
import { contextIntegrity } from './context-integrity.mjs'
import { sharing } from './sharing.mjs'
import { layout } from './layout.mjs'
import { starters } from './starters.mjs'
import { models } from './models.mjs'
import { planning } from './planning.mjs'
import { admin } from './admin.mjs'
import { skills } from './skills.mjs'
import { continuity } from './continuity.mjs'
// Driven by tests/integration.py --browser against a private, disposable host.
import { createRequire } from 'node:module'
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, path, verification] = process.argv.slice(2)
const url = 'http://127.0.0.1:' + port
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({executablePath, args:['--disable-dev-shm-usage','--disable-gpu']})
const issues = []
const page = await browser.newPage({viewport:{width:1366,height:850}})
page.setDefaultTimeout(7500)
page.on('pageerror', e => issues.push(e.stack || e.message))
page.on('dialog', async d => {issues.push('Unexpected dialog');await d.dismiss()})
const button = name => page.getByRole('button',{name, exact:true})
const shot = async (name, on = page) => {
  if(process.env.SF_SCREENSHOTS) await on.screenshot({path:process.env.SF_SCREENSHOTS+'/'+name+'.png'})
}
async function workspace() {
  await page.goto(url)
  await page.getByPlaceholder('/home/user/repos/my-project').fill(path)
  await page.getByPlaceholder('npm test').fill(verification)
  await shot('onboarding')
  await button('Add project').click()
  await page.getByText('What are we working on?').waitFor()
  await shot('new')
  await models(page,shot)
  await button('Decisions').click()
  assert.equal(await button('New decision').count(), 0)
  const { project_id } = await (await page.request.get(url + '/api/state')).json()
  const body = 'Keep the arithmetic helper free of third-party dependencies.'
  assert((await page.request.post(url + '/api/projects/' + project_id + '/decisions', { data: { body } })).ok())
  await page.locator('article.record').filter({ hasText: body }).getByText('Active').waitFor()
  assert.equal(await button('Supersede').count(), 0)
  await button('Chats').click()
  await button('Build').click()
  await page.getByLabel('Message',{exact:true}).fill('Correct the addition bug and publish the verification notes.')
  await button('Send message').click()
  await button('Review changes').waitFor({timeout:20000})
  // Finished work of a project without GitHub says so where its check was.
  await page.locator('.threads [data-git=off]').first().waitFor()
  await shot('chat')
  await button('Review changes').click()
  await page.getByText('Download patch').waitFor()
  assert.match(await page.locator('main').last().innerText(),/return a \+ b/)
  await shot('review')
  await button('Chat').click()
  const artifact = name => page.locator('a[data-output]').filter({hasText:name}).last()
  for (const name of ['notes.md','proof.png','clip.webm','slides.html']) {
    await artifact(name).click()
    await page.getByRole('dialog').waitFor()
    if (name==='notes.md') {
      // Markdown always opens in MD Converter.
      await page.frameLocator('dialog iframe[title="MD Converter"]').getByText('Two plus three',{exact:true}).waitFor()
      await shot('markdown')
    } else if (name==='proof.png') {
      await page.waitForFunction(()=>document.querySelector('dialog img')?.naturalWidth===1)
      await button('Zoom in').click()
    } else if (name==='clip.webm') {
      await page.locator('video').evaluate(async el => {el.muted=true;await el.play();el.currentTime=1.1})
      await page.waitForFunction(()=>document.querySelector('video')?.currentTime>=1.1)
    } else {
      const slide=page.frameLocator('dialog iframe')
      // Chromium can drop a click in a frame it has only just drawn.
      for (let tries=3;;tries--) {
        await slide.getByRole('button',{name:'Next'}).click()
        try { await slide.getByText('Slide two').waitFor({timeout:2500}); break }
        catch (error) { if (tries===1) throw error }
      }
      assert.equal(await page.title().then(s=>s.includes('Chats')),true)
    }
    await button('Close').click()
  }
  await admin(page,shot)
  await planning(page,shot)
  await skills(page,shot)
  await button('Settings').click()
  // Settings has one circled i for the manual. Exercise the guide previews offline.
  await serveDocs(page.context())
  const header = page.locator('.page-actions').filter({ has: page.locator('.help-link') })
  const helpLink = page.getByRole('link', {name:'Subfloor help', exact:true})
  assert.equal(await helpLink.getAttribute('href'), docsUrl('help/workspace.html'))
  const tip = helpLink.locator('.tip')
  assert(!await tip.isVisible())
  await helpLink.hover()
  assert.equal(await tip.innerText(), 'Subfloor help')
  await page.mouse.move(0, 0)
  assert.equal(await header.locator('a').count(), 1)
  const guideURL = docsUrl('guide/index.html')
  const guide = await browser.newPage()
  await serveDocs(guide.context())
  try {
    guide.setDefaultTimeout(7500)
    await guide.goto(guideURL)
    if (githubMarkdown) {
      await guide.locator('main h1').waitFor()
      console.log('✓ The GitHub documentation directory opens')
    } else {
      await guide.setViewportSize({width:390,height:844})
      const first = guide.locator('#guide figure').first()
      await first.scrollIntoViewIfNeeded()
      const preview = first.locator('.shot img').first()
      await guide.waitForFunction(() => document.querySelector('#guide figure .shot img')?.naturalWidth > 0)
      await preview.evaluate(image => image.decode())
      assert((await preview.evaluate(image => image.currentSrc)).startsWith(docsUrl('guide/')))
      await first.locator('figcaption button').nth(1).press('Enter')
      await guide.waitForFunction(() => document.querySelector('#guide figure')?.querySelectorAll('.shot img')[1]?.naturalWidth > 0)
      console.log('✓ Settings shows one circled i; the public guide switches screenshots on a phone')
    }
  } finally { await guide.close() }
  await button('Small team').click()
  await button('Save changes').click()
  await page.getByText('Saved',{exact:true}).waitFor()
  await button('Sprints').click()
  await button('Start sprint').click()
  await page.getByPlaceholder('What should change?').fill('Deliver the calculator correction')
  await page.getByPlaceholder('How will you know it works?').fill('Two plus three returns five.')
  await page.locator('dialog').getByRole('button',{name:'Start sprint'}).click()
  await page.locator('.board article').getByText('Sprint #2 · Deliver the calculator correction',{exact:true}).waitFor()
  const board = page.url()
  await page.goto('about:blank')
  await page.goto(board)
  await page.locator('.board article').locator('.status').and(page.getByLabel(/sprint concluded/i)).waitFor({timeout:20000})
  await shot('board')
  await page.setViewportSize({width:390,height:844})
  await button('Chats').click()
  await page.getByLabel('Filter by role').waitFor()
  await shot('phone-chats')
  // A seat can also display this assignment. Select the conversation itself.
  const sprint = page.locator('.history .thread button.item').filter({ hasText: 'Deliver the calculator correction' })
  if (!await sprint.isVisible()) await page.locator('button.seat').filter({ hasText: 'DEV 1' }).first().click()
  await sprint.click()
  await button('Review changes').first().waitFor()
  assert(await page.evaluate(()=>document.body.scrollWidth <= innerWidth))
  await shot('phone')
  await continuity(page,shot)
  await layout(page,shot)
  await live(page,browser,shot)
  await delivery(page,browser,shot)
  await roleFlow(page,browser,shot)
  await sharing(page,browser,path,shot)
  console.log('✓ Browser onboarding, live chat, review, four viewers, sprint reconnect and mobile layout')
}
try {
  if (path === '--context') await contextIntegrity(browser, page, url, JSON.parse(verification))
  else if (path === '--steering-ui') await receipts(page, url, JSON.parse(verification))
  else if (path === '--starters') await starters(page, url, JSON.parse(verification), shot)
  else if (path === '--families-ui') await (await import('./families.mjs')).families(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--report-ui') await reportUI(page, url, JSON.parse(verification), shot)
  else if (path === '--progress-ui') await progress(page, url, JSON.parse(verification), shot)
  else if (path === '--sprint-go-ui') await (await import('./sprint_go.mjs')).sprintGo(page, url, JSON.parse(verification), shot)
  else if (path === '--defaults-ui') await (await import('./defaults.mjs')).defaults(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--token-analytics') await (await import('./token_analytics.mjs')).tokenAnalytics(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--global-defaults-ui') await (await import('./global_defaults.mjs')).globalDefaults(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--launch-form-ui') await (await import('./launch_form.mjs')).launchForm(page, url, JSON.parse(verification), shot)
  else if (path === '--plan-first') await (await import('./plan_first.mjs')).planFirst(page, url, JSON.parse(verification), shot)
  else if (path === '--redline') await (await import('./redline.mjs')).redline(page, url, JSON.parse(verification), shot)
  else if (path === '--attach-ui') await (await import('./attach.mjs')).attach(page, url, JSON.parse(verification), shot)
  else if (path === '--role-starters') await (await import('./role_starters.mjs')).roleStarters(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--project-stars') await (await import('./project_stars.mjs')).projectStars(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--dismiss-issues') await (await import('./dismiss_issues.mjs')).dismissIssues(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--project-rules') await (await import('./project_rules.mjs')).projectRules(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--communication-ui') await (await import('./communication.mjs')).communication(page, url, JSON.parse(verification), shot)
  else if (path === '--questions-ui') await (await import('./questions.mjs')).questions(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--select-model') await (await import('./select_model.mjs')).selectModel(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--model-list') await (await import('./model_list.mjs')).modelList(page, url, JSON.parse(verification), shot)
  else if (path === '--ops-ui') await (await import('./ops.mjs')).operations(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--ops-reference') await (await import('./ops_reference.mjs')).reference(page, url, JSON.parse(verification), shot)
  else if (path === '--units-ui') await (await import('./units.mjs')).units(page, browser, url, JSON.parse(verification), shot)
  else if (path === '--permissions') await (await import('./permissions.mjs')).permissions(page, url, JSON.parse(verification))
  else if (path === '--team') await (await import('./team.mjs')).team(page, url, JSON.parse(verification), shot)
  else if (path === '--limits-policy') await (await import('./limits_policy.mjs')).limits(page, url, JSON.parse(verification))
  else if (path === '--scheduler') await (await import('./scheduler.mjs')).scheduler(page, url, JSON.parse(verification))
  else if (path === '--converter-ui') await converter(page, url, JSON.parse(verification), shot)
  else if (path === '--retries') await retries(page, url, verification)
  else await workspace()
  assert.deepEqual(issues,[])
} catch(error) {
  console.error((await page.locator('body').innerText()).slice(0,1300))
  console.error(issues)
  await shot('failure')
  throw error
} finally {
  await browser.close()
}
