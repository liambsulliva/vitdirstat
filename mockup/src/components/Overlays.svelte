<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Ask from './Ask.svelte';
	import ConfirmDelete from './ConfirmDelete.svelte';
	import Destination from './Destination.svelte';
	import Details from './Details.svelte';
	import ExpertConfirm from './ExpertConfirm.svelte';
	import ExtractHere from './ExtractHere.svelte';
	import FtpScreen from './FtpScreen.svelte';
	import InstallConfirm from './InstallConfirm.svelte';
	import LinkCode from './LinkCode.svelte';
	import NameDialog from './NameDialog.svelte';
	import Notice from './Notice.svelte';
	import Progress from './Progress.svelte';
	import Reclassify from './Reclassify.svelte';
	import Settings from './Settings.svelte';
	import SfoViewer from './SfoViewer.svelte';
	import StartMenu from './StartMenu.svelte';
	import Summary from './Summary.svelte';
	import TailnetManage from './TailnetManage.svelte';
	import TailnetSetup from './TailnetSetup.svelte';
	import Uninstall from './Uninstall.svelte';
	import FtpStop from './FtpStop.svelte';
	import UsbScreen from './UsbScreen.svelte';
	import UsbStop from './UsbStop.svelte';
</script>

<!-- One modal at a time for a file operation: the picker hides while its
     New folder name is typed, and a name conflict shows inside progress. -->
{#each app.overlays as overlay, i (i)}
	{@const next = app.overlays[i + 1]}
	{#if overlay.kind === 'dest' && next?.kind === 'name'}
		<!-- under the name modal -->
	{:else if overlay.kind === 'conflict'}
		<!-- inside the progress modal -->
	{:else}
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
			<ExtractHere {overlay} />
		{:else if overlay.kind === 'install'}
			<InstallConfirm {overlay} />
		{:else if overlay.kind === 'sfo'}
			<SfoViewer {overlay} />
		{:else if overlay.kind === 'progress'}
			<Progress />
		{:else if overlay.kind === 'summary'}
			<Summary {overlay} />
		{:else if overlay.kind === 'expert'}
			<ExpertConfirm {overlay} />
		{:else if overlay.kind === 'ftp'}
			<FtpScreen via={overlay.via} />
		{:else if overlay.kind === 'ftpstop'}
			<FtpStop />
		{:else if overlay.kind === 'tailnet'}
			<TailnetSetup {overlay} />
		{:else if overlay.kind === 'tailnetmanage'}
			<TailnetManage {overlay} />
		{:else if overlay.kind === 'ask'}
			<Ask {overlay} />
		{:else if overlay.kind === 'link'}
			<LinkCode {overlay} />
		{:else if overlay.kind === 'usb'}
			<UsbScreen />
		{:else if overlay.kind === 'usbstop'}
			<UsbStop />
		{/if}
	{/if}
{/each}
