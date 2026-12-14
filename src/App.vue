<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import ChatPane from "./components/ChatPane.vue";
import CommandPalette from "./components/CommandPalette.vue";
import EditorPane from "./components/EditorPane.vue";
import ReviewPane from "./components/ReviewPane.vue";
import SessionList from "./components/SessionList.vue";
import TerminalPane from "./components/TerminalPane.vue";
import {
  api,
  projectFromUrl,
  type EngineEvent,
  type ReviewChange,
  type SessionInfo,
} from "./lib/api";
import type { Approval, ChatMessage, PaletteAction } from "./lib/types";

const MODES = ["ask", "auto-edit", "plan", "yolo"];

const projectRoot = ref("");
const connected = ref(false);
const sessions = ref<SessionInfo[]>([]);
const activeId = ref("");
const readOnly = ref(false);
const busy = ref(false);
const mode = ref("ask");
const messages = ref<ChatMessage[]>([]);
const approvals = ref<Approval[]>([]);
const changes = ref<ReviewChange[]>([]);
const selectedChange = ref<number | null>(null);
const rightTab = ref<"review" | "editor">("review");
const chatVisible = ref(true);
const terminalHidden = ref(false);
const paletteOpen = ref(false);
const helpOpen = ref(false);
const announcement = ref("");
const theme = ref<"dark" | "light">(
  (localStorage.getItem("aplix-theme") as "dark" | "light") ?? "dark",
);

let nextMessageId = 1;
let pendingText = "";
let scheduled = false;
let unlisten: (() => void) | null = null;

const projectName = computed(
  () => projectRoot.value.split("/").filter(Boolean).pop() ?? "projet",
);
const activeSession = computed(() =>
  sessions.value.find((session) => session.id === activeId.value),
);

function pushMessage(message: Omit<ChatMessage, "id">) {
  messages.value.push({ id: nextMessageId++, ...message });
  while (messages.value.length > 1000) messages.value.shift();
}

function flushText() {
  scheduled = false;
  const text = pendingText;
  pendingText = "";
  if (!text) return;
  const last = messages.value[messages.value.length - 1];
  if (last && last.role === "assistant" && last.streaming) {
    last.text += text;
  } else {
    if (last) last.streaming = false;
    pushMessage({ role: "assistant", text, streaming: true });
  }
}

function onDelta(text: string) {
  pendingText += text;
  if (!scheduled) {
    scheduled = true;
    requestAnimationFrame(flushText);
  }
}

function onEvent({ session, event }: { session: string; event: EngineEvent }) {
  if (session !== activeId.value) return;
  switch (event.type) {
    case "delta":
      onDelta(String(event.text ?? ""));
      break;
    case "reasoning":
      break;
    case "tool_start": {
      flushText();
      pushMessage({
        role: "tool",
        text: "",
        tool: {
          callId: String(event.call_id ?? ""),
          name: String(event.name ?? "outil"),
          args: String(event.args_view ?? ""),
          running: true,
        },
      });
      break;
    }
    case "tool_end": {
      flushText();
      const tool = [...messages.value]
        .reverse()
        .find((message) => message.tool?.callId === event.call_id);
      if (tool?.tool) {
        tool.tool.running = false;
        tool.tool.ok = Boolean(event.ok);
        tool.tool.summary = String(event.summary ?? "");
      }
      if (event.name === "write" || event.name === "edit") void refreshReview();
      break;
    }
    case "approval_request":
      approvals.value.push({
        approvalId: String(event.approval_id ?? ""),
        tool: String(event.tool ?? ""),
        kind: String(event.kind ?? "ask"),
        preview: String(event.preview ?? ""),
      });
      break;
    case "turn_end": {
      flushText();
      for (const message of messages.value) message.streaming = false;
      busy.value = false;
      announcement.value = "Tour terminé";
      void refreshSessions();
      void refreshReview();
      break;
    }
    case "error":
      flushText();
      busy.value = false;
      pushMessage({ role: "error", text: String(event.message ?? "erreur") });
      break;
    case "compacted":
      pushMessage({
        role: "info",
        text: `Historique compacté (${event.removed_turns} tours).`,
      });
      break;
  }
}

async function refreshSessions() {
  try {
    const list = await api.sessions(projectRoot.value);
    sessions.value = [...list].sort((a, b) => Number(b.live) - Number(a.live));
    if (activeSession.value) mode.value = activeSession.value.mode ?? mode.value;
  } catch (error) {
    pushMessage({ role: "error", text: String(error) });
  }
}

