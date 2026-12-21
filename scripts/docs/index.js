const $ = selector => document.querySelector(selector)
const $$ = selector => [...document.querySelectorAll(selector)]
const menu = $('#menu')
menu.hidden = false
function toggleMenu(show) {
  menu.setAttribute('aria-expanded', String(show))
  $('#nav').classList.toggle('open', show)
}
menu.onclick = () => toggleMenu(menu.getAttribute('aria-expanded') !== 'true')
document.addEventListener('click', event => { if (!menu.contains(event.target)) toggleMenu(false) })
document.addEventListener('focusin', event => { if (!event.target.closest('header')) toggleMenu(false) })
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && menu.getAttribute('aria-expanded') === 'true') {
    toggleMenu(false)
    menu.focus()
  }
})

// All links still open their screenshots if scripts are disabled.
const views = $$('[data-view]')
const frames = $$('.frame')
function showView(index) {
  const next = frames[index]
  for (const [i, tab] of views.entries()) {
    if (i === index) tab.setAttribute('aria-current', 'true')
    else tab.removeAttribute('aria-current')
    frames[i].hidden = i !== index
  }
  const source = next.querySelector('source')
  const image = next.querySelector('img')
  if (!image.hasAttribute('src')) {
    source.srcset = source.dataset.srcset
    image.src = image.dataset.src
  }
  $('#description').textContent = next.dataset.caption
}
for (const [i, view] of views.entries()) {
  view.onclick = event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return
    event.preventDefault()
    showView(i)
  }
  view.onkeydown = event => {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End', ' '].includes(event.key)) return
    event.preventDefault()
    const delta = event.key === 'ArrowLeft' ? -1 : event.key === 'ArrowRight' ? 1 : 0
    const index = event.key === 'Home' ? 0 : event.key === 'End' ? views.length - 1 : (i + delta + views.length) % views.length
    views[index].focus()
    showView(index)
  }
  frames[i].querySelector('img').onload = event => { frames[i].href = event.target.currentSrc }
}
for (const button of $$('[data-round]')) {
  button.onclick = () => {
    for (const item of $$('[data-round]')) {
      item.setAttribute('aria-pressed', String(button === item))
      $('#round-' + item.dataset.round).hidden = button !== item
    }
  }
}

const copy = $('#copy')
const label = $('#copy span')
const initial = $('#tip').innerHTML
let reset
for (const button of $$('[data-command]')) {
  button.onclick = () => {
    for (const item of $$('[data-command]')) item.setAttribute('aria-pressed', String(button === item))
    const setup = button.dataset.command === 'setup'
    $('#suffix').textContent = setup ? 'setup' : 'trial desktop'
    if (setup) $('#tip').innerHTML = initial
    else $('#tip').textContent = 'The trial keeps its own database beside your existing install. Use trial instead of trial desktop for a browser.'
    label.textContent = 'Copy'
  }
}
copy.hidden = false
copy.onclick = async () => {
  clearTimeout(reset)
  try {
    await navigator.clipboard.writeText($('#commands').textContent)
    label.textContent = 'Copied'
  } catch {
    const selection = window.getSelection()
    selection.selectAllChildren($('#commands'))
    label.textContent = 'Selected'
  }
  reset = setTimeout(() => { label.textContent = 'Copy' }, 2500)
}
