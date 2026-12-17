<template>
	<div class="flex flex-col gap-2">
		<label :for="id" class="m-0 text-base font-medium text-contrast">{{ label }}</label>
		<slot :input="inputProps" />
		<p v-if="error" :id="`${id}-error`" class="m-0 text-red">{{ error }}</p>
		<p v-if="help" :id="`${id}-help`" class="m-0 text-sm text-secondary">{{ help }}</p>
	</div>
</template>

<script setup lang="ts">
import { computed } from 'vue'

import { injectSshServerForm } from '../server-form'

const props = defineProps<{
	id: string
	label: string
	error?: string
	help?: string
}>()

const form = injectSshServerForm()

const inputProps = computed(() => ({
	id: props.id,
	disabled: form.submitting.value,
	error: Boolean(props.error),
	'aria-describedby':
		[props.error && `${props.id}-error`, props.help && `${props.id}-help`]
			.filter(Boolean)
			.join(' ') || undefined,
}))
</script>
