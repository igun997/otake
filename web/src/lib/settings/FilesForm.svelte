<script lang="ts">
  import type { SettingsDraft } from './draft.svelte';

  let { draft }: { draft: SettingsDraft } = $props();
</script>

<div class="stack">
  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="daily-folder">Daily notes folder</label>
      <span class="setting-desc">Empty: the workspace root.</span>
    </div>
    <div class="setting-control">
      <input id="daily-folder" class="input" bind:value={draft.value.daily.folder} placeholder="Workspace root" />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="daily-format">Daily note file name format</label>
    </div>
    <div class="setting-control">
      <input id="daily-format" class="input" bind:value={draft.value.daily.format} />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="attachments-folder">Attachments folder</label>
      <span class="setting-desc">Where files pasted or dropped into notes are stored.</span>
    </div>
    <div class="setting-control">
      <input id="attachments-folder" class="input" bind:value={draft.value.attachments.folder} />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="minutes-folder">Meeting minutes folder</label>
      <span class="setting-desc">Minutes of recordings are written here, using the chat model.</span>
    </div>
    <div class="setting-control">
      <input id="minutes-folder" class="input" bind:value={draft.value.minutes.folder} placeholder="Meetings" />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="minutes-example">Example minutes</label>
      <span class="setting-desc">
        A file with minutes in the format your company uses. New minutes follow its parts and add what it lacks.
        Empty: Otake's own format.
      </span>
    </div>
    <div class="setting-control">
      <input id="minutes-example" class="input" bind:value={draft.value.minutes.example} placeholder="None" />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="rules-file">Documentation rules</label>
      <span class="setting-desc">
        A file that says which folders there are, what goes in each and how documents follow from each other.
        The agent files and makes documents by it. Empty: no rules.
      </span>
    </div>
    <div class="setting-control">
      <input id="rules-file" class="input" bind:value={draft.value.rules.file} placeholder="None" />
    </div>
  </div>
</div>
