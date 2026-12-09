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

// The address bar and the system bars take theme-color. A media query would follow the system
// only, not a scheme the user pinned, so this follows the color-scheme meta itself. The two
// colours are --bg-page in styles/theme.css.
(function () {
  var schemeMeta = document.querySelector('meta[name="color-scheme"]');
  var barMeta = document.querySelector('meta[name="theme-color"]');
  var systemDark = window.matchMedia('(prefers-color-scheme: dark)');
  function paintBar() {
    var dark = schemeMeta.content === 'dark' || (schemeMeta.content !== 'light' && systemDark.matches);
    barMeta.content = dark ? '#0a100f' : '#f4f8f7';
  }
  // The app rewrites the meta when the user toggles the scheme; the system may change at any time.
  new MutationObserver(paintBar).observe(schemeMeta, { attributes: true, attributeFilter: ['content'] });
  systemDark.addEventListener('change', paintBar);
  paintBar();
})();
