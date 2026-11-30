<script lang="ts">
	import { formatSize } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import HoldBar from './HoldBar.svelte';
	import ModalProgress from './ModalProgress.svelte';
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
		return confidence >= 0.99 ? 'sure match' : `likely match, ${Math.round(confidence * 100)}%`;
	}

	const step = $derived(
		overlay.share < 0.3
			? 'Closing the app…'
			: overlay.share < 0.9
				? 'Removing its files…'
				: 'Updating LiveArea…'
	);
</script>

<Panel label="Uninstall" width={520} isDismissable={overlay.stage.state !== 'running'}>
	{#if overlay.stage.state === 'confirm'}
		<div class="flex shrink-0 flex-col gap-0.5 px-6 pt-5 pb-3">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">Uninstall {overlay.name}</h2>
			<p class="text-small text-muted">Pick what goes. The base app always does.</p>
		</div>
		<ul class="no-scrollbar max-h-[220px] min-h-0 overflow-y-auto border-y border-line">
			{#each overlay.rows as row, i (i)}
				<li bind:this={items[i]}>
					<button
						class="flex w-full items-center gap-3 px-6 py-2 text-left {overlay.index === i
							? 'bg-hover'
							: 'hover:bg-hover/50'}"
						aria-pressed={row.isChecked}
						onclick={() => {
							overlay.index = i;
							if (!row.isLocked) row.isChecked = !row.isChecked;
						}}
					>
						<span
							class="flex size-[16px] shrink-0 items-center justify-center border {row.isChecked
								? 'border-fg bg-fg'
								: 'border-line'} {row.isLocked ? 'opacity-50' : ''}"
						>
							{#if row.isChecked}<span class="size-[6px] bg-bg"></span>{/if}
						</span>
						<span class="flex min-w-0 flex-1 flex-col">
							<span class="text-meta">{row.label}</span>
							<span class="truncate text-small text-muted">
								{row.detail}{row.confidence !== null ? `, ${matchLabel(row.confidence)}` : ''}
							</span>
						</span>
						<span class="shrink-0 text-meta tabular-nums">{formatSize(row.size)}</span>
					</button>
				</li>
			{/each}
		</ul>
		<div class="flex shrink-0 flex-col gap-2 px-6 pt-3 pb-3">
			<div
				bind:this={items[overlay.rows.length]}
				role="presentation"
				onpointerenter={() => (overlay.index = overlay.rows.length)}
			>
				<HoldBar
					label="Hold × to uninstall"
					detail={formatSize(total)}
					isFocused={overlay.index === overlay.rows.length}
				/>
			</div>
			<p class="text-meta text-muted">
				<span class="font-bold text-fg">×</span> Tick
				<button class="ml-4 hover:text-fg" onclick={() => app.closeOverlay()}>
					<span class="font-bold text-fg">○</span> Cancel
				</button>
			</p>
		</div>
	{:else if overlay.stage.state === 'running'}
		<div class="flex flex-col gap-4 px-6 py-5">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">
				Uninstalling {overlay.name}
			</h2>
			<ModalProgress share={overlay.share} line={step} />
		</div>
	{:else}
		<div class="flex flex-col gap-1 px-6 py-5">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">
				{overlay.name} didn't uninstall
			</h2>
			<p class="text-meta text-muted">{overlay.stage.reason}</p>
		</div>
		<p class="border-t border-line px-6 py-3 text-meta text-muted">
			<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
				<span class="font-bold text-fg">×</span> Done
			</button>
		</p>
	{/if}
</Panel>
