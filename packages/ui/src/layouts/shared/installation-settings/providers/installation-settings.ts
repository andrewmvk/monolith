import type { Labrinth } from '@modrinth/api-client'
import type { ComputedRef, Ref } from 'vue'

import { createContext } from '#ui/providers/create-context'

import type {
	ContentDiffPreview,
	GameVersionOption,
	InstallationInfoRow,
	InstallationModpackData,
	LoaderVersionEntry,
} from '../types'

export interface InstallationSettingsContext {
	loading: Ref<boolean> | ComputedRef<boolean>
	installationInfo: ComputedRef<InstallationInfoRow[]>
	isLinked: ComputedRef<boolean>
	isBusy: Ref<boolean> | ComputedRef<boolean>
	busyMessage?: Ref<string | null> | ComputedRef<string | null>
	skipNonEssentialWarnings?: Ref<boolean> | ComputedRef<boolean>

	modpack: Ref<InstallationModpackData | null> | ComputedRef<InstallationModpackData | null>

	currentPlatform: ComputedRef<string>
	currentGameVersion: ComputedRef<string>
	currentLoaderVersion: ComputedRef<string>
	requiresInstallation?: Ref<boolean> | ComputedRef<boolean>

	availablePlatforms: string[] | ComputedRef<string[]>

	resolveGameVersions: (loader: string, showSnapshots: boolean) => GameVersionOption[]
	resolveLoaderVersions: (loader: string, gameVersion: string) => LoaderVersionEntry[]
	resolveHasSnapshots: (loader: string) => boolean

	/** Prefetch loader build lists when the user hovers a game version (e.g. Paper/Purpur). */
	onGameVersionHover?: (option: GameVersionOption) => void

	save: (platform: string, gameVersion: string, loaderVersionId: string | null) => Promise<void>
	repair: () => Promise<void>
	reinstallModpack: () => Promise<void>
	swapModpack?: () => Promise<void>
	unlinkModpack: () => Promise<void>

	getCachedModpackVersions: () => Labrinth.Versions.v2.Version[] | null
	fetchModpackVersions: () => Promise<Labrinth.Versions.v2.Version[]>
	getVersionChangelog: (versionId: string) => Promise<Labrinth.Versions.v2.Version | null>
	onModpackVersionConfirm: (version: Labrinth.Versions.v2.Version) => Promise<void>

	updaterModalProps: ComputedRef<{
		isApp: boolean
		currentVersionId: string
		projectIconUrl?: string
		projectName: string
		currentGameVersion: string
		currentLoader: string
	}>

	isServer: boolean
	isApp: boolean

	/** When false, hides change-version and reinstall buttons in linked state (default: true) */
	showModpackVersionActions?: boolean | ComputedRef<boolean>

	/** True when the linked modpack was uploaded as a local file rather than from Modrinth */
	isLocalFile?: boolean | ComputedRef<boolean>

	/** True when an external source controls the linked modpack. */
	isManagedModpack?: boolean | ComputedRef<boolean>
	managedModpackWarning?: ComputedRef<{
		admonitionHeader: string
		changeVersionBody: string
		unlinkBody: string
	}>

	/**
	 * When true, Shift-clicking an action does not skip its confirmation. Use it for hosts whose
	 * actions delete more than the buttons say (default: false).
	 */
	disableShiftShortcut?: boolean
	/** Replaces the text of the warning in the reinstall confirmation. */
	reinstallWarning?: Ref<string | undefined> | ComputedRef<string | undefined>

	repairing?: Ref<boolean>
	reinstalling?: Ref<boolean>

	afterSave?: () => Promise<void>
	closeSettings?: () => void

	lockPlatform?: boolean
	hideLoaderVersion?: boolean

	/**
	 * Whether a platform has a loader version to choose. Defaults to every platform but vanilla.
	 * A platform without one needs no loader version to be valid, and shows no loader version field.
	 */
	platformHasLoaderVersion?: (platform: string) => boolean

	/** Disables the repair action, for platforms it cannot work on. */
	repairDisabled?: Ref<boolean> | ComputedRef<boolean>
	repairDisabledTooltip?: Ref<string | undefined> | ComputedRef<string | undefined>

	/**
	 * Replaces the warning shown under the installation info of an unlinked installation. `null`
	 * hides it.
	 */
	editWarning?: Ref<string | null> | ComputedRef<string | null>

	/** Bulk-disable all addons on the server (used before switching loaders). */
	disableAllContent?: () => Promise<void>

	/**
	 * Disable addons that are incompatible with the target game version.
	 * Fetches version metadata in bulk, disables any addon whose game_versions
	 * doesn't include the target, plus any custom (non-Modrinth) content.
	 */
	disableIncompatibleContent?: (targetGameVersion: string) => Promise<void>

	/**
	 * Save the installation settings without auto-resolving content.
	 * Uses installContent with soft_override instead of applyGameVersionUpdate.
	 */
	saveWithoutAutoFix?: (
		platform: string,
		gameVersion: string,
		loaderVersionId: string | null,
	) => Promise<void>

	previewSave?: (
		platform: string,
		gameVersion: string,
		loaderVersionId: string | null,
		signal?: AbortSignal,
	) => Promise<ContentDiffPreview | null>

	/**
	 * Optional refs for the editing form state. When provided, the composable
	 * uses these instead of creating its own. This lets the wrapper observe
	 * editing state for reactive query dependencies (e.g. paper/purpur builds).
	 */
	editingPlatformRef?: Ref<string>
	editingGameVersionRef?: Ref<string>
}

export const [injectInstallationSettings, provideInstallationSettings] =
	createContext<InstallationSettingsContext>(
		'InstallationSettingsLayout',
		'installationSettingsContext',
	)
