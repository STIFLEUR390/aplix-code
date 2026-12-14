<script setup lang="ts">
import { computed, ref } from "vue";
import type { Approval, ChatMessage } from "../lib/types";

const props = defineProps<{
  messages: ChatMessage[];
  busy: boolean;
  approvals: Approval[];
  readOnly: boolean;
}>();

const emit = defineEmits<{
  send: [text: string];
  cancel: [];
  approve: [approvalId: string, decision: "allow" | "deny" | "always"];
}>();

const draft = ref("");
const scroll = ref<HTMLElement | null>(null);
const showAll = ref(false);

const visible = computed(() =>
  showAll.value ? props.messages : props.messages.slice(-200),
);

function send() {
  const text = draft.value.trim();
  if (!text || props.busy || props.readOnly) return;
  draft.value = "";
  emit("send", text);
  requestAnimationFrame(() => scroll.value?.scrollTo({ top: scroll.value.scrollHeight }));
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
    event.preventDefault();
    send();
  }
}

function onScroll() {
  const element = scroll.value;
  if (!element) return;
  if (element.scrollHeight - element.scrollTop - element.clientHeight < 80) {
    requestAnimationFrame(() => element.scrollTo({ top: element.scrollHeight }));
  }
}
</script>

<template>
  <section class="pane chat" aria-label="Conversation">
    <header class="pane-head">
      <span class="title">Chat</span>
      <span v-if="busy" class="muted">tour en cours</span>
      <span class="spacer" />
      <button v-if="busy" class="danger" @click="emit('cancel')">Annuler (Esc)</button>
    </header>

    <div ref="scroll" class="messages" role="log" aria-live="polite" aria-relevant="additions" @scroll="onScroll">
      <button v-if="!showAll && messages.length > 200" class="muted" @click="showAll = true">
        Afficher les {{ messages.length }} messages
      </button>

      <div v-for="message in visible" :key="message.id" :class="['message', message.role, { streaming: message.streaming }]">
        <template v-if="message.role === 'tool' && message.tool">
          <span>{{ message.tool.running ? "●" : message.tool.ok ? "✓" : "✗" }}</span>
          <strong>&nbsp;{{ message.tool.name }}</strong>
          <span class="muted">&nbsp;{{ message.tool.args }}</span>
          <div v-if="message.tool.summary" class="muted">{{ message.tool.summary }}</div>
        </template>
        <template v-else>{{ message.text }}</template>
      </div>

      <div v-for="approval in approvals" :key="approval.approvalId" class="approval">
        <strong>{{ approval.tool }}</strong>
        <span class="muted"> — permission ({{ approval.kind }})</span>
        <pre>{{ approval.preview }}</pre>
        <div class="actions">
          <button class="primary" @click="emit('approve', approval.approvalId, 'allow')">Autoriser</button>
          <button @click="emit('approve', approval.approvalId, 'always')">Toujours</button>
          <button class="danger" @click="emit('approve', approval.approvalId, 'deny')">Refuser</button>
        </div>
      </div>

      <div v-if="props.messages.length === 0 && approvals.length === 0" class="muted">
        Décrivez une tâche. ⌘↵ envoie, ⌘K ouvre la palette.
      </div>
    </div>

    <div class="composer">
      <textarea
        v-model="draft"
        :disabled="readOnly"
        placeholder="Demander une modification…"
        aria-label="Message"
        @keydown="onKeydown"
      />
      <button class="primary" :disabled="busy || readOnly || !draft.trim()" @click="send">Envoyer</button>
      <span class="hint">⌘↵</span>
    </div>
  </section>
</template>
