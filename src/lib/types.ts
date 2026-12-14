export interface ChatMessage {
  id: number;
  role: "user" | "assistant" | "tool" | "info" | "error";
  text: string;
  streaming?: boolean;
  tool?: {
    callId: string;
    name: string;
    args: string;
    ok?: boolean;
    summary?: string;
    running: boolean;
  };
}

export interface Approval {
  approvalId: string;
  tool: string;
  kind: string;
  preview: string;
}

export interface PaletteAction {
  id: string;
  label: string;
  hint?: string;
  run: () => void | Promise<void>;
}
