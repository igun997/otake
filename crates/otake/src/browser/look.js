// What the agent is shown of a page: its text in reading order, with every control a person
// could use marked inline as [#n kind: name]. Each call numbers the controls again and leaves
// the number on the element, so that the next call can act on it.
(() => {
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'SVG', 'CANVAS', 'IFRAME', 'OBJECT', 'EMBED', 'HEAD', 'META', 'LINK']);
  const BLOCK = new Set(['P', 'DIV', 'SECTION', 'ARTICLE', 'HEADER', 'FOOTER', 'MAIN', 'NAV', 'ASIDE', 'FORM', 'FIELDSET', 'UL', 'OL', 'LI', 'TABLE', 'TR', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6', 'BLOCKQUOTE', 'PRE', 'HR', 'BR', 'DL', 'DT', 'DD', 'DETAILS', 'SUMMARY', 'FIGURE', 'FIGCAPTION', 'LABEL', 'ADDRESS', 'CAPTION', 'THEAD', 'TBODY', 'TFOOT', 'DIALOG']);
  const ROLES = new Set(['button', 'link', 'checkbox', 'radio', 'tab', 'menuitem', 'option', 'switch', 'combobox', 'textbox', 'searchbox']);
  const clean = (text) => (text || '').replace(/\s+/g, ' ').trim();
  const cut = (text, most) => (text.length > most ? text.slice(0, most - 1) + '…' : text);
  const quote = (text) => '"' + cut(clean(text), 80).replace(/"/g, "'") + '"';

  for (const old of document.querySelectorAll('[data-otake-ref]')) old.removeAttribute('data-otake-ref');

  const hidden = (el) => {
    if (el.hidden || el.getAttribute('aria-hidden') === 'true') return true;
    const style = getComputedStyle(el);
    return style.display === 'none' || style.visibility === 'hidden';
  };

  const nameOf = (el) => {
    const labelled = el.getAttribute('aria-labelledby');
    if (labelled) {
      const text = labelled.split(/\s+/).map((id) => clean(document.getElementById(id)?.textContent)).join(' ');
      if (clean(text)) return clean(text);
    }
    // A label may wrap its control: the control's own text (the options of a choice) is not its name.
    let label = '';
    if (el.labels && el.labels[0]) {
      const copy = el.labels[0].cloneNode(true);
      for (const inner of copy.querySelectorAll('input, select, textarea, button')) inner.remove();
      label = copy.textContent;
    }
    return clean(
      el.getAttribute('aria-label') ||
        label ||
        el.getAttribute('placeholder') ||
        el.getAttribute('title') ||
        el.getAttribute('alt') ||
        el.getAttribute('name') ||
        '',
    );
  };

  let count = 0;
  const mark = (el) => {
    count += 1;
    el.setAttribute('data-otake-ref', String(count));
    return count;
  };

  // The marker of a control, or null when the element is not one.
  const control = (el) => {
    const tag = el.tagName;
    const role = el.getAttribute('role');
    const off = el.disabled || el.getAttribute('aria-disabled') === 'true' ? ', disabled' : '';
    if (tag === 'INPUT') {
      const type = (el.getAttribute('type') || 'text').toLowerCase();
      if (type === 'hidden') return '';
      const n = mark(el);
      if (type === 'checkbox' || type === 'radio') return `[#${n} ${type}: ${cut(nameOf(el), 80)}, ${el.checked ? 'on' : 'off'}${off}]`;
      if (type === 'submit' || type === 'button' || type === 'reset' || type === 'image') return `[#${n} button: ${cut(clean(el.value) || nameOf(el) || type, 80)}${off}]`;
      if (type === 'file') return `[#${n} file chooser: ${cut(nameOf(el), 80)}${off}]`;
      const kind = type === 'password' ? 'password field' : 'field';
      // What is typed into a password field, or came from the vault, is never read back.
      const secret = type === 'password' || el.hasAttribute('data-otake-secret');
      const value = el.value === '' ? '(empty)' : secret ? '(filled)' : quote(el.value);
      return `[#${n} ${kind}: ${cut(nameOf(el), 80)} = ${value}${off}]`;
    }
    if (tag === 'TEXTAREA') {
      const n = mark(el);
      return `[#${n} field: ${cut(nameOf(el), 80)} = ${el.value === '' ? '(empty)' : quote(el.value)}${off}]`;
    }
    if (tag === 'SELECT') {
      const n = mark(el);
      const options = Array.from(el.options).slice(0, 40).map((option) => cut(clean(option.textContent), 40));
      const chosen = el.selectedOptions[0] ? quote(el.selectedOptions[0].textContent) : '(none)';
      return `[#${n} choice: ${cut(nameOf(el), 80)} = ${chosen} of: ${options.join(', ')}${off}]`;
    }
    if (tag === 'BUTTON' || (role && ROLES.has(role)) || tag === 'SUMMARY' || (tag === 'A' && el.hasAttribute('href')) || el.hasAttribute('onclick') || el.isContentEditable === true && el.parentElement && el.parentElement.isContentEditable !== true) {
      const n = mark(el);
      const kind = tag === 'A' ? 'link' : el.isContentEditable === true ? 'field' : role && role !== 'button' ? role : 'button';
      // A link around a picture is named by the picture, or by where it goes.
      const picture = el.querySelector('img[alt]');
      const target = tag === 'A' ? (el.getAttribute('href') || '').split(/[?#]/)[0].split('/').filter(Boolean).pop() : '';
      const text = cut(clean(el.textContent) || nameOf(el) || clean(picture && picture.getAttribute('alt')) || target || '', 100);
      if (role === 'checkbox' || role === 'switch' || role === 'radio') return `[#${n} ${kind}: ${text}, ${el.getAttribute('aria-checked') === 'true' ? 'on' : 'off'}${off}]`;
      return `[#${n} ${kind}: ${text}${off}]`;
    }
    return null;
  };

  const out = [];
  const push = (text) => {
    if (text) out.push(text);
  };
  const line = () => {
    if (out.length && out[out.length - 1] !== '\n') out.push('\n');
  };

  const walk = (node) => {
    if (node.nodeType === 3) {
      const text = node.nodeValue.replace(/\s+/g, ' ');
      if (text.trim()) push(text);
      return;
    }
    if (node.nodeType !== 1) return;
    const el = node;
    const tag = el.tagName.toUpperCase();
    if (SKIP.has(tag) || hidden(el)) return;
    const marker = control(el);
    if (marker !== null) {
      // A control stands as its marker: its own text is in it already.
      if (marker) push(' ' + marker + ' ');
      return;
    }
    if (tag === 'IMG') {
      const alt = clean(el.getAttribute('alt'));
      if (alt) push(`[picture: ${cut(alt, 80)}]`);
      return;
    }
    const block = BLOCK.has(tag);
    if (block) line();
    if (/^H[1-6]$/.test(tag)) push('#'.repeat(Number(tag[1])) + ' ');
    if (tag === 'LI') push('- ');
    if (tag === 'TR') {
      const cells = Array.from(el.children).filter((cell) => cell.tagName === 'TD' || cell.tagName === 'TH');
      cells.forEach((cell, index) => {
        if (index > 0) push(' | ');
        for (const child of cell.childNodes) walk(child);
      });
      line();
      return;
    }
    for (const child of el.childNodes) walk(child);
    if (el.shadowRoot) for (const child of el.shadowRoot.childNodes) walk(child);
    if (block) line();
  };
  if (document.body) walk(document.body);

  const text = out
    .join('')
    .split('\n')
    .map((part) => part.replace(/[ \t]+/g, ' ').trim())
    .filter((part) => part !== '')
    .join('\n');
  return JSON.stringify({ title: clean(document.title), text, controls: count });
})()
