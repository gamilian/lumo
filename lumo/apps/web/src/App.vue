<script setup lang="ts">
import { defineAsyncComponent, onMounted, ref, shallowRef } from "vue";
import {
  client,
  RequestFailure,
  type Settings,
  type Directories,
  type Hello,
  type AgentStatus,
} from "@lumo/client-runtime";
import Tasks from "./Tasks.vue";
const FeishuSettings = defineAsyncComponent(
  () => import("./FeishuSettings.vue"),
);
const desktop = (
  window as Window & {
    __lumoDesktop?: Pick<Hello, "serverId" | "epoch" | "bootId"> & {
      mode: string;
      terminal: boolean;
    };
  }
).__lumoDesktop;
const api = client(window.fetch.bind(window), location.href, desktop);
const host = shallowRef<Hello>();
const view = shallowRef<Settings>();
const folder = shallowRef<Directories>();
const code = ref(""),
  path = ref(""),
  busy = ref(false),
  error = ref(""),
  notice = ref("");
const address = location.host,
  browserPort = location.port || "80";
const statuses: Record<AgentStatus, string> = {
  missing: "未安装",
  disabled: "已禁用",
  signedOut: "未登录",
  ready: "登录有效",
  unavailable: "暂不可用",
};
function reset() {
  host.value = undefined;
  view.value = undefined;
  folder.value = undefined;
  path.value = "";
  code.value = "";
}
async function run(operation: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  notice.value = "";
  try {
    await operation();
  } catch (e) {
    if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
      reset();
    error.value =
      e instanceof RequestFailure
        ? e.message
        : "无法连接主机，请检查 Server 和端口转发。";
  } finally {
    busy.value = false;
  }
}
async function refresh() {
  view.value = await api.settings();
}
onMounted(() => {
  if (desktop) {
    window.addEventListener(
      "lumo-pair",
      (event) => {
        const ticket = (event as CustomEvent<string>).detail;
        if (!ticket || host.value) return;
        void run(async () => {
          host.value = await api.pair(ticket);
          await refresh();
        });
      },
      { once: true },
    );
    if (
      !performance
        .getEntriesByType("navigation")
        .some((n) => (n as PerformanceNavigationTiming).type === "reload")
    )
      return;
  }
  void run(async () => {
    try {
      host.value = await api.connect();
    } catch (e) {
      if (e instanceof RequestFailure && e.code === "session") return;
      throw e;
    }
    await refresh();
  });
});
function pair() {
  return run(async () => {
    host.value = await api.pair(code.value.trim());
    code.value = "";
    await refresh();
  });
}
function logout() {
  return run(async () => {
    if (host.value) await api.logout(host.value);
    reset();
  });
}
function browse(dir: string) {
  return run(async () => {
    folder.value = await api.directories(dir);
    path.value = folder.value.path;
  });
}
function save() {
  return run(async () => {
    if (!host.value || !view.value) return;
    const result = await api.add(host.value, view.value.version, path.value);
    folder.value = undefined;
    path.value = "";
    notice.value = "已保存 " + result.path;
    await refresh();
  });
}
function basename(dir: string) {
  return dir.split("/").at(-1) || "/";
}
</script>
<template>
  <div :class="$style.layout" :aria-busy="busy">
    <header>
      <div :class="$style.brand">
        <svg width="32" height="32" viewBox="0 0 32 32" aria-hidden="true">
          <rect width="32" height="32" rx="10" fill="#5844d6" />
          <path
            d="M10 8v13q0 2 2 2h12"
            stroke="white"
            fill="none"
            stroke-width="3.5"
            stroke-linecap="round"
          />
          <circle cx="20" cy="12" r="4" fill="#c8fca2" /></svg
        >Lumo
      </div>
      <div :class="$style.actions">
        <code>{{ address }}</code
        ><button v-if="host" @click="logout" :disabled="busy">退出登录</button>
      </div>
    </header>
    <main v-if="!host" :class="$style.pair">
      <section v-if="desktop">
        <h1>本机工作台</h1>
        <p>
          {{
            busy
              ? "正在连接…"
              : "未连接或登录已过期，请从「工作台」菜单打开新窗口。"
          }}
        </p>
        <p v-if="error" role="alert">{{ error }}</p>
      </section>
      <form v-else @submit.prevent="pair">
        <h1>连接工作台</h1>
        <p>
          在运行 Lumo 的主机终端输入
          <code>pair</code>，将两分钟内有效的一次性配对码粘贴到这里。
        </p>
        <label for="code">配对码</label
        ><input
          id="code"
          v-model="code"
          type="password"
          autocomplete="one-time-code"
          required
          :disabled="busy"
          placeholder="粘贴配对码"
        />
        <button :class="$style.primary" :disabled="busy || !code.trim()">
          {{ busy ? "正在连接…" : "连接主机" }}
        </button>
        <p v-if="error" role="alert">{{ error }}</p>
      </form>
      <p v-if="!desktop">
        使用端口转发时，在主机终端输入 <code>pair {{ browserPort }}</code
        >。
      </p>
    </main>
    <main v-else>
      <Tasks
        v-if="
          view &&
          (host.capabilities.includes('tasks.demo') ||
            host.capabilities.includes('tasks.codex') ||
            host.capabilities.includes('tasks.instances'))
        "
        :host="host"
        :api="api"
        :settings="view"
        @expired="reset"
      />
      <div :class="$style.row">
        <h1>主机设置</h1>
        <button @click="run(refresh)" :disabled="busy">
          {{ busy ? "处理中…" : "刷新" }}
        </button>
      </div>
      <p v-if="error" role="alert">{{ error }}</p>
      <FeishuSettings
        v-if="host.capabilities.includes('feishu.connection')"
        :key="host.bootId"
        :host="host"
        :api="api"
        @expired="reset"
      />
      <template v-if="view">
        <div :class="$style.grid">
          <section>
            <h2>项目目录</h2>
            <p>选择运行 Lumo 的主机上的目录，重新连接后仍可使用。</p>
            <form @submit.prevent="save">
              <label for="directory">绝对路径</label>
              <div :class="$style.actions">
                <input
                  id="directory"
                  v-model="path"
                  @input="folder = undefined"
                  :disabled="busy"
                  :placeholder="view.home"
                  required
                  spellcheck="false"
                  autocomplete="off"
                /><button
                  type="button"
                  @click="browse(path || view.home)"
                  :disabled="busy"
                >
                  浏览目录
                </button>
              </div>
              <div v-if="folder" :class="$style.folders">
                <button
                  v-if="folder.parent"
                  type="button"
                  @click="browse(folder.parent)"
                  :disabled="busy"
                >
                  ↑ 上一级
                </button>
                <button
                  v-for="dir in folder.entries"
                  :key="dir"
                  type="button"
                  :disabled="busy"
                  @click="browse(dir)"
                >
                  ↳ {{ basename(dir) }}
                </button>
                <p v-if="!folder.entries.length">没有子目录</p>
                <p v-if="folder.truncated">仅列出前 300 项，可直接输入路径。</p>
              </div>
              <button :class="$style.primary" :disabled="busy || !path">
                添加项目
              </button>
            </form>
            <p v-if="notice" role="status">{{ notice }}</p>
            <h3>已添加 · {{ view.projects.length }}</h3>
            <p v-if="!view.projects.length">
              还没有项目。可以先添加一个普通目录。
            </p>
            <ul>
              <li v-for="project in view.projects" :key="project">
                <strong>{{ basename(project) }}</strong
                ><code>{{ project }}</code>
              </li>
            </ul>
          </section>
          <aside>
            <section>
              <h2>执行主机</h2>
              <dl>
                <dt>平台</dt>
                <dd>{{ view.platform }}</dd>
                <dt>服务标识</dt>
                <dd>
                  <code>{{ host.serverId }}</code>
                </dd>
                <dt>设置版本</dt>
                <dd>{{ view.version }}</dd>
              </dl>
            </section>
            <section>
              <div :class="$style.row">
                <h2>Codex</h2>
                <span>{{ statuses[view.codex] }}</span>
              </div>
              <p>
                <template v-if="view.instance"
                  >App Server {{ view.instance.version }} ·
                  {{ view.instance.models.length }} 个模型</template
                ><template v-else
                  >显示主机上的登录检查结果。模拟任务不会调用 Codex。</template
                >
              </p>
            </section>
          </aside>
        </div>
      </template>
    </main>
  </div>
