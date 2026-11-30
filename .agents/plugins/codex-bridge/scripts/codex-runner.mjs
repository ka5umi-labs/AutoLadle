import { spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

const DEFAULT_CWD = "d:\\AutoLadle";
const DEFAULT_TIMEOUT_MS = 900_000;
const MAX_STDERR_BYTES = 16 * 1024;
const WINDOWS_FALLBACK_DIRS = [
  "C:\\Users\\23076\\scoop\\apps\\nodejs-lts\\current\\bin",
  "C:\\Users\\23076\\scoop\\persist\\nodejs-lts\\bin",
];

function appendTail(current, chunk, maxBytes = MAX_STDERR_BYTES) {
  const next = current + chunk;
  if (Buffer.byteLength(next, "utf8") <= maxBytes) {
    return next;
  }
  const buf = Buffer.from(next, "utf8");
  return buf.subarray(buf.length - maxBytes).toString("utf8");
}

function getSearchDirs() {
  const pathEntries = (process.env.PATH || "")
    .split(path.delimiter)
    .map((entry) => entry.trim())
    .filter(Boolean);

  const combined =
    process.platform === "win32"
      ? [...pathEntries, ...WINDOWS_FALLBACK_DIRS]
      : pathEntries;

  const seen = new Set();
  const unique = [];
  for (const dir of combined) {
    const normalized = process.platform === "win32" ? dir.toLowerCase() : dir;
    if (!seen.has(normalized)) {
      seen.add(normalized);
      unique.push(dir);
    }
  }
  return unique;
}

export function resolveCodexInvocation() {
  const envBin = process.env.CODEX_BIN?.trim();
  if (envBin) {
    if (fs.existsSync(envBin)) {
      if (envBin.toLowerCase().endsWith(".js") || envBin.toLowerCase().endsWith(".mjs")) {
        return {
          command: process.execPath,
          prefixArgs: [envBin],
          resolvedFrom: "CODEX_BIN",
        };
      }
      return {
        command: envBin,
        prefixArgs: [],
        resolvedFrom: "CODEX_BIN",
      };
    }
    throw new Error(`CODEX_BIN is set to "${envBin}", but the file does not exist.`);
  }

  for (const dir of getSearchDirs()) {
    if (process.platform === "win32") {
      const exePath = path.join(dir, "codex.exe");
      if (fs.existsSync(exePath)) {
        return {
          command: exePath,
          prefixArgs: [],
          resolvedFrom: "codex.exe",
        };
      }

      const cmdPath = path.join(dir, "codex.cmd");
      if (fs.existsSync(cmdPath)) {
        const codexJsPath = path.join(dir, "node_modules", "@openai", "codex", "bin", "codex.js");
        if (fs.existsSync(codexJsPath)) {
          return {
            command: process.execPath,
            prefixArgs: [codexJsPath],
            resolvedFrom: "codex.js",
          };
        }
      }
    } else {
      const binPath = path.join(dir, "codex");
      if (fs.existsSync(binPath)) {
        return {
          command: binPath,
          prefixArgs: [],
          resolvedFrom: "codex",
        };
      }
    }
  }

  throw new Error(
    "Could not locate Codex CLI (codex.exe or codex.js). Ensure @openai/codex is installed on PATH or set CODEX_BIN."
  );
}

function resolveWorkingDir(cwd) {
  const resolved = path.resolve(cwd || DEFAULT_CWD);
  if (!fs.existsSync(resolved)) {
    throw new Error(`Working directory does not exist: ${resolved}`);
  }
  return resolved;
}

function buildTempOutputPath() {
  return path.join(os.tmpdir(), `codex-last-msg-${process.pid}-${crypto.randomUUID()}.txt`);
}

function parseJsonlEvents(stdoutText) {
  let sessionId = null;
  const agentMessages = [];
  let usage = null;
  const errors = [];

  for (const rawLine of stdoutText.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || !line.startsWith("{")) {
      continue;
    }

    let event;
    try {
      event = JSON.parse(line);
    } catch {
      continue;
    }

    if (event.type === "thread.started" && typeof event.thread_id === "string") {
      sessionId = event.thread_id;
    } else if (
      event.type === "item.completed" &&
      event.item &&
      event.item.type === "agent_message" &&
      typeof event.item.text === "string"
    ) {
      agentMessages.push(event.item.text);
    } else if (event.type === "turn.completed" && event.usage) {
      usage = event.usage;
    } else if (event.type === "error" || event.type === "turn.failed") {
      const detail =
        event.message ||
        event.error?.message ||
        (typeof event.error === "string" ? event.error : JSON.stringify(event));
      errors.push(detail);
    }
  }

  return { sessionId, agentMessages, usage, errors };
}

function killProcessTree(child) {
  if (!child || child.pid == null) {
    return;
  }
  try {
    child.kill("SIGTERM");
  } catch {
    // Ignore errors during termination attempt
  }

  if (process.platform === "win32") {
    try {
      spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], {
        stdio: "ignore",
        windowsHide: true,
      });
    } catch {
      // Ignore fallback taskkill errors
    }
  }
}

