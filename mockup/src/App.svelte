<script lang="ts">
	import Screen from './components/Screen.svelte';
	import SimSwitches from './components/SimSwitches.svelte';
	import { app } from './lib/app.svelte';
	import { KEY_LEGEND, buttonFor } from './lib/keys';

	let windowWidth = $state(960);
	let windowHeight = $state(544);
	const scale = $derived(Math.min((windowWidth - 32) / 960, (windowHeight - 32) / 544));

	$effect(() => {
		document.documentElement.dataset.theme = app.theme;
		document.documentElement.dataset.motion = app.isMotionOn ? 'on' : 'off';
	});

	function isTyping(e: KeyboardEvent): boolean {
		const el = e.target as HTMLElement | null;
		return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA');
	}

	function handleKeydown(e: KeyboardEvent) {
		if (isTyping(e) || e.metaKey || e.ctrlKey || e.altKey) return;
		const btn = buttonFor(e);
		if (!btn) return;
		e.preventDefault();
		if (e.repeat && (btn === 'cross' || btn === 'select' || btn === 'start')) return;
		app.press(btn);
	}

	function handleKeyup(e: KeyboardEvent) {
		const btn = buttonFor(e);
		if (btn) app.release(btn);
	}
</script>

<svelte:window
	bind:innerWidth={windowWidth}
	bind:innerHeight={windowHeight}
	onkeydown={handleKeydown}
	onkeyup={handleKeyup}
/>

<main class="flex min-h-dvh flex-col items-center justify-center gap-3 px-4 py-4">
	<div style="width: {960 * scale}px; height: {544 * scale}px">
		<div
			class="h-[544px] w-[960px] origin-top-left outline outline-1 outline-line"
			style="transform: scale({scale})"
		>
			<Screen {scale} />
		</div>
	</div>
	<div
		class="flex w-full max-w-[960px] flex-col gap-2 text-small text-muted"
		style="max-width: {960 * scale}px"
	>
		<p class="text-meta text-fg">VitDirStat mockup, 960×544 scaled to fit.</p>
		<ul class="flex flex-wrap gap-x-4 gap-y-1">
			{#each KEY_LEGEND as [key, button] (key)}
				<li><span class="text-fg">{key}</span> {button}</li>
			{/each}
		</ul>
		<p>
			Touch or mouse: tap to select, tap again to go in, long-press or right-click for the menu,
			pinch or two-finger tap to go up.
		</p>
		<SimSwitches />
		<p>
			Zen Kaku Gothic New stands in for the Vita system font. Data: {app.model.isLocal
				? 'local snapshot from data/local'
				: 'made-up fixture'}.
		</p>
	</div>
</main>
