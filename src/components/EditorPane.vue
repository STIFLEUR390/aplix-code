<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { basicSetup } from "codemirror";
import { javascript } from "@codemirror/lang-javascript";
import { EditorView, keymap } from "@codemirror/view";
import { api } from "../lib/api";

const props = defineProps<{ root: string }>();

const path = ref("README.md");
const status = ref("");
const host = ref<HTMLElement | null>(null);
let view: EditorView | null = null;

function mount(content: string) {
  if (!host.value) return;
  view?.destroy();
  view = new EditorView({
    doc: content,
    parent: host.value,
    extensions: [
      basicSetup,
      javascript(),
      keymap.of([
        {
          key: "Mod-s",
          run: () => {
            void save();
            return true;
          },
        },
      ]),
    ],
  });
}

async function load() {
  if (!props.root) return;
  try {
    const content = await api.readFile(props.root, path.value);
    mount(content);
    status.value = `${path.value} chargé`;
  } catch (error) {
    status.value = String(error);
  }
}

async function save() {
  if (!view || !props.root) return;
  try {
    await api.saveFile(props.root, path.value, view.state.doc.toString());
    status.value = `${path.value} enregistré`;
  } catch (error) {
    status.value = String(error);
  }
}

onMounted(() => mount(""));
watch(() => props.root, () => nextTick(load));
onBeforeUnmount(() => view?.destroy());
</script>

<template>
  <section class="pane editor" aria-label="Éditeur">
    <header class="pane-head">
      <span class="title">Éditeur</span>
      <input v-model="path" aria-label="Chemin du fichier" style="flex: 1" />
      <button @click="load">Ouvrir</button>
      <button class="primary" @click="save">Enregistrer</button>
    </header>
    <div ref="host" class="editor" />
    <footer class="pane-head"><span class="muted">{{ status }}</span></footer>
  </section>
</template>
