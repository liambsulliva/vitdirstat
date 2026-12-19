<script lang="ts">
	import { fit } from '../lib/fit';
	interface ModalProgressProps {
		/** Done so far, from 0 to 1. */
		share: number;
		/** The step or file in hand, which each update replaces. */
		line: string;
		/** The data or files done, shown after the share. */
		amount?: string;
		/** The time left, on a line of its own. */
		timeLeft?: string;
	}

	let { share, line, amount = '', timeLeft = '' }: ModalProgressProps = $props();
	const percent = $derived(Math.floor(Math.min(1, Math.max(0, share)) * 100));
	const rows = $derived<[string, string][]>([
		['Done', [`${percent}%`, amount].filter(Boolean).join(', ')],
		...(timeLeft ? [['Time left', timeLeft] as [string, string]] : [])
	]);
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
	<p class="truncate text-meta text-muted" use:fit>{line}</p>
	<dl class="grid grid-cols-[120px_1fr] text-meta">
		{#each rows as [label, value] (label)}
			<dt class="text-muted">{label}</dt>
			<dd class="truncate tabular-nums" use:fit>{value}</dd>
		{/each}
	</dl>
</div>
