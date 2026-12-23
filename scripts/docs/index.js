// Subfloor Next home page: the live mark, the theme button, the install copy button, the memory scene and the sample sprint.
(function () {
  'use strict'
  var root = document.documentElement
  var system = matchMedia('(prefers-color-scheme: dark)')
  function dark() { return root.dataset.theme ? root.dataset.theme === 'dark' : system.matches }

  // The slabs arrive once per visit; after that, and with reduced motion, the mark starts at rest.
  var seen = false
  try { seen = sessionStorage.getItem('sf-arrived') === '1'; sessionStorage.setItem('sf-arrived', '1') } catch (e) {}
  var host = document.getElementById('mark')
  host.dataset.intro = seen || SubfloorMotion.reduced ? 'skipped' : 'played'
  var mark = SubfloorMotion.turntable(host, {
    idle: 'sway',
    intro: !seen,
    palette: function () { return dark() ? 'dark' : 'light' },
  })
  // for the screenshot tool
  window.__mark = mark

  var theme = document.getElementById('theme')
  function announce() {
    theme.setAttribute('aria-label', dark() ? 'Light theme' : 'Dark theme')
    theme.setAttribute('aria-pressed', String(!dark()))
    mark.repaint()
  }
  theme.hidden = false
  theme.addEventListener('click', function () {
    root.dataset.theme = dark() ? 'light' : 'dark'
    try { sessionStorage.setItem('help-theme', root.dataset.theme) } catch (e) {}
    announce()
  })
  system.addEventListener('change', announce)
  announce()

  var copy = document.getElementById('copy')
  var cmd = document.getElementById('cmd')
  copy.addEventListener('click', function () {
    function done() {
      copy.textContent = 'Copied'
      setTimeout(function () { copy.textContent = 'Copy' }, 1400)
    }
    function fallback() {
      var range = document.createRange()
      range.selectNodeContents(cmd)
      var selection = getSelection()
      selection.removeAllRanges()
      selection.addRange(range)
      try { if (document.execCommand('copy')) done() } catch (e) {}
      selection.removeAllRanges()
    }
    if (navigator.clipboard && window.isSecureContext) navigator.clipboard.writeText(cmd.textContent).then(done, fallback)
    else fallback()
  })

  /* ---- Two played pieces ----------------------------------------------------------------------
   * The page is written at rest: every part shown, as it stands at the end. With motion allowed a
   * piece plays once when it scrolls into view, and can be paused or played again. One with a cue
   * stands at its beginning until then, so nobody meets it already finished. With reduced motion
   * nothing plays: the button steps through one state at a time.
   */
  var reduced = SubfloorMotion.reduced
  var id = function (name) { return document.getElementById(name) }
  var list = function (nodes) { return [].slice.call(nodes) }

  // o.paint(i, moving) draws state i; o.hold(i) is how long it stays; o.before(i), if given, is a
  // moment that leads into state i and returns its length; o.settle() undoes that moment.
  function piece(o) {
    var at = o.last, timer = 0, playing = false, touched = false
    function label() {
      o.button.textContent = reduced ? (at === o.last ? 'Step through' : 'Next step') : playing ? 'Pause' : at === o.last ? 'Play again' : 'Play'
    }
    function show(i, moving) { at = i; o.paint(i, !!moving); label() }
    function stop() { clearTimeout(timer); playing = false; if (o.settle) o.settle(); label() }
    function advance() {
      if (at >= o.last) return stop()
      timer = setTimeout(function () {
        show(at + 1, true)
        if (at < o.last) timer = setTimeout(advance, o.hold(at))
        else stop()
      }, o.before ? o.before(at + 1) : 0)
    }
    function start(from) {
      clearTimeout(timer)
      playing = true
      show(from, false)
      timer = setTimeout(advance, o.hold(from))
    }
    function jump(i) { stop(); show(i, false) }
    o.button.hidden = false
    o.button.addEventListener('click', function () {
      if (reduced) return show(at === o.last ? 0 : at + 1, false)
      if (playing) return stop()
      start(at === o.last ? 0 : at)
    })
    label()
    if (!reduced && 'IntersectionObserver' in window) {
      // Once, the first time the piece is well on screen and nobody has touched it yet. With a cue:
      // once all of the cue is on screen and stays there a moment, so scrolling past does not count.
      var wait = 0
      if (o.cue && o.auto()) show(0)
      ;(o.cue ? o.button : o.root).addEventListener('click', function () { touched = true })
      var play = function () {
        seen.disconnect()
        if (!touched && (!o.auto || o.auto())) start(0)
      }
      var seen = new IntersectionObserver(function (entries) {
        clearTimeout(wait)
        if (!entries[entries.length - 1].isIntersecting) return
        if (o.cue) wait = setTimeout(play, 300)
        else play()
      }, o.cue ? { threshold: 0.98 } : { threshold: 1, rootMargin: '0px 0px -35% 0px' })
      seen.observe(o.cue || o.watch)
      document.addEventListener('visibilitychange', function () { if (document.hidden && playing) stop() })
    }
    return { show: jump, start: start, stop: stop, states: o.last + 1 }
  }

  /* The memory: a decision is settled in one chat, lands in the project, and is followed and then
   * traced in a teammate's chat. Each part names the states it shows in (data-at); a part that
   * swaps with another leaves the page (data-swap), one that opens and shuts folds (data-fold),
   * the rest only go out of sight, so nothing around them moves. */
  var scene = id('scene')
  var sceneParts = list(scene.querySelectorAll('[data-at]'))
  var sceneLive = list(scene.querySelectorAll('[data-live]'))
  var memory = piece({
    root: id('memory'), button: id('scene-play'), cue: id('scene-cue'), last: 5,
    paint: function (i) {
      scene.classList.remove('is-tap')
      scene.setAttribute('data-state', i)
      sceneParts.forEach(function (part) {
        var off = (' ' + part.getAttribute('data-at') + ' ').indexOf(' ' + i + ' ') < 0
        part.classList.toggle(part.hasAttribute('data-swap') ? 'is-gone' : part.hasAttribute('data-fold') ? 'is-shut' : 'is-off', off)
      })
      sceneLive.forEach(function (line) { line.classList.toggle('live', +line.getAttribute('data-live') === i) })
    },
    // asked, kept, a teammate asks, the agent follows the decision, "why?", the trail
    hold: function (i) { return [2700, 2500, 1500, 3600, 1400][i] },
    // The tap that accepts the decision.
    before: function (i) { if (i !== 1) return 0; scene.classList.add('is-tap'); return 420 },
    settle: function () { scene.classList.remove('is-tap') },
    // Stacked on a small screen its three parts are never on screen together: there it stays at rest.
    auto: function () { return !matchMedia('(max-width: 1040px)').matches },
  })

  matchMedia('(max-width: 1040px)').addEventListener('change', function (stacked) { if (stacked.matches) memory.show(5) })

  /* One sprint, on the Review screen's parts. Each state: what the sprint's status says, which
   * parts of the review exist yet, the step lit on the left. */
  var rows = list(id('run-steps').children)
  var bars = list(id('run-bar').children)
  var beats = list(document.querySelectorAll('.beat'))
  var parts = { r1: id('run-r1'), c1: id('run-c1'), v1: id('run-v1'), r2: id('run-r2'), c2: id('run-c2'), v2: id('run-v2'), end: id('run-end') }
  var took = rows.map(function (row) { return row.lastElementChild.textContent })
  var nowLine = id('run-now')
  // `say` is the app's own status for that stage of a sprint.
  var states = [
    { say: 'PLN planning', on: '', beat: 0, time: '<1s elapsed', hold: 1700 },
    { say: 'DEV working', on: '', beat: 1, time: '41s elapsed', hold: 2100 },
    { say: 'Checking · round 1', on: 'r1', beat: 2, time: '2m 45s elapsed', hold: 1300 },
    { say: 'REV reviewing · round 1', on: 'r1 c1', beat: 2, time: '3m 03s elapsed', hold: 2100 },
    { say: 'DEV repair 1', on: 'r1 c1 v1', beat: 3, time: '3m 55s elapsed', hold: 2300 },
    { say: 'Checking · round 2', on: 'r1 c1 v1 r2', beat: 3, time: '5m 07s elapsed', hold: 1500 },
    { say: 'REV reviewing · round 2', on: 'r1 c1 v1 r2 c2', beat: 3, time: '5m 26s elapsed', hold: 2000 },
    { say: 'PLN concluding', on: 'r1 c1 v1 r2 c2 v2', beat: -1, time: '6m 13s elapsed', hold: 1700 },
    { say: 'Sprint concluded', on: 'r1 c1 v1 r2 c2 v2 end', beat: -1, time: id('run-time').textContent },
  ]
  var last = states.length - 1
  var sprint = piece({
    root: id('run'), button: id('play'), watch: id('run-bar'), last: last,
    paint: function (i, hop) {
      var s = states[i], on = ' ' + s.on + ' '
      rows.forEach(function (row, n) {
        var state = n < i ? 'done' : n === i && i < last ? 'active' : 'pending'
        row.className = bars[n].className = state
        row.lastElementChild.textContent = state === 'done' ? took[n] : state === 'active' ? '' : 'Pending'
      })
      id('run-count').textContent = Math.min(i, rows.length) + ' of ' + rows.length + ' steps'
      id('run-time').textContent = s.time
      id('run-phase').textContent = ' · ' + (i < last ? rows[i].querySelector('b').textContent : rows.length + ' of ' + rows.length + ' steps')
      nowLine.classList.toggle('live', i < last)
      nowLine.querySelector('.say').textContent = s.say
      Object.keys(parts).forEach(function (key) {
        var part = parts[key], off = on.indexOf(' ' + key + ' ') < 0
        // The repair arrives the way the floor slab does: a little off, then square.
        if (key === 'r2') part.classList.toggle('sf-correct', hop && !off && part.classList.contains('is-off'))
        part.classList.toggle('is-off', off)
      })
      beats.forEach(function (beat, n) {
        if (n === s.beat) beat.setAttribute('aria-current', 'step')
        else beat.removeAttribute('aria-current')
      })
    },
    hold: function (i) { return states[i].hold },
  })
  beats.forEach(function (beat) {
    beat.addEventListener('click', function () { sprint.show(+beat.dataset.go) })
  })

  // What waits below the screen arrives when it is scrolled to: the lead's lines in turn, and
  // the eight taps before a decision is noted by itself.
  if (!reduced && 'IntersectionObserver' in window) {
    var landing = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (!entry.isIntersecting) return
        entry.target.classList.add('landed')
        landing.unobserve(entry.target)
      })
    }, { threshold: 0.6 })
    ;[id('lines'), id('learn')].forEach(function (part) {
      if (part.getBoundingClientRect().top < innerHeight) return
      part.classList.add('will-land')
      landing.observe(part)
    })
  }
  // for the screenshot tool
  window.__run = sprint
  window.__scene = memory
})()
