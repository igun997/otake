<script lang="ts">
  import { Copy } from '@lucide/svelte';
  import { copyText } from '../actions';

  let { label, text }: { label: string; text: string } = $props();
</script>

<div class="code-block">
  <div class="code-head">
    <span class="code-label">{label}</span>
    <button type="button" class="btn btn-sm btn-ghost" onclick={() => copyText(text, `${label} copied.`)}>
      <Copy size={14} aria-hidden="true" /> Copy
    </button>
  </div>
  <pre><code>{text}</code></pre>
</div>
