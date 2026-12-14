<template>
	<div>
		<div :style="colorClasses" class="radial-header relative" v-bind="$attrs">
			<slot />
		</div>
		<div class="radial-header-divider" />
	</div>
</template>
<script setup lang="ts">
import { computed } from 'vue'

defineOptions({
	inheritAttrs: false,
})

const props = withDefaults(
	defineProps<{
		color?: 'brand' | 'red' | 'orange' | 'green' | 'blue' | 'purple' | 'gray'
	}>(),
	{
		color: 'brand',
	},
)

const colorClasses = computed(
	() =>
		`--_radial-bg: var(--color-${props.color}-highlight);--_radial-border: var(--color-${props.color});`,
)
</script>
<style scoped>
.radial-header {
	background-color: var(--_radial-bg);
	position: relative;
}
</style>
