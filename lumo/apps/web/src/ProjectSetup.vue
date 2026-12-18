<script setup lang="ts">
import { ref, watch, computed } from "vue";
import { RequestFailure, type client, type Hello } from "@lumo/client-runtime";
const props = defineProps<{
  project: string;
  sources: string[];
  api: ReturnType<typeof client>;
  host: Hello;
}>();
const emit = defineEmits<{ expired: [] }>();
const source = ref(""),
  version = ref(""),
  files = ref(""),
  command = ref(""),
  accepted = ref(false),
  status = ref(""),
  busy = ref(false),
  open = ref(false);
const paths = computed(() =>
  files.value
    .split("\n")
    .map((p) => p.trim())
    .filter(Boolean),
);
let generation = 0;
watch(
  () => props.sources,
  () => {
    if (!props.sources.includes(source.value))
      source.value = props.sources[0] || "";
  },
  { immediate: true },
);
watch([files, command], () => (accepted.value = false));
function report(e: unknown) {
  if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
    emit("expired");
  status.value = e instanceof Error ? e.message : "无法连接主机";
}
async function load() {
  const id = ++generation;
  version.value = "";
  files.value = "";
  command.value = "";
  status.value = "";
  accepted.value = false;
  busy.value = false;
  if (!open.value || !source.value) return;
  busy.value = true;
  try {
    const data = await props.api.setup(props.project, source.value);
    if (id !== generation) return;
    version.value = data.version;
    files.value = data.copyFiles.join("\n");
    command.value = data.setupCommand;
  } catch (e) {
    if (id === generation) report(e);
  } finally {
    if (id === generation) busy.value = false;
  }
}
watch(source, load);
async function save() {
  if (busy.value || !version.value || !accepted.value) return;
  const id = ++generation;
  status.value = "";
  busy.value = true;
  try {
    const receipt = await props.api.saveSetup(
      props.host,
      props.project,
      source.value,
      {
        version: version.value,
        copyFiles: paths.value,
        setupCommand: command.value,
      },
    );
    if (id !== generation) return;
    version.value = receipt.version;
    accepted.value = false;
    status.value = "已保存初始化设置 v" + receipt.version;
  } catch (e) {
    if (id === generation) report(e);
  } finally {
    if (id === generation) busy.value = false;
  }
}
function toggle(event: Event) {
  open.value = (event.target as HTMLDetailsElement).open;
  if (open.value && !version.value && !busy.value) void load();
}
</script>
<template>
  <details @toggle="toggle" :class="$style.box">
    <summary>项目设置 · 工作树初始化</summary>
    <p>
      按仓库保存。只应用于新检出，已有工作树继续使用当时的设置。两项留空即可关闭。
    </p>
    <label
      >配置仓库<select v-model="source" :disabled="busy">
        <option v-for="root in sources" :key="root" :value="root">
          {{ root }}
        </option>
      </select></label
    >
    <form @submit.prevent="save" v-if="version">
      <label
        >复制文件（每行一个仓库相对路径）<textarea
          rows="3"
          v-model="files"
          :disabled="busy"
          spellcheck="false"
        />
      </label>
      <p>
        只复制指定的普通文件，不覆盖已有文件。新检出及共享它的任务都能读取副本，请核对私有配置和敏感文件。
      </p>
      <label
        >初始化命令<textarea
          rows="2"
          v-model="command"
          :disabled="busy"
          spellcheck="false"
        />
      </label>
      <p>
        复制完成后由主机在任务工作树执行，最长 5
        分钟。模拟模式和监督模式也会执行。安装依赖可能运行仓库脚本。命令按原文保存在本机，请勿填写密钥。
      </p>
      <label
        ><input
          type="checkbox"
          v-model="accepted"
          :disabled="busy"
        />我已核对复制范围和本机命令</label
      >
      <button :disabled="busy || !accepted">保存初始化设置</button>
    </form>
    <button type="button" :disabled="busy" @click="load">重新读取设置</button>
    <p v-if="status" role="status">{{ status }}</p>
  </details>
</template>
<style module>
.box {
  margin: 12px 0;
  overflow-wrap: anywhere;
}
.box summary {
  cursor: pointer;
}
.box button {
  margin: 8px 8px 0 0;
}
.box input[type="checkbox"] {
  width: auto;
  margin-right: 8px;
}
.box label {
  display: block;
  margin: 8px 0;
}
</style>
