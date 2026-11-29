<script lang="ts">
	import { app, type Overlay, type SettingRow } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface SettingsProps {
		overlay: Extract<Overlay, { kind: 'settings' }>;
	}

	let { overlay }: SettingsProps = $props();
	const rows = $derived(app.settingRows());
	let items: HTMLElement[] = $state([]);
	let input: HTMLInputElement | undefined = $state();

	$effect(() => {
		items[overlay.index]?.scrollIntoView({ block: 'nearest' });
	});

	$effect(() => {
		if (overlay.editing !== null) input?.focus();
	});

	function handleRow(row: SettingRow, i: number) {
		if (overlay.index === i || row.kind !== 'category') app.changeSetting(row, 0);
		overlay.index = i;
	}

	function finishRename(cat: number, value: string | null) {
		if (value !== null) app.renameCategory(cat, value);
		overlay.editing = null;
	}
</script>

<Panel label="Settings" isFull>
	<div class="flex h-[64px] shrink-0 items-end justify-between border-b border-line px-6 pb-3">
		<h2 class="text-title leading-none font-bold tracking-[-0.03em]">Settings</h2>
		<p class="text-meta text-muted">Saved to ux0:data/VitDirStat/settings.toml</p>
	</div>
	<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto pb-2">
		{#each rows as row, i (row.key)}
			<li bind:this={items[i]}>
				{#if row.kind === 'heading'}
					<h3 class="px-6 pt-5 pb-1 text-meta font-bold">{row.label}</h3>
				{:else}
					<div
						class="flex h-[44px] items-center gap-4 px-6 {overlay.index === i
							? 'bg-hover'
							: 'hover:bg-hover/50'}"
					>
						{#if row.kind === 'category' && overlay.editing === row.cat}
							<input
								bind:this={input}
								class="h-[32px] min-w-0 flex-1 border border-fg bg-bg px-2 text-body outline-none"
								value={row.label}
								aria-label="Category name"
								onkeydown={(e) => {
									if (e.key === 'Enter') finishRename(row.cat!, e.currentTarget.value);
									if (e.key === 'Escape') finishRename(row.cat!, null);
								}}
								onblur={(e) => finishRename(row.cat!, e.currentTarget.value)}
							/>
						{:else}
							<button
								class="min-w-0 flex-1 truncate text-left text-body"
								onclick={() => {
									overlay.index = i;
									if (row.kind === 'category') overlay.editing = row.cat!;
								}}
							>
								{row.label}
								{#if row.kind === 'category'}<span class="text-small text-muted">
										Press × to rename
									</span>{/if}
								{#if row.hint}<span class="text-small text-muted">{row.hint}</span>{/if}
								{#if row.kind === 'rule'}<span class="text-small text-muted">
										{row.key.slice(5)}
									</span>{/if}
							</button>
						{/if}
						<button
							class="w-[140px] shrink-0 text-right text-meta {row.isLocked
								? 'text-muted'
								: row.isOn === false
									? 'text-muted'
									: 'font-bold'}"
							onclick={() => handleRow(row, i)}
						>
							{row.value}
						</button>
					</div>
				{/if}
			</li>
		{/each}
	</ul>
	<p class="shrink-0 border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">&lt; &gt;</span> Change
		<span class="ml-4 font-bold text-fg">×</span> Toggle or rename
		<span class="ml-4 font-bold text-fg">○</span> Close
	</p>
</Panel>
