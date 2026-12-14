<script lang="ts">
  // What the agent of this workspace may reach beyond its files: the browser, and the sites
  // it may open there. Saved with the other settings of the workspace.
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import type { SettingsDraft } from './draft.svelte';

  let { draft }: { draft: SettingsDraft } = $props();

  // The sites as typed, one on a line. The draft holds them as a list.
  // svelte-ignore state_referenced_locally
  let sites = $state(draft.value.agent.sites.join('\n'));

  function typed(text: string): void {
    sites = text;
    draft.value.agent.sites = text
      .split(/[\n,]+/)
      .map((site) => site.trim())
      .filter((site) => site !== '');
  }

  /** The model an agent of a plugin runs with; nothing typed leaves it to the workspace's. */
  function named(id: string, model: string): void {
    const models = { ...draft.value.agent.models };
    if (model.trim() === '') delete models[id];
    else models[id] = model.trim();
    draft.value.agent.models = models;
  }
</script>

<div class="stack">
  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="agent-browser">Let the agent use a browser</label>
      <span class="setting-desc">
        It opens web pages, reads them, fills in forms and takes pictures of what it sees, to do what a request asks.
        It has its own browser, apart from yours, and starts each request signed out.
      </span>
    </div>
    <div class="setting-control">
      <span class="switch"><input id="agent-browser" type="checkbox" bind:checked={draft.value.agent.browser} /></span>
    </div>
  </div>

  {#if draft.value.agent.browser}
    <label class="field">
      <span>Sites it may open</span>
      <textarea
        class="input sites"
        rows="4"
        value={sites}
        oninput={(event) => typed(event.currentTarget.value)}
        placeholder={'app.example.com\n*.example.org'}
        autocapitalize="none"
        autocomplete="off"
        spellcheck="false"
        aria-describedby="agent-sites-hint"
      ></textarea>
    </label>
    <p id="agent-sites-hint" class="field-hint">
      One site on a line. <code>*.example.org</code> is every site below example.org. Empty: any site on the
      internet. The agent never reaches addresses of your own network unless an admin allows it for this Otake.
    </p>
    <p class="field-hint">
      Passwords for these sites belong in the vault, where the agent can use them without seeing them.
      {#if session.admin}
        <button type="button" class="link" onclick={() => ui.openSettings('sec-vault')}>Open the vault</button>
      {/if}
    </p>
  {/if}

  {#each agent.agents as guest (guest.id)}
    <label class="field">
      <span>Model for {guest.name}</span>
      <input
        class="input"
        type="text"
        value={draft.value.agent.models[guest.id] ?? ''}
        oninput={(event) => named(guest.id, event.currentTarget.value)}
        placeholder={draft.value.llm.model}
        autocapitalize="none"
        autocomplete="off"
        spellcheck="false"
        aria-describedby="agent-model-hint-{guest.id}"
      />
    </label>
    <p id="agent-model-hint-{guest.id}" class="field-hint">
      {guest.name} is an agent of the plugin {guest.plugin}. It runs with this model of the workspace's chat
      endpoint. Empty: the workspace's chat model.
    </p>
  {/each}
</div>

<style>
  .sites {
    font-family: var(--font-mono);
    font-size: 13px;
    resize: vertical;
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--link);
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }
</style>
