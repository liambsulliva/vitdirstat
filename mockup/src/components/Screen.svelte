<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Footer from './Footer.svelte';
	import Header from './Header.svelte';
	import LargestView from './LargestView.svelte';
	import MapView from './MapView.svelte';
	import MarkedView from './MarkedView.svelte';
	import Overlays from './Overlays.svelte';
	import Sidebar from './Sidebar.svelte';

	interface ScreenProps {
		scale: number;
	}

	let { scale }: ScreenProps = $props();
	const view = $derived(app.views[app.tab]);
</script>

<div
	class="relative grid h-[544px] w-[960px] grid-cols-[700px_260px] grid-rows-[48px_456px_40px] overflow-hidden bg-bg font-sans text-fg select-none"
>
	<Header />
	<section class="relative overflow-hidden" aria-label="Main area">
		{#if view === 'map'}
			<MapView {scale} />
		{:else if view === 'largest'}
			<LargestView />
		{:else}
			<MarkedView />
		{/if}
		{#if app.focus === 'sidebar'}
			<div class="pointer-events-none absolute inset-0 bg-bg/30"></div>
		{/if}
	</section>
	<Sidebar />
	<Footer />
	<Overlays />
	{#if app.isRestarting}
		<div class="absolute inset-0 z-50 bg-black" role="status" aria-label="Restarting"></div>
	{/if}
	{#if app.toast}
		<div
			class="absolute bottom-[52px] left-6 z-50 max-w-[640px] border border-line bg-card px-4 py-3 text-meta"
			role="status"
		>
			{app.toast}
		</div>
	{/if}
</div>
