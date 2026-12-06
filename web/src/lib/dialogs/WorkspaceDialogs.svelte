<script lang="ts">
  import { openFolderAsWorkspace } from '../actions';
  import { ui } from '../stores/ui.svelte';
  import CloneDialog from './CloneDialog.svelte';
  import FolderBrowser from './FolderBrowser.svelte';
  import NewWorkspaceDialog from './NewWorkspaceDialog.svelte';
</script>

<!-- The workspace dialogs the picker and the switcher open. One dialog at a time: ui.dialog names it. -->
<NewWorkspaceDialog open={ui.dialog === 'new-workspace'} onclose={() => ui.closeDialog()} />
<CloneDialog open={ui.dialog === 'clone'} onclose={() => ui.closeDialog()} />
<FolderBrowser
  bind:open={
    () => ui.dialog === 'open-folder',
    (value) => {
      if (!value) ui.closeDialog();
    }
  }
  title="Open folder as workspace"
  selectLabel="Open as workspace"
  onselect={(path) => void openFolderAsWorkspace(path)}
/>
