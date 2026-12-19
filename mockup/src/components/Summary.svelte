<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';
	import { fit } from '../lib/fit';

	interface SummaryProps {
		overlay: Extract<Overlay, { kind: 'summary' }>;
	}

	let { overlay }: SummaryProps = $props();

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
				detail: `Removes the extra copy in ${r.dest} and keeps what already moved.`
			}
		];
	});
</script>

<Panel label={overlay.title} width={520} isDismissable={!overlay.recovery}>
	<div class="flex flex-col gap-1 px-6 pt-4 pb-3" aria-live="polite">
		<p class="truncate text-heading font-bold tracking-[-0.02em]">{overlay.title}</p>
		{#if overlay.lead}<p class="truncate text-meta text-muted" use:fit>{overlay.lead}</p>{/if}
	</div>
	<ul class="no-scrollbar max-h-[180px] overflow-y-auto border-t border-line">
		{#each overlay.sections.filter((s) => s.heading !== 'Done' || overlay.recovery) as section (section.heading)}
			{#each section.rows as row, i (i)}
				<li class="flex flex-col border-b border-line px-6 py-2">
					<span class="flex justify-between gap-4 text-meta">
						<span class="truncate">{row.name}</span>
						<span class="shrink-0 text-small text-muted">{section.heading}</span>
					</span>
					<span class="truncate text-small text-muted" use:fit>{row.detail}</span>
				</li>
			{/each}
		{/each}
	</ul>
	{#if overlay.recovery}
		{#each choices as choice, i (choice.label)}
			<button
				class="flex w-full flex-col border-b border-line px-6 py-2 text-left {overlay.index === i
					? 'bg-hover'
					: 'hover:bg-hover/50'}"
				onpointerenter={() => (overlay.index = i)}
				onclick={() => app.resolveRecovery(i === 0)}
			>
				<span class="text-body font-bold">{choice.label}</span>
				<span class="truncate text-small text-muted" use:fit>{choice.detail}</span>
			</button>
		{/each}
		<p class="px-6 py-3 text-meta text-muted">
			<span class="font-bold text-fg">↑ ↓</span> Choose
			<span class="ml-4 font-bold text-fg">×</span> OK
		</p>
	{:else}
		<p class="px-6 py-3 text-meta text-muted">
			<span class="font-bold text-fg">×</span> Done
		</p>
	{/if}
</Panel>
