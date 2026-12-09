function wait(ms: number): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  setTimeout(resolve, ms);
  return promise;
}

/**
 * Fades out and removes the splash of index.html as soon as the app has something to show.
 * A timer, not a transition event: a tab in the background gets no frames, and its events
 * come late or never.
 */
export async function dismissSplash(): Promise<void> {
  const splash = document.getElementById('splash');
  if (!splash || splash.classList.contains('leaving')) return;
  splash.classList.add('leaving');
  await wait(parseFloat(getComputedStyle(splash).transitionDuration) * 1000);
  splash.remove();
}
