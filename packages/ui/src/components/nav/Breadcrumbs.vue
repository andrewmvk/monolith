<template>
	<nav class="breadcrumbs">
		<template v-for="(link, index) in linkStack" :key="index">
			<RouterLink
				:to="link.href"
				class="breadcrumb flex items-center gap-1 rounded-lg px-2 text-secondary no-underline transition-colors hover:bg-surface-3 hover:text-contrast focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow"
				:class="{ trim: link.allowTrimming ? link.allowTrimming : false }"
			>
				{{ link.label }}
			</RouterLink>
			<ChevronRightIcon class="text-secondary" />
		</template>
		<span class="breadcrumb px-2 font-medium text-contrast">{{ currentTitle }}</span>
	</nav>
</template>

<script setup>
import { ChevronRightIcon } from '@modrinth/assets'

defineProps({
	linkStack: {
		type: Array,
		default: () => [],
	},
	currentTitle: {
		type: String,
		required: true,
	},
})
</script>

<style lang="scss" scoped>
.breadcrumbs {
	display: flex;
	margin-bottom: var(--gap-lg);
	align-items: center;
	flex-wrap: wrap;

	svg {
		width: 1.25rem;
		height: 1.25rem;
	}

	a.breadcrumb {
		padding-block: var(--gap-xs);
		&.trim {
			text-overflow: ellipsis;
			white-space: nowrap;
		}
	}
}
</style>
