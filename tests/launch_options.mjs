// The launch form keeps its less-used switches under More options.
export async function moreOptions(dialog) {
  const more = dialog.locator('details.more')
  if (await more.getAttribute('open') === null) await more.locator('> summary').click()
}
