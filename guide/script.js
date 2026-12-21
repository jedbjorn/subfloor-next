const $ = selector => document.querySelector(selector)
const all = selector => Array.from(document.querySelectorAll(selector))
const root = document.documentElement
const dialog = $('dialog')
const search = $('.filters input')
const statusFilter = $('.filters select')
const reference = $('#v1 input')
const groups = all('.group')
const articles = all('article')
const pages = all('.page')
let current, headings

function filter() {
  const words = search.value.toLowerCase().trim().split(/\s+/)
  let count = 0
  for (const article of articles) {
    const text = (article.parentNode.querySelector('h2').textContent + ' ' + article.textContent).toLowerCase()
    article.hidden = (statusFilter.value && article.dataset.status !== statusFilter.value) ||
      !words.every(term => text.includes(term))
    if (!article.hidden) count++
  }
  for (const group of groups) group.hidden = !group.querySelector('article:not([hidden])')
  for (const link of all('.statuses a')) {
    if (link.id === 'status-' + statusFilter.value) link.setAttribute('aria-current', 'true')
    else link.removeAttribute('aria-current')
  }
  $('#checklist output').textContent = count + ' of ' + articles.length
  $('#checklist .empty').hidden = count !== 0
}

function reset(status = '') {
  search.value = ''
  statusFilter.value = status
  filter()
}

function filterOriginal() {
  const words = reference.value.toLowerCase().trim().split(/\s+/)
  let count = 0
  for (const section of all('#v1 section')) {
    const title = section.querySelector('h2').textContent
    let subtitle
    section.hidden = true
    for (const block of section.children) {
      if (block.matches('h2')) continue
      if (block.matches('h3')) {
        subtitle = block
        subtitle.hidden = true
        continue
      }
      const lines = block.matches('table') ? block.querySelectorAll('tbody tr') : [block]
      block.hidden = true
      for (const line of lines) {
        const text = [title, subtitle?.textContent, line.textContent].join(' ').toLowerCase()
        line.hidden = !words.every(term => text.includes(term))
        if (line.hidden) continue
        count++
        block.hidden = false
        section.hidden = false
        if (subtitle) subtitle.hidden = false
      }
    }
  }
  $('#v1 output').textContent = reference.value ? count + (count === 1 ? ' match' : ' matches') : ''
  $('#v1 .empty').hidden = count !== 0
}

function updateResults() {
  const hash = '#' + current.id
  if (location.hash !== hash) history.replaceState(null, '', hash)
  if (current.id === 'v1') filterOriginal()
  else filter()
  // Use the ordinary flow position above the sticky toolbar. Its own
  // bounding box moves as the operator reads through a long result set.
  const filters = current.querySelector('.filters')
  const top = filters.previousElementSibling.getBoundingClientRect().bottom - $('header').offsetHeight
  if (top < 0 || top > innerHeight / 3) scrollBy(0, top)
  track()
}
for (const form of all('.filters')) {
  const input = form.querySelector('input')
  input.oninput = updateResults
  form.querySelector('.reset').onclick = () => {
    input.value = ''
    if (input === search) statusFilter.value = ''
    updateResults()
    input.focus()
  }
}
statusFilter.onchange = updateResults

// Reuse ordinary fragment links so each task and requirement can be bookmarked.
function track() {
  const top = $('header').offsetHeight + (current.querySelector('.filters')?.offsetHeight || 0) + 60
  const heading = headings.findLast(el => !el.hidden && el.getBoundingClientRect().top <= top) ??
    headings.find(el => !el.hidden)
  const selected = current.querySelector('.contents a[aria-current]')
  if (selected && selected.hash === '#' + heading?.id) return
  selected?.removeAttribute('aria-current')
  if (heading) {
    const link = current.querySelector('.contents a[href="#' + heading.id + '"]')
    link.setAttribute('aria-current', 'location')
    const bounds = link.getBoundingClientRect()
    if (bounds.bottom > innerHeight || bounds.top < $('header').offsetHeight) {
      link.parentElement.scrollTop = link.offsetTop - innerHeight / 3
    }
  }
}

function navigate() {
  let target = document.getElementById(location.hash.slice(1))
  current = target?.closest('.page') || (target === $('#main') && current) || $('#guide')
  if (!target?.closest('.page')) target = current
  headings = Array.from(current.querySelectorAll('section'))
  for (const page of pages) page.hidden = page !== current
  if (target.id === 'linux-checks') target.open = true
  for (const link of all('.bar nav a')) {
    if (link.hash === '#' + current.id) link.setAttribute('aria-current', 'page')
    else link.removeAttribute('aria-current')
  }
  const label = current.id === 'v1' ? 'Search original Subfloor' : 'Search requirements'
  $('#find').setAttribute('aria-label', label)
  $('#find').title = label + ' (/)'
  if (target.closest('.statuses')) {
    reset(target.id.slice(7))
    target = $('#checklist')
  } else if (target.matches('.group, article') && target.hidden) {
    reset()
  } else if (current.id === 'v1' && target.closest('[hidden]')) {
    reference.value = ''
    filterOriginal()
  }
  if (target === current) scrollTo(0, 0)
  else target.scrollIntoView()
  if (location.hash) {
    target.tabIndex = -1
    target.focus({preventScroll: true})
  }
  track()
}
window.addEventListener('hashchange', event => {
  if (event.newURL === location.href) navigate()
})
window.addEventListener('scroll', track, { passive: true })
window.addEventListener('resize', track)
for (const select of all('.jump')) {
  select.onchange = () => {
    if (location.hash === '#' + select.value) navigate()
    else if (select.value) location.hash = select.value
    select.selectedIndex = 0
  }
}
for (const link of all('a[href^="#"]')) {
  link.onclick = event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return
    if (link.hash === '#checklist') reset()
    if (link.hash === location.hash) {
      event.preventDefault()
      navigate()
    }
  }
}

