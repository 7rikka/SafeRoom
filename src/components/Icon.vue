<script setup lang="ts">
import { computed } from "vue";
import { ICON_PATHS, type IconName } from "./icon-paths";

const props = withDefaults(defineProps<{ name: IconName; size?: number }>(), {
  size: 16,
});

const body = computed(() => ICON_PATHS[props.name]);
</script>

<template>
  <svg
    class="icon"
    :width="size"
    :height="size"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.7"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
    v-html="body"
  />
</template>

<style scoped>
.icon {
  flex: 0 0 auto;
  display: block;
}
</style>
