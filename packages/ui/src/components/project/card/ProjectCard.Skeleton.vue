<script setup lang="ts">
import './project-card-layout.css'

import { Skeleton } from '../../base'

withDefaults(
	defineProps<{
		layout?: 'list' | 'grid'
	}>(),
	{ layout: 'list' },
)
</script>

<template>
	<div class="w-full" role="presentation" aria-hidden="true">
		<div class="project-card-surface">
			<Skeleton shape="square" class="project-card-media" />
			<div class="project-card-body">
				<div class="project-card-text">
					<div class="project-card-title-row">
						<Skeleton class="h-4 w-40 max-w-full !rounded" />
						<Skeleton class="h-3.5 w-16 shrink-[4] !rounded" />
					</div>
					<div class="project-card-summary flex flex-col">
						<div class="flex h-5 items-center">
							<Skeleton class="h-3.5 w-full !rounded" />
						</div>
						<div class="flex h-5 items-center">
							<Skeleton class="h-3.5 w-2/3 !rounded" />
						</div>
					</div>
				</div>
				<div class="project-card-footer">
					<div class="project-card-tags">
						<Skeleton class="h-5 w-16 !rounded-md" />
						<Skeleton class="h-5 w-20 !rounded-md" />
						<Skeleton class="h-5 w-14 !rounded-md" />
					</div>
					<div class="project-card-stats">
						<Skeleton class="h-3.5 w-10 !rounded" />
						<Skeleton class="h-3.5 w-8 !rounded" />
						<Skeleton v-if="layout === 'list'" class="h-3.5 w-20 !rounded" />
					</div>
				</div>
			</div>
		</div>
	</div>
</template>