</template>
<style module>
:global(*) {
  box-sizing: border-box;
}
:global(body) {
  margin: 0;
  background: #f6f7fa;
  color: #232638;
  font:
    15px/1.6 system-ui,
    sans-serif;
  --accent: #5742d2;
  --border: #dfe1eb;
  --dim: #626779;
}
.layout {
  min-height: 100vh;
  overflow-wrap: anywhere;
}
.layout header,
.row,
.actions,
.brand {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.layout header {
  padding: 18px 5vw;
  background: white;
  border-bottom: 1px solid var(--border);
}
.brand {
  font-size: 22px;
  font-weight: 750;
  letter-spacing: -1px;
  gap: 9px;
}
.layout main {
  width: min(960px, 92%);
  margin: 48px auto;
}
.layout h1,
.layout h2,
.layout h3 {
  margin: 0;
  line-height: 1.4;
}
.layout h1 {
  font-size: 28px;
  letter-spacing: -0.04em;
}
.layout h2 {
  font-size: 18px;
}
.layout h3 {
  margin-top: 30px;
  font-size: 15px;
}
.layout p,
.layout dt,
.layout code {
  color: var(--dim);
  font-size: 14px;
}
.layout p[role="alert"] {
  color: #a32828;
}
.layout p[role="status"] {
  color: #13634e;
}
.layout section,
.pair form {
  background: white;
  border: 1px solid var(--border);
  padding: 28px;
  border-radius: 18px;
  box-shadow: 0 6px 18px #38395a05;
}
.layout main.pair {
  max-width: 430px;
  margin-top: 13vh;
}
.pair form {
  padding: 34px;
}
.pair button {
  width: 100%;
}
.pair > p {
  text-align: center;
  font-size: 13px;
}
.grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 300px;
  gap: 20px;
  margin-top: 24px;
  align-items: start;
}
.grid aside {
  display: grid;
  gap: 16px;
  min-width: 0;
}
.grid span {
  font-size: 13px;
  background: #edf0f6;
  border-radius: 20px;
  padding: 3px 10px;
}
.layout input,
.layout button {
  padding: 10px 14px;
  border-radius: 9px;
  background: white;
  color: inherit;
  border: 1px solid #ccd0df;
  font: inherit;
  line-height: 1.45;
}
.layout input {
  width: 100%;
  min-width: 0;
  font-family: monospace;
  font-size: 15px;
}
.layout label,
.layout dt {
  display: block;
  font-size: 13px;
  font-weight: 600;
  margin: 20px 0 7px;
}
.layout button {
  cursor: pointer;
  white-space: nowrap;
  font-weight: 550;
  font-size: 14px;
}
.layout button:hover {
  background: #f3f3fd;
}
.layout button.primary {
  margin-top: 16px;
  background: var(--accent);
  border-color: var(--accent);
  color: white;
}
.layout button.primary:hover {
  background: #4230b5;
}
.layout button:disabled {
  opacity: 0.5;
  cursor: default;
}
.layout :focus-visible {
  outline: 3px solid #aa9dfa;
  outline-offset: 2px;
}
.folders {
  margin-top: 10px;
  border: 1px solid var(--border);
  border-radius: 10px;
  max-height: 200px;
  overflow: auto;
  padding: 6px;
}
.folders button {
  display: block;
  text-align: left;
  width: 100%;
  white-space: normal;
  border: 0;
}
.layout dd,
.layout ul {
  margin: 0;
  padding: 0;
}
.layout li {
  display: grid;
  padding: 14px 0;
  border-top: 1px solid var(--border);
  margin-top: 10px;
}
@media (max-width: 760px) {
  .grid {
    grid-template-columns: minmax(0, 1fr);
  }
  .layout header code {
    display: none;
  }
  .layout main,
  .layout main.pair {
    margin-top: 24px;
  }
  .layout section,
  .pair form {
    padding: 19px;
  }
}
</style>
