import readline from "node:readline";
import { getCodexStatus, runCodexExec, runCodexResume } from "./codex-runner.mjs";

const SERVER_INFO = {
  name: "codex-bridge",
  version: "1.0.0",
};

const DEFAULT_PROTOCOL_VERSION = "2025-03-26";

const TOOLS = [
  {
    name: "codex_exec",
    description:
      "Run a new non-interactive Codex CLI coding task in the project workspace. Full access (--dangerously-bypass-approvals-and-sandbox) is enabled by default.",
    inputSchema: {
      type: "object",
      properties: {
        prompt: {
          type: "string",
          description: "Complete task instructions and context for Codex.",
        },
        cwd: {
          type: "string",
          description: "Working directory for Codex. Defaults to d:\\AutoLadle.",
        },
        model: {
          type: "string",
          description: "Optional model override passed to Codex via -m.",
        },
        add_dirs: {
          type: "array",
          items: { type: "string" },
          description: "Additional writable directories passed via --add-dir.",
        },
        images: {
          type: "array",
          items: { type: "string" },
          description: "Optional image file paths passed via --image.",
        },
        full_access: {
          type: "boolean",
          default: true,
          description:
            "Enable full access (--dangerously-bypass-approvals-and-sandbox). Defaults to true.",
        },
        ephemeral: {
          type: "boolean",
          default: false,
          description: "Do not persist session files to disk.",
        },
        skip_git_repo_check: {
          type: "boolean",
          default: false,
          description: "Allow running outside a Git repository.",
        },
        timeout_ms: {
          type: "number",
          description: "Execution timeout in milliseconds. Defaults to 900000 (15 minutes).",
        },
      },
      required: ["prompt"],
    },
  },
  {
    name: "codex_resume",
    description:
      "Resume an existing Codex CLI session by session_id (or the latest session if omitted). Full access is enabled by default.",
    inputSchema: {
      type: "object",
      properties: {
        prompt: {
          type: "string",
          description: "Follow-up prompt or feedback for the existing Codex session.",
        },
        session_id: {
          type: "string",
          description:
            "Codex session/thread UUID returned by a prior codex_exec call. Uses --last when omitted.",
        },
        cwd: {
          type: "string",
          description: "Spawn working directory for Codex. Defaults to d:\\AutoLadle.",
        },
        model: {
          type: "string",
          description: "Optional model override passed to Codex via -m.",
        },
        images: {
          type: "array",
          items: { type: "string" },
          description: "Optional image file paths passed via --image.",
        },
        full_access: {
          type: "boolean",
          default: true,
          description:
            "Enable full access (--dangerously-bypass-approvals-and-sandbox). Defaults to true.",
        },
        ephemeral: {
          type: "boolean",
          default: false,
          description: "Do not persist session files to disk.",
        },
        skip_git_repo_check: {
          type: "boolean",
          default: false,
          description: "Allow running outside a Git repository.",
        },
        timeout_ms: {
          type: "number",
          description: "Execution timeout in milliseconds. Defaults to 900000 (15 minutes).",
        },
      },
      required: ["prompt"],
    },
  },
  {
    name: "codex_status",
    description: "Check local Codex CLI availability, resolved binary path, and version.",
    inputSchema: {
      type: "object",
      properties: {},
    },
  },
];

let writeChain = Promise.resolve();

function sendMessage(payload) {
  const line = `${JSON.stringify(payload)}\n`;
  writeChain = writeChain.then(
    () =>
      new Promise((resolve) => {
        if (process.stdout.write(line, "utf8")) {
          resolve();
        } else {
          process.stdout.once("drain", resolve);
        }
      })
  );
  return writeChain;
}

function sendResult(id, result) {
  return sendMessage({
    jsonrpc: "2.0",
    id,
    result,
  });
}

function sendError(id, code, message, data) {
  return sendMessage({
    jsonrpc: "2.0",
    id,
    error: {
      code,
      message,
      ...(data !== undefined ? { data } : {}),
    },
  });
}

