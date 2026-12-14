import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { mockApi } from "./mock";

export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const windowLabel = isTauri ? getCurrentWindow().label : "browser";

export interface SessionInfo {
  id: string;
  workspace: string;
  turns: number;
  busy: boolean;
  mode: string | null;
  model: string | null;
  live: boolean;
}

export interface ReviewChange {
  id: number;
  path: string;
  before: string | null;
  after: string;
  kind: "create" | "update";
}

export type EngineEvent = { type: string } & Record<string, unknown>;

export interface SessionEvent {
  session: string;
  event: EngineEvent;
}

export interface StreamUsage {
  input: number;
  output: number;
  cached: number;
}

async function call<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  if (!isTauri) {
    return mockApi.call(command, args) as Promise<T>;
  }
  return invoke<T>(command, args);
}

export const api = {
  status: () => call<{ socket: string; connected: boolean }>("status"),
  projectDir: () => call<string>("project_dir"),
  sessions: (cwd: string) => call<SessionInfo[]>("list_sessions", { cwd }),
  create: (cwd: string, options: { mode?: string; provider?: string; model?: string; review?: boolean }) =>
    call<{ id: string; workspace: string; resumed: boolean }>("create_session", {
      cwd,
      mode: options.mode,
      provider: options.provider,
      model: options.model,
      review: options.review ?? true,
    }),
  attach: (session: string) => call<{ lease: boolean }>("attach", { session }),
  prompt: (session: string, text: string) => call("prompt", { session, text }),
  cancel: (session: string) => call("cancel", { session }),
  approve: (session: string, approvalId: string, decision: "allow" | "deny" | "always") =>
    call("approve", { session, approvalId, decision }),
  reviewList: (session: string) => call<ReviewChange[]>("review_list", { session }),
  reviewAccept: (session: string, changeId: number) =>
    call("review_accept", { session, changeId }),
  reviewReject: (session: string, changeId: number) =>
    call("review_reject", { session, changeId }),
  reviewAcceptAll: (session: string) => call<{ accepted: number }>("review_accept_all", { session }),
  reviewRejectAll: (session: string) => call<{ rejected: number }>("review_reject_all", { session }),
  readFile: (root: string, path: string) => call<string>("read_file", { root, path }),
  saveFile: (root: string, path: string, content: string) =>
    call("save_file", { root, path, content }),
  openProject: (path: string) => call<string>("open_project", { path }),
  terminalStart: (cwd: string, rows: number, cols: number) =>
    call("terminal_start", { cwd, rows, cols }),
  terminalWrite: (data: string) => call("terminal_write", { data }),
  terminalResize: (rows: number, cols: number) => call("terminal_resize", { rows, cols }),

  onEvent: async (handler: (payload: SessionEvent) => void): Promise<UnlistenFn> => {
    if (!isTauri) return mockApi.onEvent(handler);
    return listen<SessionEvent>(`aplix://event/${windowLabel}`, (event) => handler(event.payload));
  },
  onTerminal: async (handler: (bytes: Uint8Array) => void): Promise<UnlistenFn> => {
    if (!isTauri) return mockApi.onTerminal(handler);
    return listen<number[]>(`aplix://terminal/${windowLabel}`, (event) =>
      handler(new Uint8Array(event.payload)),
    );
  },
};

export function projectFromUrl(): string {
  if (typeof window === "undefined") return "";
  return new URLSearchParams(window.location.search).get("project") ?? "";
}
