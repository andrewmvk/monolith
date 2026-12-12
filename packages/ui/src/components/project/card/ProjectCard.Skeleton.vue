<script setup lang="ts">
import './project-card-layout.css'

import { Avatar, Skeleton } from '../../base'
import { projectCardSurface } from './project-card-styles'

withDefaults(
	defineProps<{
		layout?: 'list' | 'grid'
	}>(),
	{ layout: 'list' },
)
</script>

<template>
	<div class="w-full" role="presentation" aria-hidden="true">
		<div v-if="layout === 'grid'" :class="[projectCardSurface, 'flex flex-col']">
			<Skeleton shape="square" class="aspect-[2/1] w-full !rounded-none" />
			<div class="p-4 flex flex-col gap-3 grow">
				<div class="flex gap-3">
					<Avatar skeleton size="96px" class="project-card__icon" no-shadow />
					<div class="flex flex-col gap-2 w-full">
						<Skeleton class="h-[18px] w-2/5" />
						<Skeleton class="h-4 w-full" />
						<Skeleton class="h-4 w-3/4" />
					</div>
				</div>
				<div class="mt-auto flex flex-col gap-3">
					<div class="flex items-center gap-1">
						<Skeleton shape="pill" class="h-6 w-16" />
						<Skeleton shape="pill" class="h-6 w-20" />
						<Skeleton shape="pill" class="h-6 w-14" />
					</div>
					<div class="flex items-center gap-3">
						<Skeleton class="h-5 w-16" />
						<Skeleton class="h-5 w-12" />
					</div>
				</div>
			</div>
		</div>
		<div v-else :class="[projectCardSurface, 'p-4 grid grid-project-card-list gap-x-3 gap-y-2']">
			<Avatar
				skeleton
				size="100px"
				class="project-card__icon grid-project-card-list__icon"
				no-shadow
			/>
			<div class="flex flex-col gap-2 grid-project-card-list__info">
				<div class="flex gap-2 items-center">
					<Skeleton class="h-5 w-48 max-w-full" />
					<Skeleton class="h-4 w-20" />
				</div>
				<Skeleton class="h-4 w-full" />
				<Skeleton class="h-4 w-2/3" />
			</div>
			<div class="flex flex-col gap-3 items-end shrink-0 ml-auto grid-project-card-list__stats">
				<div class="flex items-center gap-3">
					<Skeleton class="h-5 w-16" />
					<Skeleton class="h-5 w-12" />
				</div>
				<Skeleton class="h-4 w-24" />
			</div>
			<div class="mt-auto flex items-center gap-1 grid-project-card-list__tags">
				<Skeleton shape="pill" class="h-6 w-16" />
				<Skeleton shape="pill" class="h-6 w-20" />
				<Skeleton shape="pill" class="h-6 w-14" />
				<Skeleton shape="pill" class="h-6 w-16" />
			</div>
		</div>
	</div>
</template>
