<script lang="ts">
	import { app, type Tab } from '../lib/app.svelte';

	const tabs: { id: Tab; label: string }[] = [
		{ id: 'folders', label: 'Folders' },
		{ id: 'library', label: 'Library' }
	];
	const crumbs = $derived.by(() => {
		void app.version;
		return app.crumbs();
	});
</script>

<header class="col-span-2 flex border-b border-line">
	<div class="flex w-[700px] min-w-0 flex-col justify-between pt-3 pl-6">
		<div class="flex min-w-0 items-baseline gap-4 pr-6">
			<span class="shrink-0 text-heading leading-none font-bold tracking-[-0.02em]">
				VitDirStat<span class="text-brand">.</span>
			</span>
			<nav
				class="flex min-w-0 items-baseline overflow-hidden text-meta whitespace-nowrap text-muted"
				aria-label="Path"
			>
				{#each crumbs as id, i (id)}
					{#if i > 0}<span class="px-1.5">/</span>{/if}
					<button
						class="truncate hover:text-fg {i === crumbs.length - 1 ? 'text-fg' : ''}"
						onclick={() => app.goTo(id)}
					>
						{app.tree().name[id]}
					</button>
				{/each}
			</nav>
		</div>
		<div class="flex gap-6" role="tablist">
			{#each tabs as tab (tab.id)}
				<button
					role="tab"
					aria-selected={app.tab === tab.id}
					class="h-[30px] border-b-2 text-body leading-none {app.tab === tab.id
						? 'border-fg font-bold text-fg'
						: 'border-transparent text-muted hover:text-fg'}"
					onclick={() => app.setTab(tab.id)}
				>
					{tab.label}
				</button>
			{/each}
		</div>
	</div>
	<div class="flex w-[260px] items-stretch border-l border-line pl-2">
		{#each app.deviceChoices() as device (device)}
			<button
				class="flex min-w-[44px] items-center justify-center border-b-2 px-2 text-meta {app.device ===
				device
					? 'border-fg font-bold text-fg'
					: 'border-transparent text-muted hover:text-fg'}"
				aria-pressed={app.device === device}
				onclick={() => app.setDevice(device)}
			>
				{device === 'all' ? 'All' : device}
			</button>
		{/each}
	</div>
</header>
