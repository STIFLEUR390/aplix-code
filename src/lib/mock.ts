// Browser-only fake bridge: lets the UI run under Vite (and be driven by a
// browser agent) without the Tauri shell. Never used in the desktop app.
import type { EngineEvent, ReviewChange, SessionEvent, SessionInfo } from "./api";

const listeners = new Set<(payload: SessionEvent) => void>();
const terminalListeners = new Set<(bytes: Uint8Array) => void>();

let sessions: SessionInfo[] = [
  {
    id: "demo-session",
    workspace: "/home/demo/projet",
    turns: 4,
    busy: false,
    mode: "ask",
    model: "demo",
    live: true,
  },
];

let changes: ReviewChange[] = [];
let sessionSeq = 1;

function emit(event: EngineEvent, session?: string) {
  const payload = { session: session ?? sessions[0]?.id ?? "demo-session", event };
  for (const listener of listeners) listener(payload);
}

function emitTerminal(text: string) {
  const bytes = new TextEncoder().encode(text);
  for (const listener of terminalListeners) listener(bytes);
}

async function call(command: string, args: Record<string, unknown>): Promise<unknown> {
  switch (command) {
    case "status":
      return { socket: "browser", connected: true };
    case "project_dir":
      return "/home/demo/projet";
    case "list_sessions":
      return sessions;
    case "create_session": {
      const id = `browser-${sessionSeq++}`;
      sessions = [
        ...sessions,
        {
          id,
          workspace: String(args.cwd ?? "/home/demo/projet"),
          turns: 0,
          busy: false,
          mode: String(args.mode ?? "ask"),
          model: String(args.model ?? "demo"),
          live: true,
        },
      ];
      return { id, workspace: args.cwd, resumed: false };
    }
    case "attach":
      return { lease: true };
    case "prompt": {
      const text = String(args.text ?? "");
      const sessionId = String(args.session ?? "");
      const session = sessions.find((item) => item.id === sessionId);
      if (session) session.busy = true;
      void simulateTurn(text, sessionId);
      return { accepted: true };
    }
    case "cancel":
      return { cancelled: true };
    case "approve":
      return { ok: true };
    case "review_list":
      return changes;
    case "review_accept": {
      const change = changes.find((item) => item.id === args.changeId);
      changes = changes.filter((item) => item.id !== args.changeId);
      return change;
    }
    case "review_reject":
      changes = changes.filter((item) => item.id !== args.changeId);
      return { rejected: args.changeId };
    case "review_accept_all": {
      const count = changes.length;
      changes = [];
      return { accepted: count };
    }
    case "review_reject_all": {
      const count = changes.length;
      changes = [];
      return { rejected: count };
    }
    case "read_file":
      return `// ${args.path}\n// fichier de démonstration (mode navigateur)\n`;
    case "save_file":
      return undefined;
    case "open_project":
      return "browser-window";
    case "terminal_start":
      emitTerminal("$ mode navigateur — terminal simulé\r\n$ ");
      return undefined;
    case "terminal_write":
      emitTerminal(String(args.data ?? "").replace(/\r/g, "\r\n"));
      return undefined;
    case "terminal_resize":
      return undefined;
    default:
      throw new Error(`commande inconnue: ${command}`);
  }
}

async function simulateTurn(text: string, session: string) {
  emit({ type: "delta", text: `Je regarde « ${text} ».` }, session);
  await sleep(350);
  emit({ type: "tool_start", call_id: "c1", name: "read", args_view: "src/main.rs" }, session);
  await sleep(300);
  emit(
    {
      type: "tool_end",
      call_id: "c1",
      name: "read",
      ok: true,
      reduced: false,
      summary: "src/main.rs",
    },
    session,
  );
  emit({ type: "tool_start", call_id: "c2", name: "write", args_view: "src/main.rs" }, session);
  await sleep(300);
  changes = [
    {
      id: 1,
      path: "src/main.rs",
      before: 'fn main() {\n    println!("bonjour");\n}\n',
      after: 'fn main() {\n    println!("bonjour, monde");\n}\n',
      kind: "update",
    },
  ];
  emit(
    {
      type: "tool_end",
      call_id: "c2",
      name: "write",
      ok: true,
      reduced: false,
      summary: "proposed change #1",
    },
    session,
  );
  await sleep(300);
  emit({ type: "delta", text: "Le changement attend votre revue." }, session);
  emit(
    { type: "turn_end", reason: "end_turn", usage: { input: 120, output: 20, cached: 0 }, steps: 2 },
    session,
  );
  const busySession = sessions.find((item) => item.id === session);
  if (busySession) {
    busySession.busy = false;
    busySession.turns += 1;
  }
}

function sleep(ms: number) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export const mockApi = {
  call,
  onEvent(handler: (payload: SessionEvent) => void) {
    listeners.add(handler);
    return () => listeners.delete(handler);
  },
  onTerminal(handler: (bytes: Uint8Array) => void) {
    terminalListeners.add(handler);
    return () => terminalListeners.delete(handler);
  },
};
