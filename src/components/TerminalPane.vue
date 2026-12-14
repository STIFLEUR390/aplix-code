<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { api } from "../lib/api";

const props = defineProps<{ cwd: string; hidden: boolean }>();

const host = ref<HTMLElement | null>(null);
let terminal: Terminal | null = null;
let fit: FitAddon | null = null;
let unlisten: (() => void) | null = null;
let resize: ResizeObserver | null = null;

async function start() {
  if (!terminal || !props.cwd) return;
  fit?.fit();
  await api.terminalStart(props.cwd, terminal.rows, terminal.cols);
}

onMounted(async () => {
  terminal = new Terminal({
    fontFamily: "ui-monospace, Menlo, monospace",
    fontSize: 12,
    theme: { background: "#000000" },
    convertEol: true,
  });
  fit = new FitAddon();
  terminal.loadAddon(fit);
  if (host.value) {
    terminal.open(host.value);
    fit.fit();
  }
  terminal.onData((data) => void api.terminalWrite(data));
  unlisten = await api.onTerminal((bytes) => terminal?.write(bytes));
  resize = new ResizeObserver(() => {
    if (!terminal) return;
    fit?.fit();
    void api.terminalResize(terminal.rows, terminal.cols);
  });
  if (host.value) resize.observe(host.value);
  await start();
});

watch(
  () => props.cwd,
  () => {
    void start();
  },
);

watch(
  () => props.hidden,
  (hidden) => {
    if (hidden) return;
    requestAnimationFrame(() => {
      fit?.fit();
      terminal?.focus();
    });
  },
);

onBeforeUnmount(() => {
  unlisten?.();
  resize?.disconnect();
  terminal?.dispose();
});
</script>

<template>
  <div ref="host" :class="['terminal', { hidden }]" aria-label="Terminal" />
</template>
