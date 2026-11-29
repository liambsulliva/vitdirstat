<script lang="ts">
	import { formatSize } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface SummaryProps {
		overlay: Extract<Overlay, { kind: 'summary' }>;
	}

	let { overlay }: SummaryProps = $props();

	const counts = $derived(
		overlay.sections.map((s) => `${s.rows.length} ${s.heading.toLowerCase()}`).join(' · ')
	);
	const choices = $derived.by(() => {
		const r = overlay.recovery;
		if (!r) return [];
		const notStarted = r.items.length - 1;
		const rest = notStarted > 0 ? `, then moves the ${notStarted} not started` : '';
		return [
			{
				label: 'Finish',
				detail: `Removes the original of ${r.items[0]?.name ?? 'the copied item'}${rest}.`
			},
			{
				label: 'Stop',
				detail: `Removes the extra copy in ${r.dest}. What already moved stays there.`
			}
		];
	});
</script>

<Panel label={overlay.title} isFull isDismissable={!overlay.recovery}>
	<div
		class="flex h-[64px] shrink-0 items-end justify-between gap-6 border-b border-line px-6 pb-3"
	>
		<h2 class="truncate text-title leading-none font-bold tracking-[-0.03em]">{overlay.title}</h2>
		{#if !overlay.recovery}
			<p class="shrink-0 text-meta text-muted">{counts}</p>
		{/if}
	</div>
	{#if overlay.lead}
		<p class="shrink-0 border-b border-line px-6 py-3 text-body leading-snug">{overlay.lead}</p>
	{/if}
	<div class="no-scrollbar min-h-0 flex-1 overflow-y-auto pb-2">
		{#each overlay.sections as section (section.heading)}
			<h3 class="px-6 pt-4 pb-1 text-meta font-bold">
				{section.heading} <span class="font-normal text-muted">{section.rows.length}</span>
			</h3>
			<ul>
				{#each section.rows as row, i (i)}
					<li class="flex items-start gap-4 border-b border-line px-6 py-2">
						<div class="flex min-w-0 flex-1 flex-col gap-0.5">
							<span class="truncate text-meta font-medium">{row.name}</span>
							<span class="text-small leading-snug break-words text-muted">{row.detail}</span>
						</div>
						<span class="shrink-0 text-meta tabular-nums">{formatSize(row.bytes)}</span>
					</li>
				{/each}
			</ul>
		{/each}
	</div>
	{#if overlay.recovery}
		<div class="grid shrink-0 grid-cols-2 gap-3 border-t border-line px-6 pt-3">
			{#each choices as choice, i (choice.label)}
				<button
					class="flex flex-col gap-0.5 border-2 px-4 py-2 text-left {overlay.index === i
						? 'border-fg'
						: 'border-line'}"
					onpointerenter={() => (overlay.index = i)}
					onclick={() => app.resolveRecovery(i === 0)}
				>
					<span class="text-body font-bold">{choice.label}</span>
					<span class="text-small leading-snug text-muted">{choice.detail}</span>
				</button>
			{/each}
		</div>
		<p class="shrink-0 px-6 py-3 text-meta text-muted">
			<span class="font-bold text-fg">◁ ▷</span> Choose
			<span class="ml-4 font-bold text-fg">×</span> OK
		</p>
	{:else}
		<p class="shrink-0 border-t border-line px-6 py-3 text-meta text-muted">
			<span class="font-bold text-fg">×</span> Close
		</p>
	{/if}
</Panel>
