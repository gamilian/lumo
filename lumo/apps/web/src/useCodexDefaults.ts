import { ref, computed, watch, type Ref } from "vue";
import {
  RequestFailure,
  type client,
  type Hello,
  type CodexDefaults,
} from "@lumo/client-runtime";

export function useCodexDefaults(
  api: ReturnType<typeof client>,
  host: Hello,
  project: Ref<string>,
  expired: () => void,
) {
  const supported = host.capabilities.includes("codex.defaults");
  const entries = ref<CodexDefaults[]>([]),
    loaded = ref(!supported),
    busy = ref(false),
    notice = ref("");
  const chosen = ref(""),
    supervised = ref(false),
    queueDefault = ref(false);
  const exact = (path: string) => entries.value.find((v) => v.project === path);
  const effective = (path: string) => exact(path) ?? exact("");
  const scope = computed(() =>
    project.value
      ? "项目 · " + project.value
      : "本机 Codex 实例（Scratch 及未单独设置的项目）",
  );
  function select() {
    const current = effective(project.value);
    chosen.value = current?.model ?? "";
    supervised.value = current?.supervised ?? false;
    queueDefault.value = current?.preferQueue ?? false;
    notice.value = "";
  }
  watch(project, select, { flush: "sync" });
  function report(e: unknown) {
    if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
      expired();
    notice.value =
      e instanceof RequestFailure
        ? e.code === "conflict"
          ? "默认设置有变化，请重新读取后确认。"
          : e.message
        : "读取默认设置失败，请检查主机连接。";
  }
  async function load() {
    if (!supported || busy.value) return;
    busy.value = true;
    loaded.value = false;
    try {
      entries.value = (await api.defaults()).entries;
      select();
      loaded.value = true;
    } catch (e) {
      report(e);
    } finally {
      busy.value = false;
    }
  }
  async function save(model: string) {
    if (busy.value || !loaded.value || !supported) return;
    const path = project.value;
    const config = {
      project: path,
      version: exact(path)?.version ?? "0",
      model,
      supervised: supervised.value,
      preferQueue: queueDefault.value,
    };
    busy.value = true;
    notice.value = "";
    try {
      const { version } = await api.saveDefaults(host, config);
      entries.value = [
        ...entries.value.filter((e) => e.project !== path),
        { ...config, version },
      ];
      notice.value = "已保存默认设置 v" + version;
    } catch (e) {
      report(e);
    } finally {
      busy.value = false;
    }
  }
  void load();
  return {
    supported,
    loaded,
    busy,
    notice,
    chosen,
    supervised,
    queueDefault,
    scope,
    save,
    load,
    effective,
  };
}
