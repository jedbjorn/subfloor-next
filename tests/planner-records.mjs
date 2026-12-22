// Run with python3 -B tests/integration.py --planner-records --planner-browser
import { strict as assert } from 'node:assert'
import { createRequire } from 'node:module'
import { existsSync } from 'node:fs'

const { chromium } = createRequire(new URL('../web/package.json', import.meta.url))('playwright-core')
const [port, project, feature, spec] = process.argv.slice(2)
const url = 'http://127.0.0.1:' + port + '/?project=' + project
const executablePath = process.env.CHROMIUM || (existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined)
const browser = await chromium.launch({ executablePath, args:['--disable-dev-shm-usage','--disable-gpu'] })
try {
  const page = await browser.newPage({ viewport: { width: 1366, height: 850 } })
  page.setDefaultTimeout(7500)
  const issues = []
  page.on('pageerror', e => issues.push(e.message))
  const button = name => page.getByRole('button', { name, exact:true })
  const field = name => page.getByLabel(name, { exact:true })
  // A document reads in MD Converter; Quick preview gives its plain text.
  const read = page.locator('.read iframe[title="MD Converter"]').contentFrame().locator('body')
  const plain = page.locator('.read')
  const shot = async name => {
    if (process.env.SF_SCREENSHOTS) await page.screenshot({path:process.env.SF_SCREENSHOTS + '/' + name + '.png'})
  }
  await page.goto(url + '&tab=roadmap&feature=' + feature)
  const dialog = page.getByRole('dialog')
  await dialog.getByText('Docs · 2').waitFor()
  await dialog.getByText('Frozen specs · 1').click()
  await dialog.getByRole('button', {name:/Addition behavior/}).click()
  await read.getByText(/Return the sum/).waitFor()
  assert.equal(new URL(page.url()).searchParams.get('doc'), spec)
  assert.equal(await button('Edit').count(), 0)
  await shot('frozen-spec')
  await field('Document filter').selectOption('spec')
  const library = page.getByRole('complementary', {name:'Documents'})
  await library.getByText('Addition draft').waitFor()
  assert.equal(await library.getByText(/Addition behavior/).count(), 0)
  await field('Document filter').selectOption('frozen')
  await library.getByText(/Addition behavior/).click()
  await page.setViewportSize({width:320,height:680})
  await page.reload()
  await button('New draft').waitFor()
  await button('Quick preview').click()
  const original = await plain.innerText()
  assert.match(original, /Return the sum/)
  assert.equal(await page.locator('main, .history').evaluateAll(nodes =>
    nodes.every(n => n.scrollWidth <= n.clientWidth + 1)), true)
  await shot('phone-frozen-spec')
  await button('New draft').click()
  assert.equal(await field('Markdown').inputValue(), original)
  assert.equal(await field('Linked feature').inputValue(), feature)
  assert.equal(await button('Spec').getAttribute('aria-pressed'), 'true')
  await field('Document title').fill('Next addition spec')
  await field('Markdown').fill('New acceptance')
  await button('Save document').click()
  await read.getByText('New acceptance').waitFor()
  await button('Edit').waitFor()
  assert.notEqual(new URL(page.url()).searchParams.get('doc'), spec)
  await page.goBack()
  await button('New draft').waitFor()
  await button('Quick preview').click()
  assert.equal(await plain.innerText(), original)
  assert.deepEqual(issues, [])
  console.log('✓ Frozen spec on roadmap and in Docs, phone deep link, editable successor and original preserved')
} finally {
  await browser.close()
}
