import { computed, ref, shallowRef, watch, onBeforeUnmount } from "vue";
import { RequestFailure, type client, type Hello } from "@lumo/client-runtime";
type Context = {
  api: ReturnType<typeof client>;
  host: Hello;
  threadId: string;
  repository: string;
  opened: boolean;
};
export function useGitReceipt<T extends { requestId: string; state: string }>(
  kind: "stage" | "push" | "cleanup",
  props: Context,
  emit: ((event: "locked", value: boolean) => void) &
    ((event: "expired") => void) &
    ((event: "refresh") => void),
  lookup: (
    host: Hello,
    thread: string,
    repository: string,
    id?: string,
  ) => Promise<T | null>,
) {
  const key = JSON.stringify([
    "lumo." + kind,
    props.host.serverId,
    props.host.epoch,
    props.threadId,
    props.repository,
  ]);
  const pending = ref(sessionStorage.getItem(key) ?? ""),
    receipt = shallowRef<T>(),
    busy = ref(false),
    error = ref(""),
    missing = ref(false);
  const locked = computed(
    () => !!pending.value || receipt.value?.state === "unknown",
  );
  watch(locked, (value) => emit("locked", value), { immediate: true });
  let serial = 0,
    timer: ReturnType<typeof setTimeout> | undefined;
  onBeforeUnmount(() => {
    serial++;
    clearTimeout(timer);
  });
  function clear() {
    pending.value = "";
    sessionStorage.removeItem(key);
    missing.value = false;
    if (props.opened) emit("refresh");
  }
  function apply(r: T) {
    receipt.value = r;
    if (r.state === "pending") {
      pending.value = r.requestId;
      timer = setTimeout(() => void read(), 650);
    } else if (pending.value === r.requestId) clear();
  }
  function problem(e: unknown) {
    if (e instanceof RequestFailure && e.code === "session") emit("expired");
    error.value = e instanceof Error ? e.message : "Git 结果待查询";
  }
  async function read(close = false) {
    const id = ++serial,
      original = pending.value;
    clearTimeout(timer);
    busy.value = true;
    error.value = "";
    missing.value = false;
    try {
      if (
        close &&
        original &&
        (await props.api.closeRequest(props.host, original))
      ) {
        if (serial === id) {
          clear();
          error.value = "原 Git 请求未受理且已关闭。";
        }
        return;
      }
      if (id !== serial) return;
      const r = await lookup(
        props.host,
        props.threadId,
        props.repository,
        original || undefined,
      );
      if (id === serial && r) apply(r);
    } catch (e) {
      if (id !== serial) return;
      if (e instanceof RequestFailure && original) {
        if (e.code === "closed") clear();
        if (e.code === "missing" && receipt.value?.state !== "pending")
          missing.value = true;
      }
      problem(e);
    } finally {
      if (id === serial) busy.value = false;
    }
  }
  watch(
    () => props.opened,
    (visible) => {
      if (visible && !pending.value && !busy.value) void read();
    },
    { immediate: true },
  );
  if (pending.value) void read();
  async function send(submit: (id: string) => Promise<T>) {
    if (locked.value || busy.value) return;
    const id = ++serial,
      requestId = crypto.randomUUID();

    error.value = "";
    busy.value = true;
    receipt.value = undefined;
    try {
      sessionStorage.setItem(key, requestId);
      pending.value = requestId;
      const r = await submit(requestId);
      if (id === serial) apply(r);
    } catch (e) {
      if (id !== serial) return;
      if (
        !pending.value ||
        (e instanceof RequestFailure &&
          [
            "commit",
            "target",
            "workspace",
            "invalid",
            "instance",
            "conflict",
            "session",
            "origin",
            "reused",
            "closed",
            "restricted",
          ].includes(e.code))
      ) {
        clear();
        problem(e);
      } else await read();
    } finally {
      if (id === serial) busy.value = false;
    }
  }

  return { read, send, busy, locked, receipt, error, pending, missing };
}
