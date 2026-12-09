<script lang="ts">
  // The agent as a sheet over the page, most of the window: what the dock opens. A phone-sized
  // window gives it the whole screen.
  import { Maximize2 } from '@lucide/svelte';
  import { ui } from '../stores/ui.svelte';
  import Modal from '../ui/Modal.svelte';
  import AgentChat from './AgentChat.svelte';

  function asPage(): void {
    ui.closeAgent();
    ui.go('agent');
  }
</script>

<Modal open={ui.agentSheet} title="Agent" width="agent" bare instant={ui.agentInstant} onclose={() => ui.closeAgent()}>
  <AgentChat layout="sheet" autofocus>
    {#snippet actions()}
      <button type="button" class="icon-btn" aria-label="Open as a page" title="Open as a page" onclick={asPage}>
        <Maximize2 size={16} aria-hidden="true" />
      </button>
      <!-- Room for the sheet's own close button. -->
      <span class="room" aria-hidden="true"></span>
    {/snippet}
  </AgentChat>
</Modal>

<style>
  .room {
    width: 32px;
    flex: none;
  }
</style>
