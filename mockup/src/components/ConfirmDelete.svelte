<script lang="ts">
	import { formatCount, formatSize, type NodeId } from '../core';
	import { app } from '../lib/app.svelte';
	import HoldBar from './HoldBar.svelte';
	import Panel from './Panel.svelte';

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
					warning:
						note.level === 'caution'
							? { lead: 'Caution.', text: note.text }
							: note.level === 'never'
								? { lead: 'Expert mode.', text: note.text }
								: null
				};
			})
			.sort((a, b) => b.size - a.size)
	);
	const total = $derived(rows.reduce((sum, r) => sum + r.size, 0));
	const warnings = $derived(rows.filter((r) => r.warning).length);
</script>

<Panel label="Confirm delete" isFull>
	<div class="flex h-[64px] shrink-0 items-end justify-between border-b border-line px-6 pb-3">
		<h2 class="text-title leading-none font-bold tracking-[-0.03em]">
			Delete {formatCount(rows.length, 'item', 'items')}
		</h2>
		<p class="text-meta text-muted">
			{warnings > 0 ? `${formatCount(warnings, 'warning', 'warnings')} · ` : ''}There is no undo.
			The Vita has no trash.
		</p>
	</div>
	<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto">
		{#each rows as row (row.id)}
			<li class="flex items-start gap-4 border-b border-line px-6 py-3">
				<div class="flex min-w-0 flex-1 flex-col gap-0.5">
					<span class="truncate text-body font-medium">{row.name}</span>
					<span class="truncate text-small text-muted">{row.path}</span>
					{#if row.warning}
						<span class="text-small">
							<span class="font-bold">{row.warning.lead}</span>
							{row.warning.text}
						</span>
					{/if}
				</div>
				<span class="shrink-0 text-meta tabular-nums">{formatSize(row.size)}</span>
			</li>
		{/each}
	</ul>
	<div class="flex shrink-0 flex-col gap-2 border-t border-line px-6 pt-3 pb-3">
		<HoldBar
			label="Hold × to delete"
			detail="{formatSize(total)} · {(app.holdMs / 1000).toFixed(1)} s"
			isFocused
		/>
		<p class="text-meta text-muted"><span class="font-bold text-fg">○</span> Cancel</p>
	</div>
</Panel>
