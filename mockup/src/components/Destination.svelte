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
	const sizes = $derived.by(() => {
		void app.version;
		return app.modelSizes();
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
	const used = $derived(device.total - device.free);

	$effect(() => {
		items[overlay.index]?.scrollIntoView({ block: 'nearest' });
	});

	function pickDevice(name: string) {
		const d = app.model.device(name)!;
		overlay.device = d.device;
		overlay.folder = d.root;
		overlay.newFolder = null;
		overlay.index = 0;
	}
</script>

<Panel label="{verb} to" isFull>
	<div
		class="flex h-[64px] shrink-0 items-end justify-between gap-6 border-b border-line px-6 pb-3"
	>
		<h2 class="truncate text-title leading-none font-bold tracking-[-0.03em]">
			{verb}
			{what} to
		</h2>
		<p class="shrink-0 text-meta text-muted">
			{need > 0 ? `Needs ${formatSize(need)}` : 'Needs no extra space'}
		</p>
	</div>
	<div class="flex h-[44px] shrink-0 items-stretch gap-6 border-b border-line px-6">
		{#each app.model.devices as d (d.device)}
			<button
				class="flex items-baseline gap-2 border-b-2 pt-0.5 text-meta {overlay.device === d.device
					? 'border-fg'
					: 'border-transparent hover:text-fg'}"
				aria-pressed={overlay.device === d.device}
				onclick={() => pickDevice(d.device)}
			>
				<span
					class="self-center {overlay.device === d.device ? 'font-bold' : 'text-muted'} {d.isLocked
						? 'text-muted'
						: ''}"
				>
					{d.device}
				</span>
				<span class="self-center text-small text-muted">
					{d.isLocked ? 'read-only' : `${formatSize(d.free)} free`}
				</span>
			</button>
		{/each}
	</div>
	<p class="flex shrink-0 items-baseline gap-2 truncate px-6 pt-3 pb-2 text-meta">
		<span class="truncate">{path}</span>
		{#if overlay.newFolder !== null}<span class="text-small text-muted">New</span>{/if}
	</p>
	<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto border-t border-line">
		<li bind:this={items[0]}>
			<button
				class="flex h-[44px] w-full items-center gap-3 px-6 text-left text-body {overlay.index === 0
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
					class="flex h-[44px] w-full items-center gap-3 border-t border-line px-6 text-left {overlay.index ===
					i + 1
						? 'bg-hover'
						: 'hover:bg-hover/50'}"
					onclick={() => app.pickDest(overlay, i + 1)}
				>
					<span class="size-3 shrink-0 border border-muted"></span>
					<span class="min-w-0 flex-1 truncate text-meta {isSource ? 'text-muted' : ''}">
						{tree.name[id]}/
					</span>
					{#if isSource}
						<span class="text-small text-muted">
							Being {overlay.op === 'move' ? 'moved' : 'copied'}
						</span>
					{/if}
					<span class="w-[88px] shrink-0 text-right text-meta text-muted tabular-nums">
						{formatSize(sizes.value[id])}
					</span>
				</button>
			</li>
		{:else}
			<li class="border-t border-line px-6 py-3 text-meta text-muted">
				{overlay.newFolder !== null
					? `Empty. VitDirStat makes this folder when the ${verb.toLowerCase()} starts.`
					: 'No folders here.'}
			</li>
		{/each}
	</ul>
	<div class="flex shrink-0 flex-col gap-2 border-t border-line px-6 pt-3 pb-3">
		{#if !device.isLocked}
			<div class="flex flex-col gap-1">
				<div class="relative h-[6px] overflow-hidden bg-line" aria-hidden="true">
					<span
						class="absolute inset-y-0 left-0 bg-muted"
						style="width: {(used / device.total) * 100}%"
					></span>
					<span
						class="absolute inset-y-0 bg-fg"
						style="left: {(used / device.total) * 100}%; width: {Math.min(
							need / device.total,
							1 - used / device.total
						) * 100}%"
					></span>
				</div>
				<p class="flex justify-between text-small text-muted tabular-nums">
					<span>{device.device}: {formatSize(used)} used, {formatSize(device.free)} free</span>
					<span>After: {formatSize(Math.max(0, device.free - need))} free</span>
				</p>
			</div>
		{/if}
		<div
			bind:this={items[action]}
			role="presentation"
			onpointerenter={() => (overlay.index = action)}
		>
			<button
				class="flex h-[56px] w-full items-center justify-between border-2 px-5 text-left text-body font-bold {overlay.index ===
				action
					? 'border-fg'
					: 'border-line'} {block ? 'text-muted' : ''}"
				aria-disabled={!!block}
				onclick={() => app.runDest(overlay)}
			>
				<span>{verb} here</span>
				<span class="truncate pl-4 text-meta font-normal text-muted">{path}</span>
			</button>
		</div>
		{#if block}
			<p class="text-meta"><span class="font-bold">Can't use this folder.</span> {block}</p>
		{/if}
		<p class="text-meta text-muted">
			<span class="font-bold text-fg">×</span> Open
			<span class="ml-4 font-bold text-fg">○</span> Up
			<span class="ml-4 font-bold text-fg">◁ ▷</span> Device
			<span class="ml-4 font-bold text-fg">△</span>
			{verb} here
		</p>
	</div>
</Panel>
