<script lang="ts">
	import { formatCount, formatSize, type NodeId } from '../core';
	import { app } from '../lib/app.svelte';
	import { noteSentence } from '../lib/explain';
	import HoldBar from './HoldBar.svelte';
	import Panel from './Panel.svelte';
	import { fit } from '../lib/fit';

	interface ConfirmDeleteProps {
		ids: NodeId[];
	}

	let { ids }: ConfirmDeleteProps = $props();

	const rows = $derived(
		ids
			.map((id) => {
				const note = app.note(id);
				const src = app.source(id);
				return {
					id,
					name: app.tree().name[id],
					path: src >= 0 ? app.model.tree.path(src) : app.tree().path(id),
					size: app.data.live.value[id],
					warning: noteSentence(note) || null
				};
			})
			.sort((a, b) => b.size - a.size)
	);
	const total = $derived(rows.reduce((sum, r) => sum + r.size, 0));
	const warnings = $derived(rows.filter((r) => r.warning).length);
</script>

<Panel label="Confirm delete" width={520}>
	<div class="flex flex-col gap-1 px-6 pt-4 pb-3">
		<p class="truncate text-heading font-bold tracking-[-0.02em]">
			Delete {formatCount(rows.length, 'item', 'items')}
		</p>
		<p class="truncate text-meta text-muted" use:fit>
			{formatSize(total)}{warnings > 0
				? ` with ${formatCount(warnings, 'warning', 'warnings')}`
				: ''}
		</p>
	</div>
	<ul class="no-scrollbar max-h-[200px] overflow-y-auto border-t border-line">
		{#each rows as row (row.id)}
			<li class="flex items-start gap-4 border-b border-line px-6 py-2">
				<div class="flex min-w-0 flex-1 flex-col">
					<span class="truncate text-meta">{row.name}</span>
					{#if row.warning}
						<span class="truncate text-small" use:fit>{row.warning}</span>
					{/if}
				</div>
				<span class="shrink-0 text-meta text-muted tabular-nums">{formatSize(row.size)}</span>
			</li>
		{/each}
	</ul>
	<p class="px-6 pt-3 pb-2 text-meta font-bold">
		Deleting {rows.length === 1 ? 'it' : 'them'} is permanent.
	</p>
	<HoldBar label="Hold × to delete" detail="{(app.holdMs / 1000).toFixed(1)} s" isFocused />
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">○</span> Cancel
	</p>
</Panel>
