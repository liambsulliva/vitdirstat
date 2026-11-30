<script lang="ts">
	import { formatSize } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface DestinationProps {
		overlay: Extract<Overlay, { kind: 'dest' }>;
	}

	let { overlay }: DestinationProps = $props();
	let items: HTMLElement[] = $state([]);

	const tree = $derived(app.model.tree);
	const folders = $derived.by(() => {
		void app.version;
		return app.destFolders(overlay);
	});
	const device = $derived(app.model.device(overlay.device)!);
	const need = $derived(app.destNeed(overlay));
	const block = $derived(app.destBlock(overlay));
	const path = $derived(app.destPath(overlay));
	const action = $derived(folders.length + 1);
	const verb = $derived(
		overlay.op === 'copy' ? 'Copy' : overlay.op === 'move' ? 'Move' : 'Extract'
	);
	const what = $derived(
		overlay.ids.length === 1 ? tree.name[overlay.ids[0]] : `${overlay.ids.length} items`
	);
	const room = $derived(
		device.isLocked
			? 'read-only'
			: `${formatSize(device.free)} free${need > 0 ? `, needs ${formatSize(need)}` : ''}`
	);

	$effect(() => {
		items[overlay.index]?.scrollIntoView({ block: 'nearest' });
	});
</script>

<Panel label="{verb} to" width={520}>
	<div class="flex flex-col gap-1 px-6 pt-5 pb-3">
		<p class="truncate text-heading font-bold tracking-[-0.02em]">{verb} {what} to</p>
		<p class="truncate text-meta text-muted">{path}</p>
	</div>
	<div class="flex items-baseline gap-3 border-y border-line px-6 py-2 text-meta">
		<button class="font-bold text-fg" onclick={() => app.setDestDevice(overlay, -1)}>&lt;</button>
		<span class="font-bold {device.isLocked ? 'text-muted' : ''}">{device.device}</span>
		<button class="font-bold text-fg" onclick={() => app.setDestDevice(overlay, 1)}>&gt;</button>
		<span class="ml-auto truncate text-small text-muted">{room}</span>
	</div>
	<ul class="no-scrollbar max-h-[200px] overflow-y-auto">
		<li bind:this={items[0]}>
			<button
				class="flex h-[40px] w-full items-center gap-3 px-6 text-left text-body {overlay.index === 0
					? 'bg-hover'
					: 'hover:bg-hover/50'} {device.isLocked ? 'text-muted' : ''}"
				onclick={() => app.pickDest(overlay, 0)}
			>
				<span class="w-3 text-center font-bold">+</span>New folder here
			</button>
		</li>
		{#each folders as id, i (id)}
			{@const isSource = overlay.ids.includes(id)}
			<li bind:this={items[i + 1]}>
				<button
					class="flex h-[40px] w-full items-center gap-3 border-t border-line px-6 text-left {overlay.index ===
					i + 1
						? 'bg-hover'
						: 'hover:bg-hover/50'}"
					onclick={() => app.pickDest(overlay, i + 1)}
				>
					<span class="size-3 shrink-0 border border-muted"></span>
					<span class="min-w-0 flex-1 truncate text-meta {isSource ? 'text-muted' : ''}">
						{tree.name[id]}/
					</span>
					{#if isSource}<span class="text-small text-muted">
							Being {overlay.op === 'move' ? 'moved' : 'copied'}
						</span>{/if}
				</button>
			</li>
		{:else}
			{#if overlay.newFolder !== null}
				<li class="border-t border-line px-6 py-2 text-meta text-muted">
					New. VitDirStat makes it when the {verb.toLowerCase()} starts.
				</li>
			{/if}
		{/each}
	</ul>
	<div
		bind:this={items[action]}
		role="presentation"
		onpointerenter={() => (overlay.index = action)}
	>
		<button
			class="flex h-[48px] w-full items-center justify-between border-t border-line px-6 text-left text-body font-bold {overlay.index ===
			action
				? 'bg-hover'
				: ''} {block ? 'text-muted' : ''}"
			aria-disabled={!!block}
			onclick={() => app.runDest(overlay)}
		>
			<span>{verb} here</span>
		</button>
	</div>
	{#if block}
		<p class="truncate px-6 pb-3 text-meta">{block}</p>
	{/if}
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">×</span> Open
		<span class="ml-4 font-bold text-fg">○</span> Up
		<span class="ml-4 font-bold text-fg">&lt; &gt;</span> Device
		<span class="ml-4 font-bold text-fg">△</span>
		{verb} here
	</p>
</Panel>
