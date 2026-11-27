<script lang="ts">
	import { NO_NODE, formatSize } from '../core';
	import { app, type MenuItem, type Overlay } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface StartMenuProps {
		overlay: Extract<Overlay, { kind: 'menu' }>;
	}

	let { overlay }: StartMenuProps = $props();

	const items = $derived.by(() => {
		void app.version;
		return app.menuItems(overlay);
	});
	const header = $derived.by(() => {
		const id = overlay.target;
		if (id === NO_NODE) return 'Menu';
		const d = app.data;
		return `${d.tree.name[id]} · ${formatSize(d.sizes.value[id])} · ${app.label(d.cls.cat[id], d.cls.sub[id])}`;
	});
	const choices = $derived(app.deviceChoices());

	function handleItem(item: MenuItem, index: number) {
		overlay.index = index;
		app.runMenu(item.id);
	}
</script>

{#snippet row(item: MenuItem, index: number)}
	{@const rowClass = `flex min-h-[40px] w-full px-5 py-2 text-left ${overlay.index === index ? 'bg-hover' : 'hover:bg-hover/50'}`}
	<li>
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
		{:else}
			<button
				class="{rowClass} flex-col justify-center"
				aria-disabled={item.isDisabled}
				onclick={() => handleItem(item, index)}
			>
				<span class="text-body {item.isDisabled ? 'text-muted' : ''}">{item.label}</span>
				{#if item.note}
					<span class="text-small leading-snug text-muted">{item.note}</span>
				{/if}
			</button>
		{/if}
	</li>
{/snippet}

<Panel label="Start menu" width={460}>
	<p class="truncate border-b border-line px-5 py-3 text-meta font-bold">{header}</p>
	<ul class="no-scrollbar overflow-y-auto">
		{#each items.context as item, i (item.id)}
			{@render row(item, i)}
		{/each}
	</ul>
	<ul class="border-t border-line">
		{#each items.global as item, i (item.id)}
			{@render row(item, items.context.length + i)}
		{/each}
	</ul>
</Panel>
