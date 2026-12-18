<script setup lang="ts">
import { ref, computed, onMounted, onBeforeUnmount, watch } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import {
  terminalStream,
  RequestFailure,
  type client,
  type Hello,
  type ThreadView,
  type TerminalView,
} from "@lumo/client-runtime";
const props = defineProps<{
  api: ReturnType<typeof client>;
  host: Hello;
  thread: ThreadView;
}>();
const emit = defineEmits<{ expired: [] }>();
const screen = ref<HTMLDivElement>(),
  record = ref<TerminalView | null>(null),
  pending = ref(true),
  error = ref(""),
  repo = ref(props.thread.repositories[0]?.source ?? "");
const target = computed(() =>
  props.thread.repositories.find((r) => r.source === repo.value),
);
const path = computed(() =>
  props.thread.repositories.length
    ? target.value?.checkedOut
      ? target.value.path
      : ""
    : props.thread.workspace,
);
const labels = {
  offline: "已断开，终端可能仍在运行",
  connecting: "正在恢复终端输出…",
  live: "终端已连接",
  closed: "连接已结束，请刷新状态",
  busy: "另一窗口正在控制终端",
  gap: "输出超出缓存，历史有缺口。可从现在重新显示并手动重绘。",
  overflow: "输入过长或连接积压，已断开。请核对现场，输入不会重发。",
};
const state = ref<keyof typeof labels>("offline");
const takeoverRequested = ref(false);
const running = computed(() => record.value?.state === "live");
let alive = true,
  term: Terminal | undefined,
  fit: FitAddon | undefined,
  stream: ReturnType<typeof terminalStream> | undefined,
  observer: ResizeObserver | undefined,
  raf = 0;
