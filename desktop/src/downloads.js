// Runs in a private WebKit script world in the top frame only. Page scripts
// cannot call the native handler or change our event or URL implementations.
(() => {
  let gesture
  addEventListener('click', event => {
    if (event.isTrusted) {
      const button = event.target.closest('button[data-blob-download]')
      gesture = button ? { event, type: button.dataset.blobDownload } : null
    }
    const link = event.target.closest('a[download]')
    if (!link) return
    event.preventDefault()
    // The CSV and Markdown buttons click a temporary anchor synchronously
    // inside the trusted button click. Permit one export during that event.
    if (!event.isTrusted && !(gesture?.event.eventPhase &&
        link.protocol === 'blob:' && link.download.endsWith('.' + gesture.type))) return
    gesture = null
    window.webkit.messageHandlers.subfloorDownload.postMessage(
      JSON.stringify([location.href, link.href, link.download]))
  }, true)

  let notice
  window.saveStatus = saved => {
    notice?.remove()
    const message = notice = document.createElement('div')
    message.setAttribute('role', 'status')
    message.style.cssText = 'position:fixed;bottom:22px;right:22px;z-index:1000;pointer-events:none;' +
      'padding:10px 16px;border:1px solid var(--edge,#393941);border-radius:8px;' +
      'background:var(--raised,#212127);box-shadow:var(--shadow,0 2px 6px #0003);' +
      'color:var(--ink,#ebebf0);font:500 14px/1.5 Inter,system-ui,sans-serif'
    const dialogs = document.querySelectorAll('dialog[open]')
    const dialog = dialogs[dialogs.length - 1]
    if (dialog) message.style.position = 'absolute'
    const parent = dialog || document.body
    parent.append(message)
    message.textContent = saved ? 'Saved in Downloads / Subfloor' :
      'Could not save this file. Check the file type and Downloads folder permissions.'
    setTimeout(() => message.remove(), 5000)
  }
})()
