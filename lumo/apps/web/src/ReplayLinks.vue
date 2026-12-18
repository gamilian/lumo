<script setup lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import {
  RequestFailure,
  type Hello,
  type ReplayLinks,
  type ReplayDirect,
  type ReplayLinkReceipt,
  type ThreadView,
  type client,
} from "@lumo/client-runtime";
const props = defineProps<{
  host: Hello;
  api: ReturnType<typeof client>;
  online: boolean;
  threads: ThreadView[];
}>();
const emit = defineEmits<{ expired: []; changed: [] }>();
const page = shallowRef<ReplayLinks>(),
  pending = ref(""),
  warning = ref(false),
  error = ref(""),
  busy = ref(false),
  code = ref(""),
  receipt = shallowRef<ReplayLinkReceipt>();
const key = "lumo.replay.link." + props.host.serverId + "." + props.host.epoch;
try {
  pending.value = sessionStorage.getItem(key) ?? "";
} catch {
  warning.value = true;
}
function remember(id: string) {
  pending.value = id;
  try {
    if (id) sessionStorage.setItem(key, id);
    else sessionStorage.removeItem(key);
  } catch {
    warning.value = true;
  }
}
const active = computed(() =>
  page.value?.chats.find((c) => c.scope === page.value?.active),
);
const verbs = {
  confirm: "确认关联",
  cancel: "取消请求",
  select: "切换目标",
  revoke: "解除关联",
};
type Operation = keyof typeof verbs;
const choice = shallowRef<{
  chat: ReplayDirect;
  operation: Operation;
  target: string | null;
}>();
function choose(
  chat: ReplayDirect,
  operation: Operation,
  target: string | null = null,
) {
  code.value = "";
  receipt.value = undefined;
  error.value = "";
  choice.value = { chat, operation, target };
}
function reset() {
  choice.value = undefined;
  code.value = "";
}
function label(c: ReplayDirect) {
  return [c.appId, c.tenant, c.chat, c.actor].join(" / ");
}
function target(id: string | null) {
  if (!id) return "本单聊自己的对话";
  const t = props.threads.find((t) => t.id === id);
  return (t?.replayScope ? "单聊" : "工作台") + " Scratch · " + id;
}
function report(e: unknown) {
  if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
    emit("expired");
  error.value =
    e instanceof RequestFailure
      ? e.code === "conflict"
        ? "核对码失效或关联已变化，请刷新后核对。"
        : e.message
      : "无法确认结果，请查询原关联回执。";
}
async function refresh() {
  if (!props.online || busy.value) return;
  reset();
  busy.value = true;
  error.value = "";
  try {
    page.value = await props.api.replayLinks(props.host);
  } catch (e) {
    page.value = undefined;
    report(e);
  } finally {
    busy.value = false;
  }
}
watch(
  () => props.online,
  (v) => {
    if (v) void refresh();
    else reset();
  },
  { immediate: true },
);
async function perform(mode: "write" | "query" | "close") {
  if (!props.online || busy.value) return;
  const plan = choice.value,
    snapshot = page.value;
  if (mode === "write" ? pending.value || !plan || !snapshot : !pending.value)
    return;
  busy.value = true;
  receipt.value = undefined;
  error.value = "";
  try {
    if (mode === "close") {
      if (!(await props.api.closeRequest(props.host, pending.value))) {
        error.value = "已受理，请查询原关联回执。";
        return;
      }
    } else if (mode === "query")
      receipt.value = await props.api.linkReceipt(props.host, pending.value);
    else if (plan && snapshot) {
      const { chat, operation, target } = plan;
      remember(crypto.randomUUID());
      receipt.value = await props.api.updateLink(
        props.host,
        snapshot,
        chat,
        pending.value,
        operation === "select"
          ? { operation, threadId: target }
          : operation === "confirm"
            ? { operation, code: code.value.trim() }
            : { operation },
      );
    }
    remember("");
  } catch (e) {
    if (
      e instanceof RequestFailure &&
      (e.code === "closed" ||
        (mode === "write" &&
          [
            "invalid",
            "target",
            "conflict",
            "reused",
            "session",
            "origin",
          ].includes(e.code)))
    )
      remember("");
    report(e);
    return;
  } finally {
    reset();
    busy.value = false;
  }
  await refresh();
  emit("changed");
}
defineExpose({ refresh });
</script>
<template>
  <details :class="$style.panel" @toggle="reset">
    <summary>
      个人单聊关联 · {{ active?.actor ?? (page ? "未关联" : "待刷新") }}
    </summary>
    <p>
      本机 {{ host.serverId }} · 仅离线演练。在合成单聊中发送
      /link，重读回放文件后刷新关联。
    </p>
    <p>
      允许此单聊选择已有和后续的工作台模拟 Scratch。群聊、其他单聊、项目和 Codex
      对话不开放。关联不切换当前对话。
    </p>
    <button :disabled="!online || busy" @click="refresh">刷新关联</button>
    <p v-if="warning" role="alert">窗口不能保存待查编号，请另存。</p>
    <p v-if="error" role="alert">{{ error }}</p>
    <div v-if="pending">
      关联待查编号 {{ pending }}
      <button :disabled="busy || !online" @click="perform('query')">
        查询关联回执</button
      ><button :disabled="busy || !online" @click="perform('close')">
        关闭未受理关联请求
      </button>
    </div>
    <p v-if="receipt" role="status">
      关联回执 · {{ verbs[receipt.operation as Operation] }}已受理 · 版本
      {{ receipt.version }} · {{ receipt.scope }}
    </p>
    <p v-if="active">
      当前关联 {{ label(active) }} · 接收新消息的目标
      {{ target(active.selected) }}
    </p>
    <div :class="$style.chats">
      <section
        v-for="chat in page?.chats"
        :key="chat.scope"
        :aria-label="'模拟单聊 ' + chat.actor"
      >
        <strong>{{ label(chat) }}</strong>
        <fieldset :disabled="busy || !online || !!pending">
          <template v-if="choice?.chat === chat">
            <div v-if="choice.operation === 'confirm'">
              <p v-if="active">
                将替换 {{ label(active) }}。原单聊将失去工作台访问权。
              </p>
              <p>
                在本机 Server 终端查询本次核对码
                <code>link {{ chat.ticket }}</code>
              </p>
              <label
                >单聊核对码
                <input
                  v-model="code"
                  type="password"
                  autocomplete="off"
                  maxlength="16"
              /></label>
            </div>
            <p v-else-if="choice.operation === 'select'">
              仅后续新收消息进入
              {{ target(choice.target) }}。已收消息仍按原目标处理。
            </p>
            <p v-else-if="choice.operation === 'revoke'">
              该单聊将失去工作台访问权。自己的历史和已入队任务仍然保留。
            </p>
            <button
              :disabled="
                choice.operation === 'confirm' && !/^[a-f0-9]{16}$/.test(code)
              "
              @click="perform('write')"
            >
              {{ verbs[choice.operation] }}
            </button>
            <button @click="reset">返回关联列表</button>
          </template>
          <template v-else>
            <div v-if="chat.ticket && chat.expires">
              请求有效至
              {{ new Date(Number(chat.expires)).toLocaleTimeString() }}
              <button @click="choose(chat, 'confirm')">核对关联</button
              ><button @click="choose(chat, 'cancel')">放弃本次请求</button>
            </div>
            <template v-if="chat.scope === page?.active">
              <button @click="choose(chat, 'revoke')">核对解除</button>
              <button v-if="chat.selected" @click="choose(chat, 'select')">
                回到单聊对话
              </button>
            </template>
            <p>本单聊可选对话 {{ chat.sessions.length }} 条</p>
            <div v-for="id in chat.sessions" :key="id">
              {{ target(id) }}
              <button
                v-if="
                  chat.scope === page?.active &&
                  chat.selected !== id &&
                  threads.some((t) => t.id === id && !t.replayScope)
                "
                @click="choose(chat, 'select', id)"
              >
                选为新消息目标
              </button>
            </div>
          </template>
        </fieldset>
      </section>
    </div>
  </details>
</template>
<style module>
.panel {
  margin-block: 10px;
  border: 1px solid #8886;
  padding: 10px;
  border-radius: 6px;
  overflow-wrap: anywhere;
}
.panel fieldset {
  border: 0;
  min-inline-size: 0;
  margin: 0;
  padding: 0;
}
.panel input {
  max-width: 100%;
  box-sizing: border-box;
}
.panel code {
  display: block;
  user-select: all;
}
.chats {
  max-height: 26rem;
  overflow: auto;
}
</style>
