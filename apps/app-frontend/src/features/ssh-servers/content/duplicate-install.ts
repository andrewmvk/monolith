import { nextTick, ref } from 'vue'

import { createConfirmation } from '@/shared/composables/create-confirmation'

/** The files that look already installed, with where the installed copy came from. */
const confirmation = createConfirmation('')

/** Bumped for each question, which tells the prompt to show itself. */
const asked = ref(0)

/**
 * Asks whether to install content that a file already on the server looks to be the same mod as.
 * The prompt is shown by `DuplicateInstallPrompt`, which the app mounts once.
 */
export function confirmDuplicateInstall(items: string): Promise<boolean> {
	const answer = confirmation.ask(items)
	void nextTick(() => {
		asked.value += 1
	})
	return answer
}

export const duplicateInstall = {
	items: confirmation.content,
	asked,
	accept: confirmation.accept,
	decline: confirmation.decline,
}