function formatRunResult(result) {
  const lines = [
    `status: ${result.ok ? "ok" : "error"}`,
    `exit_code: ${result.exit_code}`,
    `session_id: ${result.session_id || "(none)"}`,
    `cwd: ${result.cwd}`,
    `full_access: ${result.full_access}`,
    `timed_out: ${result.timed_out}`,
  ];

  if (result.usage) {
    lines.push(`usage: ${JSON.stringify(result.usage)}`);
  }

  lines.push("", "=== CODEX RESPONSE ===", result.last_message || "(empty response)");

  if (Array.isArray(result.errors) && result.errors.length > 0) {
    lines.push("", "=== ERRORS ===", ...result.errors);
  }

  if (!result.ok && result.stderr_tail) {
    lines.push("", "=== STDERR TAIL ===", result.stderr_tail);
  }

  return lines.join("\n");
}

async function handleToolCall(name, args = {}) {
  if (name === "codex_status") {
    const status = getCodexStatus();
    return {
      content: [
        {
          type: "text",
          text: JSON.stringify(status, null, 2),
        },
      ],
      isError: !status.ok,
    };
  }

  if (name === "codex_exec") {
    const result = await runCodexExec({
      prompt: args.prompt,
      cwd: args.cwd,
      model: args.model,
      addDirs: args.add_dirs,
      images: args.images,
      fullAccess: args.full_access !== false,
      ephemeral: Boolean(args.ephemeral),
      skipGitRepoCheck: Boolean(args.skip_git_repo_check),
      timeoutMs: args.timeout_ms,
    });
    return {
      content: [
        {
          type: "text",
          text: formatRunResult(result),
        },
      ],
      isError: !result.ok,
    };
  }

  if (name === "codex_resume") {
    const result = await runCodexResume({
      prompt: args.prompt,
      sessionId: args.session_id,
      cwd: args.cwd,
      model: args.model,
      images: args.images,
      fullAccess: args.full_access !== false,
      ephemeral: Boolean(args.ephemeral),
      skipGitRepoCheck: Boolean(args.skip_git_repo_check),
      timeoutMs: args.timeout_ms,
    });
    return {
      content: [
        {
          type: "text",
          text: formatRunResult(result),
        },
      ],
      isError: !result.ok,
    };
  }

  return null;
}

async function handleRequest(message) {
  const { id, method, params } = message;

  // Notifications have no id; ignore them cleanly
  if (id === undefined || id === null) {
    return;
  }

  try {
    if (method === "initialize") {
      const protocolVersion =
        typeof params?.protocolVersion === "string" && params.protocolVersion
          ? params.protocolVersion
          : DEFAULT_PROTOCOL_VERSION;
      await sendResult(id, {
        protocolVersion,
        capabilities: {
          tools: {},
        },
        serverInfo: SERVER_INFO,
      });
      return;
    }

    if (method === "ping") {
      await sendResult(id, {});
      return;
    }

    if (method === "tools/list") {
      await sendResult(id, { tools: TOOLS });
      return;
    }

    if (method === "tools/call") {
      const toolName = params?.name;
      const toolArgs = params?.arguments && typeof params.arguments === "object" ? params.arguments : {};
      const toolResult = await handleToolCall(toolName, toolArgs);
      if (!toolResult) {
        await sendError(id, -32602, `Unknown tool: ${String(toolName)}`);
        return;
      }
      await sendResult(id, toolResult);
      return;
    }

    await sendError(id, -32601, `Method not found: ${String(method)}`);
  } catch (err) {
    const messageText = err instanceof Error ? err.message : String(err);
    process.stderr.write(`[codex-mcp-server] Request error (${String(method)}): ${messageText}\n`);
    if (method === "tools/call") {
      await sendResult(id, {
        content: [{ type: "text", text: `Error: ${messageText}` }],
        isError: true,
      });
      return;
    }
    await sendError(id, -32603, messageText);
  }
}

const rl = readline.createInterface({
  input: process.stdin,
  crlfDelay: Infinity,
});

const pendingRequests = new Set();

rl.on("line", (rawLine) => {
  const line = rawLine.trim();
  if (!line) {
    return;
  }

  let parsed;
  try {
    parsed = JSON.parse(line);
  } catch (err) {
    process.stderr.write(
      `[codex-mcp-server] Invalid JSON input: ${err instanceof Error ? err.message : String(err)}\n`
    );
    return;
  }

  const job = handleRequest(parsed).finally(() => {
    pendingRequests.delete(job);
  });
  pendingRequests.add(job);
});

rl.on("close", async () => {
  await Promise.allSettled([...pendingRequests]);
  await writeChain;
  process.exit(0);
});
