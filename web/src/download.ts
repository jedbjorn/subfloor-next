// Keep the anchor in the document during the click so the Linux webview
// can recognize the export without allowing navigation to Blob URLs.
export function downloadText(name: string, text: string, type: 'text/csv' | 'text/markdown') {
  const link = document.createElement('a')
  link.hidden = true
  link.download = name
  link.href = URL.createObjectURL(new Blob([text], { type: type + ';charset=utf-8' }))
  document.body.append(link)
  link.click()
  link.remove()
  setTimeout(() => URL.revokeObjectURL(link.href), 5000)
}