const key = JSON.stringify([
  "terminal",
  props.host.serverId,
  props.host.epoch,
  props.host.bootId,
  props.thread.id,
]);
const unresolved = ref(sessionStorage.getItem(key) ?? "");
function report(e: unknown) {
  if (e instanceof RequestFailure && ["origin", "session"].includes(e.code))
    emit("expired");
  error.value = e instanceof Error ? e.message : "请核对主机连接";
}
function interrupt() {
  stream?.input(Uint8Array.of(3));
}
function detach() {
  stream?.disconnect();
  state.value = "offline";
  if (term) term.options.disableStdin = true;
}
function dispose() {
  detach();
  stream = undefined;
  observer?.disconnect();
  cancelAnimationFrame(raf);
  term?.dispose();
  term = undefined;
  fit = undefined;
}
function schedule() {
  cancelAnimationFrame(raf);
  raf = requestAnimationFrame(() => {
    const size = fit?.proposeDimensions();
    if (!size || !term || state.value !== "live") return;
    const rows = Math.max(2, Math.min(300, size.rows)),
      cols = Math.max(2, Math.min(500, size.cols));
    if (rows !== term.rows || cols !== term.cols) stream?.resize(rows, cols);
  });
}
function attach(takeover = false, reset = false) {
  const r = record.value;
  if (!alive || !r || !screen.value || !running.value) return;
  if (reset) dispose();
  if (!term) {
    const x = new Terminal({
      cols: 80,
      rows: 24,
      fontSize: 13,
      scrollback: 1500,
      disableStdin: true,
      theme: { background: "#162134", foreground: "#eef3ff" },
    });
    term = x;
    fit = new FitAddon();
    x.loadAddon(fit);
    x.open(screen.value);
    stream = terminalStream(props.host, r, {
      baseUrl: location.href,
      socket: (url) => new WebSocket(url),
      write: (bytes, done) => x.write(bytes, done),
      resize: (rows, cols) => x.resize(cols, rows),
      state: (value) => {
        if (!alive || term !== x) return;
        state.value = value;
        x.options.disableStdin = value !== "live";
        if (value === "live") {
          schedule();
          x.focus();
        }
      },
    });
    x.onData((s) => stream?.input(new TextEncoder().encode(s)));
    x.onBinary((s) =>
      stream?.input(Uint8Array.from(s, (c) => c.charCodeAt(0))),
    );
    observer = new ResizeObserver(schedule);
    observer.observe(screen.value);
  }
  takeoverRequested.value = takeover;
  stream?.connect(takeover, reset);
}
async function refresh() {
  pending.value = true;
  error.value = "";
  try {
    const row = await props.api.terminal(
      props.host,
      props.thread.id,
      unresolved.value || undefined,
    );
    if (!alive) return;
    if (unresolved.value && !row) {
      error.value = "尚未查到创建回执，请查询原请求或明确关闭未受理编号。";
      return;
    }
    if (unresolved.value) {
      sessionStorage.removeItem(key);
      unresolved.value = "";
    }
    if (row?.id !== record.value?.id) dispose();
    record.value = row;
    if (!running.value) detach();
  } catch (e) {
    report(e);
  } finally {
    pending.value = false;
  }
}
async function closeRequest() {
  pending.value = true;
  try {
    if (await props.api.closeRequest(props.host, unresolved.value)) {
      unresolved.value = "";
      sessionStorage.removeItem(key);
    }
    await refresh();
  } catch (e) {
    report(e);
  } finally {
    pending.value = false;
  }
}
async function change(end = false) {
  if (pending.value || unresolved.value) return;
  const old = record.value;
  if (end && !old) return;
  const requestId = end ? old!.id : crypto.randomUUID();
  const body = {
    threadId: props.thread.id,
    requestId,
    path: end ? old!.path : path.value,
    repository: end ? old!.repository : repo.value || null,
  };
  if (!body.path) return;
  pending.value = true;
  error.value = "";
  try {
    if (!end) {
      sessionStorage.setItem(key, requestId);
      unresolved.value = requestId;
    }
    const row = await props.api.changeTerminal(props.host, body, end);
    if (!alive) return;
    if (end) {
      detach();
      await new Promise((resolve) => setTimeout(resolve, 200));
      if (alive) await refresh();
    } else {
      sessionStorage.removeItem(key);
      unresolved.value = "";
      dispose();
      record.value = row;
      attach();
    }
  } catch (e) {
    if (
      e instanceof RequestFailure &&
      [
        "invalid",
        "workspace",
        "target",
        "terminalBusy",
        "closed",
        "reused",
        "instance",
      ].includes(e.code)
    ) {
      unresolved.value = "";
      sessionStorage.removeItem(key);
    }
    report(e);
  } finally {
    pending.value = false;
  }
}
onMounted(refresh);
onBeforeUnmount(() => {
  alive = false;
  dispose();
});
watch(() => props.thread.id, dispose);
</script>
<template>
  <section :class="$style.panel" aria-label="主机终端">
    <p>执行主机 {{ host.serverId }} · Bash</p>
    <label v-if="!running && thread.repositories.length > 1"
      >目标仓库<select v-model="repo" :disabled="pending">
        <option
          v-for="r in thread.repositories"
          :key="r.source"
          :value="r.source"
        >
          {{ r.source }}
        </option>
      </select></label
    >
    <p>
      起始目录 ·
      <bdi>{{ running ? record?.path : path || "工作树尚未检出" }}</bdi>
    </p>
    <p>
      终端以主机用户权限执行真实命令，包括模拟模式。与 Agent
      共享目录，命令可修改目录外的文件。收起面板仅断开连接。
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="record" role="status">
      {{
        running
          ? labels[state]
          : record.state === "unknown"
            ? "旧终端退出情况待核实，请保留目录"
            : record.state === "failed"
              ? "终端启动失败，请检查 Bash 和目录"
              : "终端已结束"
      }}
    </p>
    <div :class="$style.controls">
      <button :disabled="pending" @click="refresh">
        {{ unresolved ? "查询终端请求" : "刷新终端状态" }}
      </button>
      <button v-if="unresolved" :disabled="pending" @click="closeRequest">
        关闭未受理编号
      </button>
      <button
        v-else-if="!running"
        :disabled="
          pending ||
          !path ||
          thread.workspaceRestricted ||
          record?.state === 'unknown'
        "
        @click="change()"
      >
        新建终端
      </button>
      <template v-else>
        <template v-if="state === 'live'"
          ><button @click="interrupt">中断前台命令</button
          ><button @click="detach">断开终端</button></template
        >
        <button v-else-if="state === 'busy'" @click="attach(true)">
          接管终端</button
        ><button
          v-else-if="state === 'gap'"
          @click="attach(takeoverRequested, true)"
        >
          {{ takeoverRequested ? "接管并从现在显示" : "从现在显示" }}
        </button>
        <button
          v-else
          :disabled="state === 'connecting' || pending"
          @click="attach()"
        >
          连接终端
        </button>
        <button :disabled="pending" @click="change(true)">结束终端</button>
      </template>
    </div>
    <div ref="screen" v-show="record" :class="$style.screen" />
  </section>
</template>
<style module>
.panel {
  overflow-wrap: anywhere;
  min-width: 0;
  font-size: 14px;
}
.panel select {
  max-width: 100%;
}
.controls {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 8px;
}
.screen {
  height: 320px;
  min-width: 0;
  overflow: hidden;
  background: #162134;
  padding: 8px;
  border-radius: 8px;
}
.screen textarea {
  min-height: 0;
  padding: 0;
  border: none;
}
.screen :global(.xterm) {
  height: 100%;
  text-align: left;
}
</style>
