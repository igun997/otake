function wait(ms: number): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  setTimeout(resolve, ms);
  return promise;
}

/** Milliseconds until every animation running in `root` has ended. */
function timeLeft(root: HTMLElement): number {
  const left = root.getAnimations({ subtree: true }).map((animation) => {
    const end = Number(animation.effect?.getComputedTiming().endTime ?? 0);
    return end - Number(animation.currentTime ?? 0);
  });
  return Math.max(0, ...left);
}

/**
 * Fades out and removes the splash of index.html once the app has something to show.
 * Lets the draw-in finish when it is playing; with reduced motion, or on a reload in the
 * same tab, nothing is playing and the splash leaves at once. Timers, not animation
 * events: a tab in the background gets no frames, and its events come late or never.
 */
export async function dismissSplash(): Promise<void> {
  const splash = document.getElementById('splash');
  if (!splash || splash.classList.contains('leaving')) return;
  await wait(timeLeft(splash));
  try {
    sessionStorage.setItem('otake.splash', '1');
  } catch {
    // The animation plays again on the next load.
  }
  splash.classList.add('leaving');
  await wait(parseFloat(getComputedStyle(splash).transitionDuration) * 1000);
  splash.remove();
}
