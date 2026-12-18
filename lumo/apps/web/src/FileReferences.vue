<script setup lang="ts">
import AttachmentPreview from "./AttachmentPreview.vue";
import type { ProjectFile } from "@lumo/client-runtime";
defineProps<{
  files?: ProjectFile[] | null;
  editable?: boolean;
  disabled?: boolean;
}>();
const emit = defineEmits<{ remove: [number] }>();
</script>
<template>
  <ul v-if="files?.length" :class="$style.files" aria-label="项目文件引用">
    <li v-for="(file, i) in files" :key="file.version + i">
      <div>
        <bdi v-if="file.diff?.previous">{{ file.diff.previous }} → </bdi
        ><bdi v-if="file.attachment?.skill"
          >单次技能 · {{ file.attachment.skill.name }} ·
          {{ file.attachment.skill.source }}</bdi
        ><bdi v-else>{{ file.path }}</bdi>
        <strong v-if="file.diff">
          · {{ file.diff.staged ? "已暂存" : "未暂存" }} ·
          {{ file.diff.old ? "旧侧" : "新侧" }}第 {{ file.diff.start }}–{{
            file.diff.end
          }}
          行</strong
        ><template v-if="file.attachment"
          ><small
            >{{ file.attachment.skill ? "技能快照" : "附件" }} ·
            {{ file.attachment.mime }} · {{ file.attachment.size }} 字节 ·
            SHA-256 {{ file.digest.slice(0, 12) }}</small
          ><AttachmentPreview :file="file" /></template
        ><small v-else
          >{{
            file.original ? "原目录" : file.repository ? "工作树" : "当前目录"
          }}
          · {{ file.repository || "本对话" }} ·
          {{ file.diff ? "补丁 " : "" }}SHA-256
          {{ file.digest.slice(0, 12) }}</small
        >
      </div>
      <button
        type="button"
        v-if="editable"
        :disabled="disabled"
        @click="emit('remove', i)"
      >
        移除引用
      </button>
    </li>
  </ul>
</template>
<style module>
.files {
  list-style: none;
  margin: 8px 0;
  padding: 0;
  white-space: normal;
  overflow-wrap: anywhere;
  font-size: 14px;
}
.files li {
  display: flex;
  align-items: center;
  gap: 8px;
  justify-content: space-between;
  padding: 8px 10px;
  background: #f6f7fa;
  border-radius: 8px;
  margin: 4px 0;
}
.files li > div {
  min-width: 0;
  flex: 1;
}
.files small {
  display: block;
  color: var(--dim);
  margin-top: 4px;
}
.files bdi {
  font-family: monospace;
  white-space: pre-wrap;
}
</style>
