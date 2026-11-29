<script lang="ts">
	import { app } from '../lib/app.svelte';
	import ConfirmDelete from './ConfirmDelete.svelte';
	import Conflict from './Conflict.svelte';
	import Destination from './Destination.svelte';
	import Details from './Details.svelte';
	import ExpertConfirm from './ExpertConfirm.svelte';
	import ExtractHere from './ExtractHere.svelte';
	import FtpScreen from './FtpScreen.svelte';
	import InstallConfirm from './InstallConfirm.svelte';
	import NameDialog from './NameDialog.svelte';
	import Notice from './Notice.svelte';
	import Progress from './Progress.svelte';
	import Reclassify from './Reclassify.svelte';
	import Settings from './Settings.svelte';
	import SfoViewer from './SfoViewer.svelte';
	import StartMenu from './StartMenu.svelte';
	import Summary from './Summary.svelte';
	import Uninstall from './Uninstall.svelte';
	import FtpStop from './FtpStop.svelte';
	import UsbScreen from './UsbScreen.svelte';
	import UsbStop from './UsbStop.svelte';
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
	{:else if overlay.kind === 'dest'}
		<Destination {overlay} />
	{:else if overlay.kind === 'name'}
		<NameDialog {overlay} />
	{:else if overlay.kind === 'extract'}
		<ExtractHere target={overlay.target} />
	{:else if overlay.kind === 'install'}
		<InstallConfirm {overlay} />
	{:else if overlay.kind === 'sfo'}
		<SfoViewer {overlay} />
	{:else if overlay.kind === 'progress'}
		<Progress />
	{:else if overlay.kind === 'conflict'}
		<Conflict {overlay} />
	{:else if overlay.kind === 'summary'}
		<Summary {overlay} />
	{:else if overlay.kind === 'expert'}
		<ExpertConfirm {overlay} />
	{:else if overlay.kind === 'ftp'}
		<FtpScreen via={overlay.via} />
	{:else if overlay.kind === 'ftpstop'}
		<FtpStop />
	{:else if overlay.kind === 'usb'}
		<UsbScreen />
	{:else if overlay.kind === 'usbstop'}
		<UsbStop />
	{/if}
{/each}
