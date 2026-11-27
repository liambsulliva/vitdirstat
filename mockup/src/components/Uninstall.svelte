<script lang="ts">
	import { formatSize } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import HoldBar from './HoldBar.svelte';
	import Panel from './Panel.svelte';

	interface UninstallProps {
		overlay: Extract<Overlay, { kind: 'uninstall' }>;
	}

	let { overlay }: UninstallProps = $props();
	const total = $derived(overlay.rows.filter((r) => r.isChecked).reduce((s, r) => s + r.size, 0));
	let items: HTMLElement[] = $state([]);

	$effect(() => {
		items[overlay.index]?.scrollIntoView({ block: 'nearest' });
	});

	function matchLabel(confidence: number | null): string {
		if (confidence === null) return '';
		return confidence >= 0.99 ? 'Sure match' : `Likely match, ${Math.round(confidence * 100)}%`;
	}
</script>

<Panel label="Uninstall" isFull>
	<div class="flex h-[64px] shrink-0 items-end justify-between border-b border-line px-6 pb-3">
		<h2 class="truncate text-title leading-none font-bold tracking-[-0.03em]">
			Uninstall {overlay.name}
		</h2>
		<p class="shrink-0 pl-4 text-meta text-muted">The system uninstaller keeps LiveArea in step.</p>
	</div>
	<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto">
		{#each overlay.rows as row, i (i)}
			<li bind:this={items[i]}>
				<button
					class="flex w-full items-center gap-4 border-b border-line px-6 py-2.5 text-left {overlay.index ===
					i
						? 'bg-hover'
						: 'hover:bg-hover/50'}"
					aria-pressed={row.isChecked}
					onclick={() => {
						overlay.index = i;
						if (!row.isLocked) row.isChecked = !row.isChecked;
					}}
				>
					<span
						class="flex size-[18px] shrink-0 items-center justify-center border-2 {row.isChecked
							? 'border-fg bg-fg'
							: 'border-muted'} {row.isLocked ? 'opacity-50' : ''}"
					>
						{#if row.isChecked}<span class="size-[6px] bg-bg"></span>{/if}
					</span>
					<span class="flex min-w-0 flex-1 flex-col">
						<span class="text-body">
							{row.label}
							{#if row.isLocked}<span class="text-small text-muted">Always removed</span>{/if}
							{#if row.label === 'Saves'}<span class="text-small text-muted">
									Kept unless you tick it
								</span>{/if}
						</span>
						<span class="truncate text-small text-muted">
							{row.detail}{row.confidence !== null ? ` · ${matchLabel(row.confidence)}` : ''}
						</span>
					</span>
					<span class="shrink-0 text-meta tabular-nums">{formatSize(row.size)}</span>
				</button>
			</li>
		{/each}
	</ul>
	<div class="flex shrink-0 flex-col gap-2 border-t border-line px-6 pt-3 pb-3">
		<div
			bind:this={items[overlay.rows.length]}
			role="presentation"
			onpointerenter={() => (overlay.index = overlay.rows.length)}
		>
			<HoldBar
				label="Hold × to uninstall"
				detail="{formatSize(total)} · {(app.holdMs / 1000).toFixed(1)} s"
				isFocused={overlay.index === overlay.rows.length}
			/>
		</div>
		<p class="text-meta text-muted">
			<span class="font-bold text-fg">×</span> Tick or untick
			<span class="ml-4 font-bold text-fg">○</span> Cancel
		</p>
	</div>
</Panel>
