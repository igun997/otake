// Runs before the first paint (a file of its own: the page's CSP allows no inline script).
// Pins the color scheme the user chose in Settings (the key of stores/theme.svelte.ts);
// without a choice the page follows the system. Also tells the splash whether this tab
// already played its animation.
try {
  var scheme = localStorage.getItem('otake.theme');
  if (scheme === 'light' || scheme === 'dark') {
    document.querySelector('meta[name="color-scheme"]').content = scheme;
  }
  if (sessionStorage.getItem('otake.splash')) document.documentElement.dataset.splash = 'seen';
} catch {
  // Storage is blocked: the system's scheme, animated splash.
}
