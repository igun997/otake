<script lang="ts">
  // The Otake mark (assets/brand/otake-mark.svg): two mirrored folds. Takes the text colour.
  let { size = 40 }: { size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 100 100"
  fill="none"
  stroke="currentColor"
  stroke-width="8"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  <path d="M44 77 C31 85 15 74 20 61 C10 51 15 35 26 33 C23 20 36 13 44 24 V49 C44 61 30 61 30 50" />
  <path d="M56 77 C69 85 85 74 80 61 C90 51 85 35 74 33 C77 20 64 13 56 24 V49 C56 61 70 61 70 50" />
</svg>
