<template>
	<div
		class="pointer-events-auto flex min-w-0 flex-1 flex-col gap-1"
		@click.stop
		@contextmenu.stop
		@keydown.stop
		@pointerdown.stop
	>
		<Input
			ref="input"
			v-model="name"
			size="small"
			:error="!!error"
			:readonly="pending"
			:placeholder="formatMessage(type === 'directory' ? messages.folderName : messages.fileName)"
			:aria-label="formatMessage(fileValidationMessages.nameLabel)"
			autocomplete="off"
			:spellcheck="false"
			wrapper-class="w-full max-w-md"
			@keydown.enter.prevent="submit"
			@keydown.esc.prevent="emit('cancel')"
			@input="emit('input')"
			@blur="handleBlur"
		/>
		<span v-if="error" role="alert" class="text-sm text-red">{{ error }}</span>
	</div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'

import Input from '#ui/components/base/inputs/Input.vue'
import { defineMessages, useVIntl } from '#ui/composables/i18n'

import { fileValidationMessages } from './modals/file-validation-messages'

const FOCUS_DELAY_MS = 100

const { formatMessage } = useVIntl()

const messages = defineMessages({
	fileName: {
		id: 'files.name-editor.file-name',
		defaultMessage: 'File name, e.g. config.yml',
	},
	folderName: {
		id: 'files.name-editor.folder-name',
		defaultMessage: 'Folder name',
	},
})

const props = defineProps<{
	initialName: string
	type: 'file' | 'directory' | 'symlink'
	error?: string
	pending?: boolean
}>()

const emit = defineEmits<{
	submit: [name: string]
	cancel: []
	input: []
}>()

const name = ref(props.initialName)
const input = ref<InstanceType<typeof Input>>()

function submit(event: KeyboardEvent) {
	if (event.isComposing) return
	emit('submit', name.value)
}

function handleBlur() {
	if (!props.pending) emit('cancel')
}

/**
 * Focus is delayed so the menu that started the edit finishes returning focus to its trigger first,
 * which would otherwise blur the input and cancel the edit.
 */
onMounted(() => {
	setTimeout(() => {
		input.value?.focus()
		const extensionStart = name.value.lastIndexOf('.')
		if (props.type === 'file' && extensionStart > 0) {
			input.value?.setSelectionRange(0, extensionStart)
		} else {
			input.value?.select()
		}
	}, FOCUS_DELAY_MS)
})
</script>
