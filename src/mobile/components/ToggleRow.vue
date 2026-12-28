<!-- A setting with a switch: the whole row is the control. -->
<script setup lang="ts">
const model = defineModel<boolean>({ required: true })
defineProps<{ label: string; hint?: string; disabled?: boolean }>()
</script>

<template>
  <button type="button" role="switch" :aria-checked="model" class="t-toggle" :disabled="disabled" @click="model = !model">
    <span class="min-w-0 flex-1">
      <span class="block font-medium">{{ label }}</span>
      <span v-if="hint" class="t-mut block text-[13px] leading-5">{{ hint }}</span>
    </span>
    <span class="t-switch" aria-hidden="true"><span /></span>
  </button>
</template>

<style scoped>
.t-toggle {
  display: flex;
  width: 100%;
  min-height: 60px;
  align-items: center;
  gap: 12px;
  padding: 8px 0;
  text-align: left;
}
.t-toggle:disabled {
  opacity: 0.45;
}
.t-switch {
  position: relative;
  flex: none;
  width: 52px;
  height: 32px;
  border-radius: 99px;
  background: var(--t-bd);
}
.t-switch span {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 26px;
  height: 26px;
  border-radius: 99px;
  background: #fff;
  box-shadow: 0 1px 3px rgb(0 0 0 / 0.35);
}
[aria-checked='true'] .t-switch {
  background: var(--t-pri);
}
[aria-checked='true'] .t-switch span {
  left: 23px;
}
</style>
