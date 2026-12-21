// Apply the reader's theme choice for this tab before the page paints. Shared with the docs.
try { document.documentElement.dataset.theme = sessionStorage.getItem('help-theme') || '' } catch (e) {}
