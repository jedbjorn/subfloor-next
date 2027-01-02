import { controls } from './controls.mjs'
import { strict as assert } from 'node:assert'

// Keep the workspace aligned as labels, optional actions and available roles change.
export async function layout(page, shot) {
  const button = name => page.getByRole('button', { name, exact: true })
  const toolbar = page.locator('main > .page-toolbar')
  const go = async tab => {
    const nav = page.getByRole('navigation', { name: 'Workspace' })
    await button('More pages').waitFor({ state: page.viewportSize().width <= 860 ? 'visible' : 'hidden' })
    const destination = nav.getByRole('button', { name: tab, exact: true })
    if (!await destination.isVisible()) await button('More pages').click()
    await destination.click()
    await toolbar.getByRole('heading', { name: tab === 'Admin' ? 'Project admin' : tab, exact: true }).waitFor()
    // A menu choice can leave the pointer over the primary action, which lifts under it.
    // Measure the page at rest.
    await page.mouse.move(0, 0)
    await page.evaluate(() => Promise.allSettled(document.getAnimations()
      .filter(animation => animation instanceof CSSTransition).map(animation => animation.finished)))
  }
  // 1707 CSS pixels matches the 2560-pixel desktop at 150% scaling.
  const sizes = [1920, 1707, 1411, 1366, 1280, 1081, 1024, 961, 861, 768, 390, 320]
  const tabs = ['Chats', 'Sprints', 'Roadmap', 'Docs', 'Flags', 'Decisions', 'Admin', 'Settings']
  const standard = new Set(['Flags', 'Decisions', 'Admin', 'Settings'])
  const subjects = {
    Chats: 'chats', Sprints: 'sprints', Roadmap: 'features', Docs: 'documents',
    Flags: 'flags', Decisions: 'decisions', Admin: 'environments',
  }
  const center = rect => (rect.left + rect.right) / 2
  const near = (actual, expected, label) => assert(Math.abs(actual - expected) <= 1, label + ': ' + actual + ' vs ' + expected)
  const measure = () => toolbar.evaluate(async bar => {
    await document.fonts.ready
    // Let the header observe the new tab-strip size after a resize or font load.
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))
    function rect(el) {
      if (!el) return null
      const { left, top, width, right, height, bottom } = el.getBoundingClientRect()
      return width && height ? { left, top, width, right, height, bottom } : null
    }
    const overflow = [...document.querySelectorAll('body, main, .shell > header, .shell > header > .tools, .page-body, .page-toolbar, .page-heading, .page-meta, .sidebar, .composer, .pane-bar, .page-tools, .page-actions, .panel, .segments')]
      .filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName)
    const shell = document.querySelector('.shell > header')
    const nav = shell.querySelector('nav')
    const tabs = [...nav.children].map(rect).filter(Boolean)
    const strip = { left: tabs[0].left, right: tabs.at(-1).right }
    strip.width = strip.right - strip.left
    function collisions(elements) {
      const boxes = [...elements].map(el => ({ name: el.getAttribute('aria-label') || el.className || el.tagName, box: rect(el) }))
        .filter(({ box }) => box)
      return boxes.flatMap(({ name, box }, index) => boxes.slice(index + 1)
        .filter(other => Math.min(box.right, other.box.right) - Math.max(box.left, other.box.left) > 1 &&
          Math.min(box.bottom, other.box.bottom) - Math.max(box.top, other.box.top) > 1)
        .map(other => name + ' / ' + other.name))
    }
    const body = document.querySelector('main > .page-body, main > .split-view, main > .board')
    const content = rect(body.querySelector(':scope > .page-content'))
    const bodyStyle = getComputedStyle(body)
    const innerLeft = body.getBoundingClientRect().left + body.clientLeft + parseFloat(bodyStyle.paddingLeft)
    const innerWidth = body.clientWidth - parseFloat(bodyStyle.paddingLeft) - parseFloat(bodyStyle.paddingRight)
    return {
      content, innerLeft, innerWidth,
      overflow, title: rect(bar.querySelector('h1')), bar: rect(bar),
      // The project rail's own column: the page starts beside it, the header runs over it.
      edge: parseFloat(getComputedStyle(document.querySelector('.shell')).paddingLeft),
      input: rect(bar.querySelector('input')), search: rect(bar.querySelector('.search')), primary: rect(bar.querySelector('.btn.primary')),
      placeholder: bar.querySelector('input')?.placeholder,
      nav: strip, navOverflow: nav.scrollWidth > nav.clientWidth + 1,
      launcher: rect(shell.querySelector('#workspace-home')),
      status: rect(shell.querySelector('.tools [aria-label="Status"]')),
      // The count signs come and go with the work; the two controls are always there.
      headerActions: [...shell.querySelectorAll('.tools button:not(.sig), .tools a')].map(el => el.getAttribute('aria-label')),
      collisions: [
        ...collisions(shell.querySelectorAll('#workspace-home, nav, .tools > button, .tools > a, .tools .sig')),
        ...collisions(bar.querySelectorAll('h1, .search, .filters, .info, .page-actions > *')),
      ],
      jobs: rect(bar.querySelector('[aria-label="Background jobs"]')),
      rail: rect(document.querySelector('main > .split-view .rail')),
      sidebar: rect(document.querySelector('main > .split-view > aside')),
      body: rect(body),
      composer: rect(document.querySelector('.composer .box')),
    }
  })
  function aligned(m, width, label) {
    assert.deepEqual(m.overflow, [], label + ' is wider than the viewport')
    assert.deepEqual(m.collisions, [], label + ' has overlapping controls')
    assert(!m.navOverflow, label + ' truncates navigation')
    near(center(m.nav), width / 2, label + ' navigation centered in the viewport')
    assert.deepEqual(m.headerActions, ['Check in', 'Status'], label + ' right header controls')
    assert.equal(m.edge, width > 600 ? 25 : 0, label + ' project rail column')
    near(m.launcher.left, m.title.left - m.edge, label + ' left navigation launcher')
    near(m.status.right, width - (m.title.left - m.edge), label + ' Status aligned to the right gutter')
    if (m.input && width > 860) {
      near(center(m.input), center(m.nav), label + ' search centered under navigation')
      assert(m.input.width <= m.nav.width * .618 + 1, label + ' search should be narrower than navigation')
      if (width >= 1280) near(m.input.width, m.nav.width * .618, label + ' golden ratio search width')
    }
  }
  const before = page.viewportSize()
  for (const width of sizes) {
    await page.setViewportSize({ width, height: 844 })
    const phone = width <= 860
    let baseline, sidebar
    for (const tab of tabs) {
      await go(tab)
      if (tab === 'Admin') await page.getByText('Active dev', {exact:true}).waitFor()
      await controls(page)
      const m = await measure()
      const label = tab + ' at ' + width
      aligned(m, width, label)
      assert.equal(m.bar.width, width - m.edge, label)
      assert.equal(m.body.width, width - m.edge, label + ' scrolling body')
      if (standard.has(tab)) {
        assert(m.content, label + ' needs a standard content wrapper')
        near(m.content.width, Math.min(1000, m.innerWidth), label + ' content width')
        near(center(m.content), m.innerLeft + m.innerWidth / 2, label + ' content centered in the body')
      } else {
        assert.equal(m.content, null, label + ' uses full-width content')
      }
      baseline ??= m
      assert.equal(m.title.left, baseline.title.left, label + ' title alignment')
      if (tab !== 'Settings') {
        assert(m.input, label + ' needs search')
        assert.equal(m.placeholder, 'Search ' + subjects[tab] + '…', label + ' contextual placeholder')
        assert.equal(m.input.height, baseline.input.height, label + ' search height')
        if (width >= 1366 || phone) {
          assert.equal(m.input.top, baseline.input.top, label + ' search top')
          assert.equal(m.bar.height, baseline.bar.height, label + ' toolbar height')
        }
      }
      if (tab === 'Decisions') {
        assert.equal(m.primary, null, label + ' offers no manual decision entry')
      } else if (tab !== 'Settings') {
        assert(m.primary, label + ' is missing its primary action')
        if (phone) assert.equal(m.primary.right, baseline.primary.right, label + ' primary action right')
        if (width >= 1366 || phone) assert.equal(m.primary.top, baseline.primary.top, label + ' primary action top')
        assert.equal(m.primary.height, baseline.primary.height, label + ' primary action height')
      }
      if (['Chats','Docs'].includes(tab)) {
        assert(m.sidebar, label + ' needs a list')
        sidebar ??= m.sidebar.width
        assert.equal(m.sidebar.width, sidebar, label + ' sidebar width')
        if (phone) assert.equal(sidebar, width - m.edge, label + ' uses a full screen list')
      }
      if (tab === 'Chats' && !phone) {
        near(m.jobs.left, m.rail.right, label + ' Jobs aligned with Roles and Conversations divider')
        if (width >= 1366) {
          assert(m.jobs.right <= m.primary.left, label + ' Jobs precedes New chat')
          assert(m.primary.right < m.search.left, label + ' actions are next to Chats')
        }
        near(m.composer.right, width - (m.title.left - m.edge), label + ' composer right gutter')
        near(m.composer.left, m.sidebar.width + m.title.left, label + ' composer gutter')
      }
      if (width === 1366 && ['Flags','Decisions','Settings'].includes(tab)) await shot(tab.toLowerCase())
      if (width === 390 && tab === 'Docs') {
        await page.locator('aside').getByRole('button').filter({ hasText: 'Calculator spec' }).click()
        await page.locator('.read iframe[title="MD Converter"]').contentFrame().locator('body').getByText('Use the tested addition helper.').waitFor()
        await controls(page)
        await shot('phone-spec')
        assert(!await toolbar.isVisible())
        await button('Back to documents').click()
        await toolbar.waitFor()
      }
    }
  }
  await page.setViewportSize({ width: 1366, height: 850 })
  // Use the ordinary project settings so text truncation and nav centering
  // are exercised on real data, including the accessible project switcher.
  await go('Settings')
  const projectName = page.getByLabel('Project name', { exact: true })
  const originalName = await projectName.inputValue()
  const longName = 'Calculator workspace with a particularly long project name for layout verification'
  async function rename(name) {
    await projectName.fill(name)
    await button('Save changes').click()
    await button('Switch project, current project ' + name).waitFor()
  }
  try {
    await rename(longName)
    for (const width of [1707, 1280, 320]) {
      await page.setViewportSize({ width, height: 844 })
      await go('Chats')
      await button('Switch project, current project ' + longName).waitFor()
      aligned(await measure(), width, 'Long project name at ' + width)
    }
  } finally {
    await page.setViewportSize({ width: 1366, height: 850 })
    await go('Settings')
    if (await projectName.inputValue() !== originalName) await rename(originalName)
  }
  for (const [tab, text, found] of [
    ['Chats','calculator correction','.threads .item'], ['Decisions','arithmetic','.record'],
    ['Sprints','Deliver the calculator correction','.board article'], ['Flags','keyboard','.record'],
    ['Docs','Calculator spec','.sidebar .list button'], ['Roadmap','calculator UI','.board .card'],
  ]) {
    await go(tab)
    const input = toolbar.getByRole('searchbox')
    await input.fill('not-in-this-project-908703')
    if (tab === 'Decisions') await page.getByText('No matching items.', { exact: true }).waitFor()
    assert.equal(await page.locator(found).count(), 0, tab + ' unmatched query')
    await input.fill('  ' + text.toUpperCase() + '  ')
    if (tab === 'Decisions') await page.locator(found).first().waitFor()
    assert.equal(await page.locator(found).count(), 1, tab + ' matching query')
    await button('Clear search').click()
    assert.equal(await input.inputValue(), '')
    assert(await input.evaluate(el => el === document.activeElement))
  }
  await page.setViewportSize(before)
  console.log('✓ Full and centered standard pages, centered navigation and search, aligned chat controls, mobile reading and search across twelve widths')
}
