<script setup lang="ts">
import Avatar from '../Avatar.vue'
import Skeleton from '../Skeleton.vue'

withDefaults(
	defineProps<{
		/** The size of the leading icon. Pass `null` for a header without one. */
		avatarSize?: string | null
		metadata?: boolean
		actions?: boolean
		divider?: boolean
	}>(),
	{ avatarSize: '96px', metadata: true, actions: true, divider: true },
)
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="flex flex-col gap-2 pb-4"
		:class="divider ? 'border-0 border-b border-solid border-divider' : ''"
	>
		<div class="flex flex-wrap items-start gap-4 max-md:flex-col">
			<div class="flex min-w-0 flex-1 gap-4">
				<Avatar v-if="avatarSize" skeleton :size="avatarSize" />
				<div class="flex min-w-0 flex-1 flex-col justify-center gap-2">
					<div class="flex flex-col justify-center gap-1.5">
						<Skeleton class="h-6 w-56 max-w-full" />
						<Skeleton class="h-4 w-full max-w-[44rem]" />
						<Skeleton class="h-4 w-2/3 max-w-[30rem]" />
					</div>
					<div v-if="metadata" class="flex items-center gap-3 max-md:hidden">
						<Skeleton class="h-5 w-20" />
						<Skeleton class="h-5 w-16" />
						<Skeleton shape="pill" class="h-6 w-16 !rounded-md" />
						<Skeleton shape="pill" class="h-6 w-20 !rounded-md" />
					</div>
				</div>
			</div>
			<div v-if="actions" class="flex items-center gap-2">
				<Skeleton class="h-12 w-28" />
				<Skeleton shape="circle" class="size-12" />
			</div>
		</div>
	</div>
</template>
