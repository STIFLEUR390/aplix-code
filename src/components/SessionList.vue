<script setup lang="ts">
import { ref } from "vue";
import type { SessionInfo } from "../lib/api";

const props = defineProps<{
  sessions: SessionInfo[];
  active: string;
  modes: string[];
  mode: string;
}>();

const emit = defineEmits<{
  select: [id: string];
  create: [mode: string];
  newWindow: [];
}>();

const chosenMode = ref(props.mode);
</script>

<template>
  <section class="pane" aria-label="Sessions">
    <header class="pane-head">
      <span class="title">Sessions</span>
      <span class="spacer" />
      <button title="Nouvelle fenêtre" aria-label="Nouvelle fenêtre" @click="emit('newWindow')">⧉</button>
    </header>

    <div class="sessions">
      <button
        v-for="session in sessions"
        :key="session.id"
        :class="['session', { active: session.id === active }]"
        @click="emit('select', session.id)"
      >
        <div>{{ session.id }}</div>
        <div class="meta">
          {{ session.live ? "vivante" : "historique" }} · {{ session.turns }} tours
          <span v-if="session.busy" class="busy">· en cours</span>
        </div>
      </button>

      <div style="display: flex; gap: 4px; margin-top: 8px">
        <select v-model="chosenMode" aria-label="Mode de permission" style="flex: 1">
          <option v-for="mode in modes" :key="mode" :value="mode">{{ mode }}</option>
        </select>
        <button class="primary" title="Nouvelle session" @click="emit('create', chosenMode)">+</button>
      </div>
    </div>
  </section>
</template>
