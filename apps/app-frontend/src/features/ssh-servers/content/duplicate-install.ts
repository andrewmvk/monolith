import { ref } from 'vue'

interface PendingDuplicateInstall {
	/** The files that look already installed, with where the installed copy came from. */
	items: string
	resolve: (confirmed: boolean) => void
}

export const pendingDuplicateInstall = ref<PendingDuplicateInstall | null>(null)

/**
 * Asks whether to install content that a file already on the server looks to be the same mod as.
 * The prompt is shown by `DuplicateInstallPrompt`, which the app mounts once.
 */
export function confirmDuplicateInstall(items: string): Promise<boolean> {
	pendingDuplicateInstall.value?.resolve(false)
	return new Promise<boolean>((resolve) => {
		pendingDuplicateInstall.value = { items, resolve }
	})
}
