<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import type { PaletteAction } from "../lib/types";

const props = defineProps<{ actions: PaletteAction[] }>();
const emit = defineEmits<{ close: [] }>();

const query = ref("");
const index = ref(0);
const input = ref<HTMLInputElement | null>(null);

const filtered = computed(() => {
  const needle = query.value.toLowerCase();
  return props.actions.filter(
    (action) =>
      action.label.toLowerCase().includes(needle) ||
      (action.hint ?? "").toLowerCase().includes(needle),
  );
});

watch(filtered, () => (index.value = 0));
nextTick(() => input.value?.focus());

function run(action: PaletteAction) {
  emit("close");
  void action.run();
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.preventDefault();
    emit("close");
  } else if (event.key === "ArrowDown") {
    event.preventDefault();
    index.value = Math.min(index.value + 1, filtered.value.length - 1);
  } else if (event.key === "ArrowUp") {
    event.preventDefault();
    index.value = Math.max(index.value - 1, 0);
  } else if (event.key === "Enter" && filtered.value[index.value]) {
    event.preventDefault();
    run(filtered.value[index.value]);
  }
}
</script>

<template>
  <div class="palette-backdrop" @mousedown.self="emit('close')">
    <div class="palette" role="dialog" aria-label="Palette de commandes">
      <input
        ref="input"
        v-model="query"
        placeholder="Commande…"
        aria-label="Rechercher une commande"
        @keydown="onKeydown"
      />
      <ul>
        <li v-for="(action, position) in filtered" :key="action.id">
          <button :class="{ active: position === index }" @click="run(action)">
            {{ action.label }}
            <span v-if="action.hint" class="muted">— {{ action.hint }}</span>
          </button>
        </li>
        <li v-if="filtered.length === 0" class="muted" style="padding: 8px">Aucune commande</li>
      </ul>
    </div>
  </div>
</template>
