import { injectNotificationManager, type UnknownFileWarningModal } from '@modrinth/ui'
import { nextTick, ref } from 'vue'

import { useAppSettings } from '@/composables/use-app-settings'
import { get as getSettings, set as setSettings } from '@/helpers/settings'

import { createConfirmation } from './create-confirmation'

/**
 * The warning before a file that Modrinth does not know is added as content. It is skipped once the
 * user chose not to be warned again, which is saved with the app settings.
 */
export function useUnknownFileWarning() {
	const appSettings = useAppSettings()
	const { handleError } = injectNotificationManager()
	const modal = ref<InstanceType<typeof UnknownFileWarningModal>>()
	const confirmation = createConfirmation('')

	function confirmInstallation(fileName: string) {
		if (!appSettings.warnOnUnknownModpacks) return Promise.resolve(true)
		const answer = confirmation.ask(fileName)
		void nextTick(() => modal.value?.show())
		return answer
	}

	async function proceed(dontShowAgain: boolean) {
		if (dontShowAgain) {
			appSettings.warnOnUnknownModpacks = false
			try {
				const settings = await getSettings()
				settings.warn_on_unknown_modpacks = false
				await setSettings(settings)
			} catch (failure) {
				handleError(failure instanceof Error ? failure : new Error(String(failure)))
			}
		}
		confirmation.accept()
	}

	return {
		modal,
		fileName: confirmation.content,
		confirmInstallation,
		cancel: confirmation.decline,
		proceed,
	}
}