function executeCodexCommand({ args, cwd, prompt, fullAccess, timeoutMs, tmpOutPath }) {
  const invocation = resolveCodexInvocation();
  const fullArgs = [...invocation.prefixArgs, ...args];
  const effectiveTimeout = Number.isFinite(timeoutMs) && timeoutMs > 0 ? timeoutMs : DEFAULT_TIMEOUT_MS;

  return new Promise((resolve) => {
    let stdoutText = "";
    let stderrTail = "";
    let timedOut = false;
    let settled = false;
    let spawnError = null;

    const child = spawn(invocation.command, fullArgs, {
      cwd,
      shell: false,
      stdio: ["pipe", "pipe", "pipe"],
      env: { ...process.env },
      windowsHide: true,
    });

    const timer = setTimeout(() => {
      timedOut = true;
      killProcessTree(child);
    }, effectiveTimeout);

    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      stdoutText += chunk;
    });

    child.stderr.setEncoding("utf8");
    child.stderr.on("data", (chunk) => {
      stderrTail = appendTail(stderrTail, chunk);
    });

    child.stdin.on("error", () => {
      // Ignore EPIPE if child exits early before consuming stdin
    });

    child.on("error", (err) => {
      spawnError = err;
    });

    child.on("close", (exitCode) => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);

      let fileMessage = "";
      try {
        if (fs.existsSync(tmpOutPath)) {
          fileMessage = fs.readFileSync(tmpOutPath, "utf8").trim();
        }
      } catch {
        // Ignore read failure and fall back to parsed JSONL messages
      } finally {
        try {
          if (fs.existsSync(tmpOutPath)) {
            fs.unlinkSync(tmpOutPath);
          }
        } catch {
          // Ignore cleanup errors
        }
      }

      const parsed = parseJsonlEvents(stdoutText);
      const errors = [...parsed.errors];
      if (spawnError) {
        errors.push(spawnError.message);
      }
      if (timedOut) {
        errors.push(`Codex execution timed out after ${effectiveTimeout} ms.`);
      }

      const lastMessage =
        fileMessage ||
        (parsed.agentMessages.length > 0 ? parsed.agentMessages[parsed.agentMessages.length - 1].trim() : "");

      const numericExit = typeof exitCode === "number" ? exitCode : 1;

      resolve({
        ok: numericExit === 0 && !timedOut && !spawnError,
        exit_code: numericExit,
        timed_out: timedOut,
        session_id: parsed.sessionId || null,
        cwd,
        full_access: fullAccess,
        last_message: lastMessage,
        agent_messages: parsed.agentMessages,
        usage: parsed.usage || null,
        errors,
        stderr_tail: stderrTail.trim(),
      });
    });

    child.stdin.end(prompt, "utf8");
  });
}

function appendCommonExecFlags(args, options) {
  if (options.ephemeral) {
    args.push("--ephemeral");
  }
  if (options.skipGitRepoCheck) {
    args.push("--skip-git-repo-check");
  }
  if (options.model) {
    args.push("-m", options.model);
  }
  if (Array.isArray(options.images)) {
    for (const imagePath of options.images) {
      if (imagePath) {
        args.push("-i", imagePath);
      }
    }
  }
}

export async function runCodexExec(options = {}) {
  const prompt = typeof options.prompt === "string" ? options.prompt : "";
  if (!prompt.trim()) {
    throw new Error("prompt is required and must be a non-empty string.");
  }

  const resolvedCwd = resolveWorkingDir(options.cwd);
  const fullAccess = options.fullAccess !== false;
  const tmpOutPath = buildTempOutputPath();

  const args = [
    "exec",
    ...(fullAccess
      ? ["--dangerously-bypass-approvals-and-sandbox"]
      : ["--sandbox", "workspace-write"]),
    "--json",
    "-C",
    resolvedCwd,
    "-o",
    tmpOutPath,
  ];

  appendCommonExecFlags(args, options);

  if (Array.isArray(options.addDirs)) {
    for (const dir of options.addDirs) {
      if (dir) {
        args.push("--add-dir", path.resolve(resolvedCwd, dir));
      }
    }
  }

  args.push("-");

  return executeCodexCommand({
    args,
    cwd: resolvedCwd,
    prompt,
    fullAccess,
    timeoutMs: options.timeoutMs,
    tmpOutPath,
  });
}

export async function runCodexResume(options = {}) {
  const prompt = typeof options.prompt === "string" ? options.prompt : "";
  if (!prompt.trim()) {
    throw new Error("prompt is required and must be a non-empty string.");
  }

  const resolvedCwd = resolveWorkingDir(options.cwd);
  const fullAccess = options.fullAccess !== false;
  const tmpOutPath = buildTempOutputPath();

  // Note: `codex exec resume` does not accept `-C/--cd`; rely on spawned process cwd.
  const args = [
    "exec",
    "resume",
    ...(fullAccess ? ["--dangerously-bypass-approvals-and-sandbox"] : []),
    "--json",
    "-o",
    tmpOutPath,
  ];

  appendCommonExecFlags(args, options);

  if (options.sessionId && String(options.sessionId).trim()) {
    args.push(String(options.sessionId).trim());
  } else {
    args.push("--last");
  }

  args.push("-");

  return executeCodexCommand({
    args,
    cwd: resolvedCwd,
    prompt,
    fullAccess,
    timeoutMs: options.timeoutMs,
    tmpOutPath,
  });
}