async function refreshReview() {
  if (!activeId.value) return;
  try {
    changes.value = await api.reviewList(activeId.value);
    if (!changes.value.some((change) => change.id === selectedChange.value)) {
      selectedChange.value = changes.value[0]?.id ?? null;
    }
  } catch {
    // A session without review mode has no queue: that is not an error.
  }
}

async function selectSession(id: string) {
  if (id === activeId.value) return;
  const attached = await api.attach(id);
  readOnly.value = !attached.lease;
  activeId.value = id;
  approvals.value = [];
  messages.value = [];
  changes.value = [];
  selectedChange.value = null;
  await refreshReview();
}

async function createSession(chosenMode: string) {
  const created = await api.create(projectRoot.value, {
    mode: chosenMode,
    review: true,
  });
  await refreshSessions();
  activeId.value = "";
  await selectSession(created.id);
}

async function send(text: string) {
  if (!activeId.value) await createSession(mode.value);
  pushMessage({ role: "user", text });
  busy.value = true;
  announcement.value = "Tour démarré";
  try {
    await api.prompt(activeId.value, text);
  } catch (error) {
    busy.value = false;
    pushMessage({ role: "error", text: String(error) });
  }
}

async function cancel() {
  if (!activeId.value) return;
  await api.cancel(activeId.value);
}

async function approve(approvalId: string, decision: "allow" | "deny" | "always") {
  await api.approve(activeId.value, approvalId, decision);
  approvals.value = approvals.value.filter((item) => item.approvalId !== approvalId);
}

async function acceptChange(changeId: number) {
  await api.reviewAccept(activeId.value, changeId);
  await refreshReview();
}

async function rejectChange(changeId: number) {
  await api.reviewReject(activeId.value, changeId);
  await refreshReview();
}

async function acceptAll() {
  await api.reviewAcceptAll(activeId.value);
  await refreshReview();
}

async function rejectAll() {
  await api.reviewRejectAll(activeId.value);
  await refreshReview();
}

function toggleTheme() {
  theme.value = theme.value === "dark" ? "light" : "dark";
}

watch(theme, (value) => {
  document.documentElement.dataset.theme = value;
  localStorage.setItem("aplix-theme", value);
});

const actions = computed<PaletteAction[]>(() => [
  {
    id: "new-session",
    label: "Nouvelle session",
    hint: mode.value,
    run: () => createSession(mode.value),
  },
  {
    id: "new-window",
    label: "Nouvelle fenêtre / projet",
    run: () => {
      const path = window.prompt("Chemin du projet", projectRoot.value);
      if (path) void api.openProject(path);
    },
  },
  { id: "theme", label: "Basculer le thème", run: () => toggleTheme() },
  {
    id: "chat",
    label: "Afficher/masquer le chat",
    hint: "⌘⇧D",
    run: () => {
      chatVisible.value = !chatVisible.value;
    },
  },
  {
    id: "terminal",
    label: "Afficher/masquer le terminal",
    hint: "⌘`",
    run: () => {
      terminalHidden.value = !terminalHidden.value;
    },
  },
  {
    id: "review",
    label: "Aller à la revue de diff",
    run: () => {
      rightTab.value = "review";
    },
  },
  {
    id: "editor",
    label: "Aller à l'éditeur",
    hint: "⌘P",
    run: () => {
      rightTab.value = "editor";
    },
  },
  { id: "accept-all", label: "Accepter tous les changements", run: acceptAll },
  { id: "reject-all", label: "Rejeter tous les changements", run: rejectAll },
  { id: "cancel", label: "Annuler le tour", hint: "Esc", run: cancel },
  {
    id: "help",
    label: "Aide des raccourcis",
    hint: "F1",
    run: () => {
      helpOpen.value = true;
    },
  },
]);

function onKeydown(event: KeyboardEvent) {
  const mod = event.metaKey || event.ctrlKey;
  const key = event.key.toLowerCase();
  if (mod && key === "k") {
    event.preventDefault();
    paletteOpen.value = !paletteOpen.value;
  } else if (mod && key === "p") {
    event.preventDefault();
    rightTab.value = "editor";
  } else if (mod && event.shiftKey && key === "d") {
    event.preventDefault();
    chatVisible.value = !chatVisible.value;
  } else if (mod && event.key === "`") {
    event.preventDefault();
    terminalHidden.value = !terminalHidden.value;
  } else if (event.key === "F1") {
    event.preventDefault();
    helpOpen.value = true;
  } else if (event.key === "Escape") {
    if (paletteOpen.value) paletteOpen.value = false;
    else if (helpOpen.value) helpOpen.value = false;
    else if (busy.value) void cancel();
  }
}

