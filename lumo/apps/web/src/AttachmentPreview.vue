<script lang="ts">
import type { InjectionKey } from "vue";
import type { ProjectFile } from "@lumo/client-runtime";
export const previewKey: InjectionKey<(file: ProjectFile) => Promise<Blob>> =
  Symbol("attachmentPreview");
</script>
<script setup lang="ts">
import { inject, ref, onUnmounted } from "vue";
const props = defineProps<{ file: ProjectFile }>();
const preview = inject(previewKey);
const open = ref(false),
  image = ref(""),
  text = ref(""),
  error = ref(""),
  busy = ref(false);
let generation = 0;
function close() {
  generation++;
  open.value = false;
  busy.value = false;
  text.value = "";
  error.value = "";
  if (image.value) URL.revokeObjectURL(image.value);
  image.value = "";
}
onUnmounted(close);
async function toggle() {
  if (open.value) return close();
  if (!preview) return;
  const current = ++generation;
  open.value = busy.value = true;
  try {
    const blob = await preview(props.file);
    if (blob.type === "text/plain") {
      const content = await blob.text();
      if (generation === current) text.value = content;
    } else if (generation === current) image.value = URL.createObjectURL(blob);
  } catch (e) {
    if (generation === current)
      error.value = e instanceof Error ? e.message : "暂时无法预览，请重试";
  } finally {
    if (generation === current) busy.value = false;
  }
}
</script>
<template>
  <button v-if="preview" type="button" :aria-expanded="open" @click="toggle">
    {{ open ? "收起预览" : file.attachment?.skill ? "预览技能" : "预览附件" }}
  </button>
  <div v-if="open" :class="$style.preview">
    <span v-if="busy">读取中…</span
    ><span v-else-if="error" role="alert">{{ error }}</span
    ><img
      v-else-if="image"
      :src="image"
      :alt="file.path"
      @error="error = '无法显示图片'"
    />
    <pre v-else>{{ text }}</pre>
  </div>
</template>
<style module>
.preview {
  margin-top: 8px;
  max-height: 22rem;
  overflow: auto;
}
.preview img {
  display: block;
  max-width: 100%;
  max-height: 21rem;
  object-fit: contain;
}
.preview pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  margin: 0;
}
</style>
