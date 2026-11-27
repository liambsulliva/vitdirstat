<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import { categoryColour } from '../lib/palette';
	import Panel from './Panel.svelte';

	interface ReclassifyProps {
		overlay: Extract<Overlay, { kind: 'reclassify' }>;
	}

	let { overlay }: ReclassifyProps = $props();
	const options = $derived(app.reclassifyOptions());
	let items: HTMLElement[] = $state([]);

	$effect(() => {
		items[overlay.index]?.scrollIntoView({ block: 'nearest' });
	});
</script>

<Panel label="Reclassify as" width={400}>
	<p class="border-b border-line px-5 py-3 text-meta">
		<span class="font-bold">Reclassify {app.tree().name[overlay.target]} as</span>
	</p>
	<ul class="no-scrollbar max-h-[400px] overflow-y-auto py-1">
		{#each options as option, i (`${option.cat}.${option.sub}`)}
			<li bind:this={items[i]}>
				<button
					class="flex h-[36px] w-full items-center gap-3 text-left text-meta {option.sub < 0
						? 'pl-5 font-bold'
						: 'pl-10'} {overlay.index === i ? 'bg-hover' : 'hover:bg-hover/50'}"
					onclick={() => app.applyReclassify(overlay.target, option)}
				>
					<span
						class="size-3"
						style="background: {categoryColour(app.theme, option.cat, option.sub)}"
					></span>
					{option.sub < 0
						? app.categoryNames[option.cat]
						: app.label(option.cat, option.sub).split(' › ')[1]}
				</button>
			</li>
		{/each}
	</ul>
</Panel>
