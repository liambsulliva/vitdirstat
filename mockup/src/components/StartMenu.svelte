<script lang="ts">
	import { NO_NODE, formatSize } from '../core';
	import { SORT_KEYS, app, type MenuItem, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';
	import { fit } from '../lib/fit';

	interface StartMenuProps {
		overlay: Extract<Overlay, { kind: 'menu' }>;
	}

	let { overlay }: StartMenuProps = $props();

	const items = $derived.by(() => {
		void app.version;
		return app.menuItems(overlay);
	});
	const header = $derived.by(() => {
		void app.version;
		const id = overlay.target;
		if (id === NO_NODE)
			return { name: app.marks[app.tab].size > 0 ? 'Marked items' : 'Menu', detail: [] };
		const d = app.data;
		return {
			name: d.tree.name[id],
			detail: [formatSize(d.sizes.value[id]), app.categoryOf(id)]
		};
	});
	const choices = $derived(app.deviceChoices());
	const status = $derived.by(() => {
		void app.version;
		if (app.device === 'all') return 'All devices';
		const dev = app.model.device(app.device);
		return dev ? `${dev.device}, ${formatSize(dev.free)} free` : '';
	});
	let rows: HTMLElement[] = $state([]);

	$effect(() => {
		rows[overlay.index]?.scrollIntoView({ block: 'nearest' });
	});

	function handleItem(item: MenuItem, index: number) {
		overlay.index = index;
		app.runMenu(item.id);
	}
</script>

{#snippet row(item: MenuItem, index: number)}
	{@const rowClass = `flex min-h-[40px] w-full px-5 py-2 text-left ${overlay.index === index ? 'bg-hover' : 'hover:bg-hover/50'}`}
	<li bind:this={rows[index]}>
		{#if item.id === 'device'}
			<div class="{rowClass} items-center gap-4 text-body">
				<span class="w-[72px]">Device</span>
				{#each choices as device, d (device)}
					<button
						class="h-[28px] border-b-2 text-meta {overlay.device === d
							? 'border-fg font-bold'
							: 'border-transparent text-muted hover:text-fg'}"
						onclick={() => {
							overlay.device = d;
							handleItem(item, index);
						}}
					>
						{device === 'all' ? 'All' : device}
					</button>
				{/each}
			</div>
		{:else if item.id === 'sort'}
			<div class="{rowClass} flex-col justify-center">
				<span class="flex items-center gap-4 text-body">
					<span class="w-[72px]">Sort</span>
					{#each SORT_KEYS as key (key)}
						<button
							class="h-[28px] border-b-2 text-meta capitalize {app.sortKey === key
								? 'border-fg font-bold'
								: 'border-transparent text-muted hover:text-fg'}"
							onclick={() => {
								overlay.index = index;
								app.setSort(key, app.sortKey === key ? !app.isSortReversed : false);
							}}
						>
							{key}
						</button>
					{/each}
				</span>
				<span class="pl-[88px] text-small leading-snug text-muted">
					{app.sortLabel().order}, × reverses
				</span>
			</div>
		{:else}
			<button
				class="{rowClass} flex-col justify-center"
				aria-disabled={item.isDisabled}
				onclick={() => handleItem(item, index)}
			>
				<span class="flex w-full items-baseline justify-between gap-4">
					<span class="text-body {item.isDisabled ? 'text-muted' : ''}">{item.label}</span>
					{#if item.detail}
						<span class="truncate text-meta text-muted" use:fit>{item.detail}</span>
					{/if}
				</span>
				{#if item.note}
					<span class="text-small leading-snug text-muted">{item.note}</span>
				{/if}
			</button>
		{/if}
	</li>
{/snippet}

<Panel label="Start menu" width={760}>
	<div class="grid min-h-0 flex-1 grid-cols-[1fr_320px] grid-rows-[minmax(0,1fr)]">
		<div class="flex min-h-0 flex-col">
			<p
				class="flex shrink-0 items-baseline gap-3 truncate border-b border-line px-5 py-3 text-meta"
			>
				<span class="truncate font-bold">{header.name}</span>
				{#each header.detail as part (part)}
					<span class="shrink-0 text-muted">{part}</span>
				{/each}
			</p>
			<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto">
				{#each items.context as item, i (item.id)}
					{@render row(item, i)}
				{/each}
			</ul>
		</div>
		<div class="flex min-h-0 flex-col border-l border-line">
			<p class="shrink-0 truncate border-b border-line px-5 py-3 text-meta text-muted" use:fit>
				{status}
			</p>
			<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto">
				{#each items.global as item, i (item.id)}
					{@const previous = items.global[i - 1]}
					{#if item.group && item.group !== previous?.group}
						<li class="border-t border-line px-5 pt-3 pb-1 text-small text-muted">
							{item.group}
						</li>
					{:else if !item.group && previous?.group}
						<li class="border-t border-line" role="separator"></li>
					{/if}
					{@render row(item, items.context.length + i)}
				{/each}
			</ul>
		</div>
	</div>
</Panel>
