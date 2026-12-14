<script lang="ts">
  // The agent's composer. A card: the text on top, growing with what is typed; under it the
  // folder the agent looks at and the send button. `pill` is the one-row kind of the dock.
  // While the agent works a rainbow circles its edge.
  import { ArrowUp, Bot, ChevronDown, FolderClosed, Paperclip, X } from '@lucide/svelte';
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { basename } from '../util';
  import BusyRing from './BusyRing.svelte';

  let {
    id,
    pill = false,
    large = false,
    autofocus = false,
    onsent,
  }: {
    /** The id of the text field: the dock and the sheet can be on screen together. */
    id: string;
    pill?: boolean;
    /** Roomier, for the middle of an empty page. */
    large?: boolean;
    autofocus?: boolean;
    /** A request was taken by the server; `byKey` when the Enter key sent it. */
    onsent?: (byKey: boolean) => void;
  } = $props();

  let field = $state<HTMLTextAreaElement>();
  let form = $state<HTMLFormElement>();

  const folders = $derived(workspace.entries.filter((entry) => entry.kind === 'folder' && !entry.path.includes('/')));

  // Ctrl+J, or "Ask about this folder", puts the cursor here. Under an open sheet the dock
  // cannot take it, so the sheet's composer does.
  let asked = agent.focusSeq;
  $effect(() => {
    if (agent.focusSeq === asked) return;
    asked = agent.focusSeq;
    field?.focus();
  });

  /** The send in hand was made with the Enter key. */
  let keyed = false;

  const hint = $derived(
    !agent.ready
      ? 'No chat model is set up'
      : agent.guest
        ? `Tell ${agent.guest.name} what to make`
        : agent.scope === ''
          ? 'Ask, or tell Otake what to do'
          : `Ask about ${basename(agent.scope)}`,
  );

  const idle = $derived(agent.busy || !agent.ready || agent.draft.trim() === '' || agent.sending);

  function picked(event: Event & { currentTarget: HTMLInputElement }): void {
    const input = event.currentTarget;
    const files = [...(input.files ?? [])];
    // Cleared, so that picking the same file again is a pick.
    input.value = '';
    if (files.length > 0) void agent.attach(files);
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const byKey = keyed;
    keyed = false;
    if (idle) return;
    if (await agent.run()) onsent?.(byKey);
  }

  // Enter sends, Shift+Enter breaks the line. An Enter that confirms a word of an input method
  // (Japanese, Chinese, Korean) is not a send; Safari reports that one only by key code 229.
  function onKey(event: KeyboardEvent): void {
    if (event.key !== 'Enter' || event.shiftKey) return;
    event.preventDefault();
    if (event.isComposing || event.keyCode === 229) return;
    keyed = true;
    form?.requestSubmit();
  }
</script>

