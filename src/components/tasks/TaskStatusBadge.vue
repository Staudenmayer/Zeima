<script setup lang="ts">
import type { TaskStatus } from '@/bindings'
import { Badge } from '@/components/ui/badge'
import { statusColor } from '@/lib/tasks'

defineProps<{ status: TaskStatus }>()
</script>

<template>
  <Badge variant="outline" class="gap-1.5 font-normal">
    <span class="size-2 shrink-0 rounded-full" :style="{ backgroundColor: statusColor(status) }" />
    {{ $t(`tasks.statuses.${status}`) }}
  </Badge>
</template>
