<script lang="ts">
	import { app } from '../lib/app.svelte';
	import ConfirmDelete from './ConfirmDelete.svelte';
	import Details from './Details.svelte';
	import Notice from './Notice.svelte';
	import Reclassify from './Reclassify.svelte';
	import Settings from './Settings.svelte';
	import StartMenu from './StartMenu.svelte';
	import Uninstall from './Uninstall.svelte';
</script>

{#each app.overlays as overlay, i (i)}
	{#if overlay.kind === 'menu'}
		<StartMenu {overlay} />
	{:else if overlay.kind === 'reclassify'}
		<Reclassify {overlay} />
	{:else if overlay.kind === 'details'}
		<Details target={overlay.target} />
	{:else if overlay.kind === 'lock'}
		<Notice target={overlay.target} />
	{:else if overlay.kind === 'report'}
		<Notice title={overlay.title} lines={overlay.lines} />
	{:else if overlay.kind === 'confirm'}
		<ConfirmDelete ids={overlay.ids} />
	{:else if overlay.kind === 'uninstall'}
		<Uninstall {overlay} />
	{:else if overlay.kind === 'settings'}
		<Settings {overlay} />
	{/if}
{/each}
