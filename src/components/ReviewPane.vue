<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { basicSetup } from "codemirror";
import { MergeView } from "@codemirror/merge";
import { EditorView } from "@codemirror/view";
import type { ReviewChange } from "../lib/api";

const props = defineProps<{
  changes: ReviewChange[];
  selectedId: number | null;
}>();

const emit = defineEmits<{
  select: [id: number];
  accept: [id: number];
  reject: [id: number];
  acceptAll: [];
  rejectAll: [];
}>();

const host = ref<HTMLElement | null>(null);
let view: MergeView | null = null;

function selected(): ReviewChange | null {
  return props.changes.find((change) => change.id === props.selectedId) ?? props.changes[0] ?? null;
}

function render() {
  if (!host.value) return;
  view?.destroy();
  const change = selected();
  if (!change) {
    view = null;
    host.value.replaceChildren();
    return;
  }
  view = new MergeView({
    a: { doc: change.before ?? "", extensions: [basicSetup, EditorView.editable.of(false)] },
    b: { doc: change.after, extensions: [basicSetup, EditorView.editable.of(false)] },
    parent: host.value,
    collapseUnchanged: { margin: 3 },
    highlightChanges: true,
    gutter: true,
  });
}

onMounted(render);
watch(() => [props.changes, props.selectedId], () => nextTick(render), { deep: true });
onBeforeUnmount(() => view?.destroy());
</script>

<template>
  <section class="pane" aria-label="Revue de diff">
    <header class="pane-head">
      <span class="title">Revue</span>
      <span class="muted">{{ changes.length }} fichier(s)</span>
      <span class="spacer" />
      <button :disabled="changes.length === 0" @click="emit('acceptAll')">Tout accepter</button>
      <button class="danger" :disabled="changes.length === 0" @click="emit('rejectAll')">Tout rejeter</button>
    </header>

    <div class="review">
      <div class="review-list">
        <button
          v-for="change in changes"
          :key="change.id"
          :class="['review-item', { active: change.id === (selectedId ?? changes[0]?.id) }]"
          @click="emit('select', change.id)"
        >
          <div>{{ change.path }}</div>
          <div class="kind">{{ change.kind === "create" ? "nouveau" : "modifié" }} · #{{ change.id }}</div>
        </button>
        <p v-if="changes.length === 0" class="muted">Aucun changement en attente.</p>
      </div>

      <div class="review-detail">
        <div v-if="selected()" class="review-actions">
          <strong>{{ selected()!.path }}</strong>
          <span class="spacer" style="flex: 1" />
          <button class="primary" @click="emit('accept', selected()!.id)">Accepter</button>
          <button class="danger" @click="emit('reject', selected()!.id)">Rejeter</button>
        </div>
        <div ref="host" class="merge" />
      </div>
    </div>
  </section>
</template>