onMounted(async () => {
  document.documentElement.dataset.theme = theme.value;
  window.addEventListener("keydown", onKeydown);
  unlisten = await api.onEvent(onEvent);
  try {
    projectRoot.value = projectFromUrl() || (await api.projectDir());
    connected.value = (await api.status()).connected;
    document.title = `Aplix Code · ${projectName.value}`;
    await refreshSessions();
    if (sessions.value.length > 0) {
      await selectSession(sessions.value[0].id);
    } else {
      await createSession(mode.value);
    }
  } catch (error) {
    pushMessage({ role: "error", text: String(error) });
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeydown);
  unlisten?.();
});
</script>

<template>
  <div class="layout">
    <header class="topbar">
      <span class="project">{{ projectName }}</span>
      <span class="muted">{{ projectRoot }}</span>
      <span class="spacer" />
      <span class="pill" :title="connected ? 'daemon connecté' : 'daemon injoignable'">
        <span :class="['dot', { ok: connected }]" style="display: inline-block; margin-right: 4px" />
        {{ activeSession?.live ? "session vivante" : "session" }}
      </span>
      <span v-if="readOnly" class="pill" style="color: var(--warn)">lecture seule</span>
      <span class="pill">{{ mode }}</span>
      <span class="pill">{{ activeSession?.model ?? "—" }}</span>
      <button @click="rightTab = 'review'" :class="{ primary: rightTab === 'review' }">Revue</button>
      <button @click="rightTab = 'editor'" :class="{ primary: rightTab === 'editor' }">Éditeur</button>
      <button title="Thème" @click="toggleTheme">{{ theme === "dark" ? "☀" : "☾" }}</button>
      <button title="Aide (F1)" @click="helpOpen = true">?</button>
    </header>

    <div class="workspace">
      <div :class="['panes', { 'chat-hidden': !chatVisible }]">
        <SessionList
          :sessions="sessions"
          :active="activeId"
          :modes="MODES"
          :mode="mode"
          @select="selectSession"
          @create="createSession"
          @new-window="actions.find((action) => action.id === 'new-window')?.run()"
        />

        <ChatPane
          v-if="chatVisible"
          :messages="messages"
          :busy="busy"
          :approvals="approvals"
          :read-only="readOnly"
          @send="send"
          @cancel="cancel"
          @approve="approve"
        />

        <ReviewPane
          v-if="rightTab === 'review'"
          :changes="changes"
          :selected-id="selectedChange"
          @select="selectedChange = $event"
          @accept="acceptChange"
          @reject="rejectChange"
          @accept-all="acceptAll"
          @reject-all="rejectAll"
        />
        <EditorPane v-else :root="projectRoot" />
      </div>

      <TerminalPane :cwd="projectRoot" :hidden="terminalHidden" />
    </div>

    <CommandPalette v-if="paletteOpen" :actions="actions" @close="paletteOpen = false" />

    <div v-if="helpOpen" class="palette-backdrop" @mousedown.self="helpOpen = false">
      <div class="palette help" role="dialog" aria-label="Raccourcis">
        <div class="pane-head">
          <span class="title">Raccourcis</span>
          <span class="spacer" />
          <button @click="helpOpen = false">Fermer</button>
        </div>
        <div style="padding: 8px">
          <table>
            <tr><td>⌘K</td><td>Palette de commandes</td></tr>
            <tr><td>⌘↵</td><td>Envoyer</td></tr>
            <tr><td>Esc</td><td>Annuler le tour / fermer</td></tr>
            <tr><td>⌘P</td><td>Éditeur</td></tr>
            <tr><td>⌘⇧D</td><td>Chat on/off</td></tr>
            <tr><td>⌘`</td><td>Terminal on/off</td></tr>
            <tr><td>F1</td><td>Cette aide</td></tr>
          </table>
        </div>
      </div>
    </div>

    <p class="sr-only" aria-live="polite">{{ announcement }}</p>
  </div>
</template>
