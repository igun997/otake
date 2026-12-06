<script lang="ts">
  import { requirements } from '../stores/requirements.svelte';
  import RequirementCard from './RequirementCard.svelte';
  import type { SettingsDraft } from './draft.svelte';

  let { draft }: { draft: SettingsDraft } = $props();

  type Choice = 'managed' | 'external' | 'builtin';

  const choice = $derived<Choice>(
    draft.value.adapter.kind === 'builtin' ? 'builtin' : draft.value.adapter.uteke.mode,
  );
  const uteke = $derived(requirements.get('uteke'));

  function choose(next: Choice): void {
    if (next === 'builtin') {
      draft.value.adapter.kind = 'builtin';
    } else {
      draft.value.adapter.kind = 'uteke';
      draft.value.adapter.uteke.mode = next;
    }
  }
</script>

<div class="stack">
  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="engine-kind">Engine</label>
      <span class="setting-desc">
        Search by meaning and similar notes need an engine. Keyword search works without one.
      </span>
    </div>
    <div class="setting-control">
      <select
        id="engine-kind"
        class="select"
        value={choice}
        onchange={(e) => choose(e.currentTarget.value as Choice)}
      >
        <option value="managed">uteke (managed)</option>
        <option value="external">uteke (external server)</option>
        <option value="builtin">Built-in keyword search</option>
      </select>
    </div>
  </div>

  {#if choice === 'managed'}
    {#if uteke}
      <RequirementCard req={uteke} />
    {:else}
      <p class="field-hint"><span class="spinner"></span> Checking uteke…</p>
    {/if}

    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="engine-binary">uteke-serve path</label>
        <span class="setting-desc">Empty: find it automatically.</span>
      </div>
      <div class="setting-control">
        <input
          id="engine-binary"
          class="input"
          bind:value={draft.value.adapter.uteke.binary}
          placeholder="Find it automatically"
        />
      </div>
    </div>
  {:else if choice === 'external'}
    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="engine-url">Server URL</label>
      </div>
      <div class="setting-control">
        <input
          id="engine-url"
          class="input"
          type="url"
          bind:value={draft.value.adapter.uteke.url}
          placeholder="http://127.0.0.1:8767"
        />
      </div>
    </div>

    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="engine-token">Access token</label>
        {#if draft.tokenInput === ''}
          <span class="setting-desc danger-text">The saved token will be removed.</span>
        {:else if draft.value.adapter.uteke.token_set && draft.tokenInput === null}
          <span class="setting-desc">A token is saved. Leave this empty to keep it.</span>
        {:else}
          <span class="setting-desc">Stored on this server and never shown again.</span>
        {/if}
        {#if draft.value.adapter.uteke.token_set && draft.tokenInput === null}
          <div>
            <button type="button" class="btn btn-sm btn-ghost" onclick={() => (draft.tokenInput = '')}>
              Remove saved token
            </button>
          </div>
        {/if}
      </div>
      <div class="setting-control">
        <input
          id="engine-token"
          class="input"
          type="password"
          autocomplete="off"
          value={draft.tokenInput ?? ''}
          oninput={(e) => (draft.tokenInput = e.currentTarget.value)}
          placeholder={draft.value.adapter.uteke.token_set ? 'Saved. Type to replace.' : 'Not set'}
        />
      </div>
    </div>
  {:else}
    <p class="notice">Keyword search over the text of your notes. Search by meaning and similar notes are off.</p>
  {/if}
</div>
