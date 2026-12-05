// Runs before the first paint (a file of its own: the page's CSP allows no inline script).
// Applies the saved theme (the key of stores/theme.svelte.ts) and tells the splash
// whether this tab already played its animation.
try {
  if (localStorage.getItem('otake.theme') === 'light') document.documentElement.dataset.theme = 'light';
  if (sessionStorage.getItem('otake.splash')) document.documentElement.dataset.splash = 'seen';
} catch {
  // Storage is blocked: dark theme, animated splash.
}
