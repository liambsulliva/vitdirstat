export const FIRST_VERSION = '1.0.0';
export const NEXT_VERSION = '1.0.1';
export const DAEMON_BYTES = 2_163_708;
export const COMPANION_URL = 'http://192.168.4.37:8080'; // placeholder, tailvita picks the port
export const COMPANION_FILES_MISSING = "VitaCompanion's two files are missing from ur0:tai.";

export type TailnetGoal = 'ftp' | 'settings' | 'companion' | 'share' | 'setup';
export type TailnetAction = 'update' | 'signin' | 'signout' | 'remove';
export type AskAction = 'companion' | 'setup' | 'restart' | 'update' | 'signout' | 'remove';
export type SetupFailure = 'none' | 'download' | 'hash' | 'install' | 'start';

export type SetupStage =
	| { state: 'confirm' }
	| { state: 'downloading'; done: number }
	| { state: 'installing' }
	| { state: 'starting' }
	| { state: 'signin' }
	| { state: 'failed'; title: string; reason: string };

export const SETUP_FAILED: Record<
	Exclude<SetupFailure, 'none'>,
	{ title: string; reason: string }
> = {
	download: { title: "Tailvita-MCP didn't download", reason: "GitHub didn't answer." },
	hash: { title: "Tailvita-MCP didn't download", reason: 'The file arrived damaged.' },
	install: {
		title: "Tailvita-MCP didn't install",
		reason: 'The promoter refused it with error 0x80870004.'
	},
	start: { title: "Tailvita-MCP didn't start", reason: 'Restart the Vita, then try again.' }
};