function find() {
  if (current.id === 'guide') {
    // Change the fragment synchronously so a touch keyboard can open on focus.
    history.pushState(null, '', '#checklist')
    navigate()
  }
  const input = current.querySelector('input')
  input.focus()
  input.select()
}
$('#find').onclick = find
document.addEventListener('keydown', event => {
  if (event.key === '/' && !event.ctrlKey && !event.metaKey && !event.altKey && !dialog.open && !event.target.matches('input, select')) {
    event.preventDefault()
    find()
  }
})
$('#theme').onclick = () => {
  const dark = getComputedStyle(root).colorScheme === 'dark'
  root.dataset.theme = dark ? 'light' : 'dark'
}

// Each signed-in or offline reader gets the same two fixed, script-free
// examples. Share a local URL across the preview and download links.
for (const file of all('template[data-file]')) {
  const bytes = Uint8Array.from(atob(file.content.textContent), char => char.charCodeAt(0))
  const url = URL.createObjectURL(new Blob([bytes], {type:'text/html;charset=utf-8'}))
  for (const link of all('[data-example="' + file.dataset.file + '"] a')) link.href = url
}

// Observe the selected image, including when a deep link reveals a workflow.
// The standalone file already has a src on every image.
const observer = 'IntersectionObserver' in window && new IntersectionObserver(entries => {
  for (const {isIntersecting, target} of entries) {
    if (isIntersecting && !target.closest('[hidden]')) loadImage(target)
  }
}, {rootMargin:'160px 0px'})

function loadImage(image) {
  if (!image.dataset.src || image.hasAttribute('src')) return
  if (observer) observer.unobserve(image)
  const button = image.parentElement
  button.classList.remove('failed')
  button.setAttribute('aria-busy', 'true')
  button.setAttribute('aria-label', 'Enlarge ' + image.alt)
  image.onload = () => button.removeAttribute('aria-busy')
  image.onerror = () => {
    button.removeAttribute('aria-busy')
    button.classList.add('failed')
    button.setAttribute('aria-label', 'Image unavailable. Retry ' + image.alt)
    if (dialog.open && $('.viewport img').src === image.src) dialog.close()
  }
  image.src = image.dataset.src
}

for (const image of all('.shot img[data-src]')) {
  if (observer) observer.observe(image)
  else {
    image.loading = 'lazy'
    loadImage(image)
  }
}

// Print the selected view of each gallery, even from the checklist tab.
function printImages() {
  const images = all('.shot:not([hidden]) img[data-src]')
  for (const image of images) {
    image.loading = 'eager'
    loadImage(image)
  }
  return images
}
const checks = $('#linux-checks')
let checksOpen
window.addEventListener('beforeprint', () => {
  checksOpen ??= checks.open
  checks.open = true
  printImages()
})
window.addEventListener('afterprint', () => {
  if (checksOpen !== undefined) checks.open = checksOpen
  checksOpen = undefined
})
$('#print').onclick = async function () {
  this.disabled = true
  await Promise.allSettled(printImages().map(image => image.decode()))
  this.disabled = false
  window.print()
}

for (const figure of all('figure')) {
  const tabs = Array.from(figure.querySelectorAll('figcaption button'))
  const buttons = Array.from(figure.querySelectorAll('.shot'))
  tabs.forEach((tab, i) => tab.onclick = () => {
    tabs.forEach(item => item.setAttribute('aria-pressed', item === tab))
    buttons.forEach((button, j) => button.hidden = j !== i)
    loadImage(buttons[i].querySelector('img'))
  })
  for (const button of buttons) {
    button.onclick = () => {
      const image = button.querySelector('img')
      if (button.classList.contains('failed')) {
        image.removeAttribute('src')
        loadImage(image)
        return
      }
      loadImage(image)
      $('#caption').textContent = image.alt
      $('.viewport img').src = image.src
      zoom(false)
      dialog.showModal()
      $('#close').focus()
    }
  }
}
function zoom(actual) {
  $('.viewport').classList.toggle('actual', actual)
  $('#zoom').textContent = actual ? 'Fit image' : 'Actual size'
  $('.viewport').scrollTo(0, 0)
}
$('#zoom').onclick = () => zoom(!$('.viewport').classList.contains('actual'))
$('.viewport img').onclick = $('#zoom').onclick
$('#close').onclick = () => dialog.close()
dialog.onclick = event => {
  if (event.target === dialog) dialog.close()
}

root.classList.add('interactive')
filter()
navigate()