export function getCodexStatus() {
  const invocation = resolveCodexInvocation();
  const result = spawnSync(invocation.command, [...invocation.prefixArgs, "--version"], {
    encoding: "utf8",
    timeout: 10_000,
    windowsHide: true,
    shell: false,
  });

  if (result.error) {
    throw result.error;
  }

  const version = (result.stdout || result.stderr || "").trim();
  const ok = result.status === 0;

  return {
    ok,
    version,
    command: invocation.command,
    prefix_args: invocation.prefixArgs,
    resolved_from: invocation.resolvedFrom,
    default_cwd: DEFAULT_CWD,
    exit_code: result.status ?? 1,
  };
}

function parseCliArgs(argv) {
  const positionals = [];
  const flags = {
    addDirs: [],
    images: [],
    fullAccess: true,
    ephemeral: false,
    skipGitRepoCheck: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) {
        throw new Error(`Missing value for flag ${arg}`);
      }
      i += 1;
      return argv[i];
    };

    switch (arg) {
      case "--cwd":
      case "-C":
        flags.cwd = next();
        break;
      case "--model":
      case "-m":
        flags.model = next();
        break;
      case "--session-id":
        flags.sessionId = next();
        break;
      case "--prompt":
        flags.prompt = next();
        break;
      case "--prompt-file":
        flags.promptFile = next();
        break;
      case "--add-dir":
        flags.addDirs.push(next());
        break;
      case "--image":
      case "-i":
        flags.images.push(next());
        break;
      case "--timeout-ms":
        flags.timeoutMs = Number(next());
        break;
      case "--no-full-access":
        flags.fullAccess = false;
        break;
      case "--ephemeral":
        flags.ephemeral = true;
        break;
      case "--skip-git-repo-check":
        flags.skipGitRepoCheck = true;
        break;
      default:
        positionals.push(arg);
        break;
    }
  }

  return { subcommand: positionals[0], flags };
}

function readPromptInput(flags) {
  if (typeof flags.prompt === "string") {
    return flags.prompt;
  }
  if (typeof flags.promptFile === "string") {
    return fs.readFileSync(flags.promptFile, "utf8");
  }
  if (!process.stdin.isTTY) {
    return fs.readFileSync(0, "utf8");
  }
  return "";
}

async function runCli() {
  const { subcommand, flags } = parseCliArgs(process.argv.slice(2));

  if (!subcommand || subcommand === "--help" || subcommand === "-h") {
    console.log(
      [
        "Usage:",
        "  node codex-runner.mjs status",
        "  node codex-runner.mjs exec [--cwd <dir>] [--model <m>] [--no-full-access] [--ephemeral] [--skip-git-repo-check] [--add-dir <dir>] [--image <file>] [--timeout-ms <ms>] [--prompt <text> | --prompt-file <path>]",
        "  node codex-runner.mjs resume [--session-id <id>] [--cwd <dir>] [--model <m>] [--no-full-access] [--ephemeral] [--skip-git-repo-check] [--image <file>] [--timeout-ms <ms>] [--prompt <text> | --prompt-file <path>]",
      ].join("\n")
    );
    process.exit(0);
  }

  let result;
  if (subcommand === "status") {
    result = getCodexStatus();
  } else if (subcommand === "exec") {
    const prompt = readPromptInput(flags);
    result = await runCodexExec({
      prompt,
      cwd: flags.cwd,
      model: flags.model,
      addDirs: flags.addDirs,
      images: flags.images,
      fullAccess: flags.fullAccess,
      ephemeral: flags.ephemeral,
      skipGitRepoCheck: flags.skipGitRepoCheck,
      timeoutMs: flags.timeoutMs,
    });
  } else if (subcommand === "resume") {
    const prompt = readPromptInput(flags);
    result = await runCodexResume({
      prompt,
      sessionId: flags.sessionId,
      cwd: flags.cwd,
      model: flags.model,
      images: flags.images,
      fullAccess: flags.fullAccess,
      ephemeral: flags.ephemeral,
      skipGitRepoCheck: flags.skipGitRepoCheck,
      timeoutMs: flags.timeoutMs,
    });
  } else {
    throw new Error(`Unknown subcommand: ${subcommand}`);
  }

  console.log(JSON.stringify(result, null, 2));
  process.exit(result.ok ? 0 : 1);
}

const isEntrypoint =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isEntrypoint) {
  runCli().catch((err) => {
    console.log(
      JSON.stringify(
        {
          ok: false,
          error: err instanceof Error ? err.message : String(err),
        },
        null,
        2
      )
    );
    process.exit(1);
  });
}
