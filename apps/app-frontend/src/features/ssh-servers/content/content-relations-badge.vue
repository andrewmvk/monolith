<template>
	<ContentRelationPill
		v-if="relations.requiredBy.length > 0"
		direction="requiredBy"
		:icon="LayersIcon"
		:entries="relations.requiredBy"
		@reveal="(path) => emit('reveal', path)"
	/>
	<ContentRelationPill
		v-if="relations.requires.length > 0"
		direction="requires"
		:icon="PackageIcon"
		:entries="relations.requires"
		@reveal="(path) => emit('reveal', path)"
	/>
</template>

<script setup lang="ts">
import { LayersIcon, PackageIcon } from '@modrinth/assets'

import ContentRelationPill from './content-relation-pill.vue'
import type { ContentRelationEntries } from './content-relations'

defineProps<{
	relations: ContentRelationEntries
}>()

const emit = defineEmits<{
	reveal: [path: string]
}>()
</script>
