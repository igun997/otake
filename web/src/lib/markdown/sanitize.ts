import DOMPurify from 'dompurify';

// External links open in a new tab without giving the page a handle to the opener.
DOMPurify.addHook('afterSanitizeAttributes', (node) => {
  if (!(node instanceof HTMLAnchorElement)) return;
  if (/^https?:\/\//i.test(node.getAttribute('href') ?? '')) {
    node.setAttribute('target', '_blank');
    node.setAttribute('rel', 'noopener noreferrer');
  }
});

/** Sanitizes rendered note or media HTML. Every {@html} of note content goes through here. */
export function sanitizeHtml(html: string): string {
  return DOMPurify.sanitize(html, {
    ADD_TAGS: ['audio', 'video', 'source', 'iframe', 'input'],
    ADD_ATTR: ['controls', 'preload', 'allowfullscreen', 'loading', 'checked', 'disabled', 'type', 'width', 'title'],
    FORBID_TAGS: ['style', 'form'],
  });
}
