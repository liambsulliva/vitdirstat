<script lang="ts">
	interface ModalProgressProps {
		/** Done so far, from 0 to 1. */
		share: number;
		/** The step or file in hand, which each update replaces. */
		line: string;
		/** Muted text at the right, such as "1.20 GB of 3.40 GB". */
		detail?: string;
	}

	let { share, line, detail = '' }: ModalProgressProps = $props();
	const percent = $derived(Math.round(Math.min(1, Math.max(0, share)) * 100));
</script>

<div class="flex flex-col gap-2" aria-live="polite">
	<div
		class="h-[6px] w-full bg-line"
		role="progressbar"
		aria-valuemin={0}
		aria-valuemax={100}
		aria-valuenow={percent}
	>
		<div class="h-full bg-fg" style="width: {percent}%"></div>
	</div>
	<div class="flex items-baseline justify-between gap-4 text-meta">
		<p class="min-w-0 truncate text-muted">{line}</p>
		<p class="shrink-0 text-muted tabular-nums">{detail || `${percent}%`}</p>
	</div>
</div>