{#if session.canWrite}
  <form class="composer" class:pill class:large bind:this={form} onsubmit={submit}>
    <BusyRing on={agent.busy} />
    <div class="box">
      <!-- The dock has no room for the list of folders: it names the one in use, and lets go of it. -->
      {#if pill && agent.scope !== ''}
        <span class="scope in-use">
          <FolderClosed size={14} aria-hidden="true" />
          <span class="name">{basename(agent.scope)}</span>
          <button type="button" class="drop" aria-label="Ask about the whole workspace" title="Ask about the whole workspace" onclick={() => (agent.scope = '')}>
            <X size={12} aria-hidden="true" />
          </button>
        </span>
      {/if}
      <label class="sr-only" for={id}>Message to the agent</label>
      <!-- svelte-ignore a11y_autofocus -->
      <textarea
        {id}
        bind:this={field}
        bind:value={agent.draft}
        rows="1"
        placeholder={hint}
        disabled={!agent.ready}
        maxlength="2000"
        autocomplete="off"
        autocapitalize="sentences"
        enterkeyhint="send"
        {autofocus}
        onkeydown={onKey}
      ></textarea>
      {#if agent.attached.length > 0}
        <ul class="files" aria-label="Attached files">
          {#each agent.attached as file (file.key)}
            <li class="file" class:sending={file.path === ''}>
              <span class="name">{file.name}</span>
              {#if file.path === ''}<span class="spinner" role="status" aria-label="Sending {file.name}"></span>{/if}
              <button type="button" class="drop" aria-label="Remove {file.name}" onclick={() => agent.detach(file.key)}>
                <X size={12} aria-hidden="true" />
              </button>
            </li>
          {/each}
        </ul>
      {/if}
      <div class="tools">
        <label class="attach" title="Attach files: documents, pictures, recordings">
          <Paperclip size={16} aria-hidden="true" />
          <span class="sr-only">Attach files</span>
          <input class="sr-only" type="file" multiple disabled={!agent.ready} onchange={picked} />
        </label>
        {#if !pill && agent.agents.length > 0}
          <label class="scope" title="Which agent this goes to">
            <Bot size={14} aria-hidden="true" />
            <span class="sr-only">Which agent this goes to</span>
            <select bind:value={agent.who}>
              <option value="">Otake</option>
              {#each agent.agents as guest (guest.id)}
                <option value={guest.id}>{guest.name}</option>
              {/each}
            </select>
            <ChevronDown size={12} aria-hidden="true" />
          </label>
        {/if}
        <!-- An agent of a plugin works with what its plugin was handed, not with one folder. -->
        {#if !pill && !agent.guest}
          <label class="scope" title="What the agent looks at">
            <FolderClosed size={14} aria-hidden="true" />
            <span class="sr-only">What the agent looks at</span>
            <select bind:value={agent.scope}>
              <option value="">Whole workspace</option>
              {#each folders as folder (folder.path)}
                <option value={folder.path}>{folder.name}</option>
              {/each}
              {#if agent.scope !== '' && !folders.some((folder) => folder.path === agent.scope)}
                <option value={agent.scope}>{agent.scope}</option>
              {/if}
            </select>
            <ChevronDown size={12} aria-hidden="true" />
          </label>
        {/if}
        {#if !pill}
          <span class="note" role="status">{agent.busy ? 'Working…' : ''}</span>
        {/if}
        <button type="submit" class="send" aria-label={agent.busy ? 'The agent is working' : 'Send'} disabled={idle}>
          {#if agent.busy}
            <span class="spinner" aria-hidden="true"></span>
          {:else}
            <ArrowUp size={18} strokeWidth={2.5} aria-hidden="true" />
          {/if}
        </button>
      </div>
    </div>
  </form>
{/if}

<style>
  .composer {
    --ring-r: 22px;
    position: relative;
    isolation: isolate;
    width: 100%;
    border-radius: var(--ring-r);
  }

  .box {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 12px 10px 10px 16px;
    border: 1px solid var(--border);
    border-radius: inherit;
    background: var(--bg);
    box-shadow: var(--shadow-card);
    transition:
      border-color var(--transition),
      box-shadow var(--transition);
  }

  /* The card shows where the cursor is: the field has no ring of its own. */
  .composer:focus-within .box {
    border-color: var(--text-muted);
  }

  .large .box {
    padding: 16px 12px 12px 20px;
  }

  /* 16px: a phone does not zoom into the field. It grows with the text, up to eight lines;
     where a browser cannot do that it stays one line and scrolls. */
  textarea {
    field-sizing: content;
    width: 100%;
    height: auto;
    min-block-size: 1lh;
    max-block-size: 8lh;
    margin: 0;
    padding: 2px 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: 16px;
    line-height: 1.5;
    resize: none;
  }

  .large textarea {
    min-block-size: 2lh;
  }

  textarea:focus-visible {
    outline: none;
  }

  textarea::placeholder {
    color: var(--text-faint);
  }

  .tools {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  /* The folder the agent looks at: a select drawn as a chip. */
  .scope {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    min-width: 0;
    height: 32px;
    padding: 0 10px;
    border-radius: 999px;
    background: var(--bg-sunken);
    color: var(--text-muted);
    font-size: 13px;
    font-weight: 500;
    transition: background-color var(--transition);
  }

  label.scope:hover {
    background: var(--bg-hover);
  }

  .scope:has(select:focus-visible) {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }

  .scope select {
    field-sizing: content;
    appearance: none;
    min-width: 0;
    max-inline-size: 22ch;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-overflow: ellipsis;
    cursor: pointer;
  }

  .scope select:focus-visible {
    outline: none;
  }

  .in-use {
    align-self: center;
    max-width: 40%;
    padding-inline-end: 4px;
  }

  .in-use .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .drop {
    display: inline-grid;
    place-items: center;
    flex: none;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: none;
    color: inherit;
    transition: background-color var(--transition);
  }

  .drop:hover {
    background: var(--bg-active);
    color: var(--text);
  }

  /* The file input is the real control, hidden the way a screen reader still finds it; the label is its face. */
  .attach {
    position: relative;
    display: inline-grid;
    place-items: center;
    flex: none;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    color: var(--text-muted);
    cursor: pointer;
    transition: background-color var(--transition);
  }

  .attach:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .attach:has(input:focus-visible) {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }

  .files {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .file {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    padding: 0 4px 0 10px;
    border-radius: 999px;
    background: var(--bg-sunken);
    color: var(--text-muted);
    font-size: 13px;
  }

  .file .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .file .spinner {
    flex: none;
    width: 12px;
    height: 12px;
  }

  .note {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    color: var(--text-muted);
  }

  .send {
    display: inline-grid;
    place-items: center;
    flex: none;
    width: 36px;
    height: 36px;
    margin-inline-start: auto;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: var(--accent);
    color: var(--accent-contrast);
    transition:
      background-color var(--transition),
      color var(--transition),
      scale 150ms ease-out;
  }

  .send:hover:not(:disabled) {
    background: var(--accent-strong);
  }

  .send:active:not(:disabled) {
    scale: 0.94;
  }

  .send:disabled {
    background: var(--bg-active);
    color: var(--text-faint);
  }

  .send .spinner {
    width: 14px;
    height: 14px;
  }

  /* The dock's kind: one row, the text beside the button. */
  .pill {
    --ring-r: 27px;
  }

  .pill .box {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 8px;
    padding: 8px 8px 8px 18px;
  }

  .pill .box:has(.in-use) {
    padding-inline-start: 8px;
  }

  .pill .files {
    order: -1;
    flex: 1 1 100%;
  }

  .pill textarea {
    flex: 1 1 0;
    padding: 6px 0;
    max-block-size: 5lh;
  }

  @media (pointer: coarse) {
    .send {
      width: 44px;
      height: 44px;
    }

    .scope {
      height: 40px;
    }

    .attach {
      width: 44px;
      height: 44px;
    }

    .in-use {
      height: 44px;
    }

    .drop {
      width: 32px;
      height: 32px;
    }

    .pill textarea {
      padding: 10px 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .send:active:not(:disabled) {
      scale: 1;
    }
  }
</style>
