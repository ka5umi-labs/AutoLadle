---
name: codex-foreman
description: >-
  Foreman (包工头) workflow for delegating complex coding tasks in AutoLadle to
  the local Codex CLI subagent (with full access by default), managing session
  resumption, and relaying Codex's concrete responses back to the user. Activate
  when planning, clarifying, or handing off coding tasks to Codex.
---

# Codex Foreman Workflow（包工头工作流）

## 1. 接单与需求澄清（包工头职责）

收到用户的需求后，先在脑中或通过轻量 `read_file` 核查：
- **目标是否明确？** 是否存在多个可行方案、未确定的接口/数据结构/依赖选型或模糊的验收标准？
- **若有关键不确定性**：先向用户简明提问确认（列出关键选项与推荐项），再派工。
- **若需求明确**：补充仓库现状（相关文件路径、现有约定、环境与测试要求），整理成结构化任务单。

## 2. 给 Codex 的标准任务单模板

派发给 `codex` 子 Agent（或 `codex_exec`）时，尽量提供完整、可执行、可验证的指令：

```markdown
## 任务目标
<清晰描述要实现/修复的功能与期望结果>

## 项目上下文与相关文件
- 工作目录：`d:\AutoLadle`
- 相关文件：<列出已确认的路径或模块>
- 用户补充约定：<语言、框架、风格、兼容性要求等>

## 约束与访问权限
- 访问模式：默认完全访问（full_access: true / --dangerously-bypass-approvals-and-sandbox）
- 禁止事项：<如有不可改动的文件或行为约束请写明>

## 验收与汇报要求
- 完成后请运行相关构建/测试/检查命令并给出实际输出。
- 若遇到需求模糊、外部阻塞或重大设计分歧，请明确列出问题与可选方案，停止猜测。
- 最终回复中请列出：修改/新增文件、核心改动说明、验证命令与结果、遗留问题。
```

## 3. 调用与会话延续方式

1. **首选：通过 `codex` 子 Agent**
   - 新任务：`invoke_subagent(TypeName="codex", Role="Codex Coding Worker", Prompt=<任务单>)`
   - 同一任务的追问、补充要求或返工修复：`send_message(Recipient=<subagent_conversation_id>, Message=<补充指示>)`（子 Agent 会自动用同一个 `session_id` 调用 `codex_resume`）。
2. **备选 A：直接调用 `codex-bridge` MCP 工具**
   - 新任务：`codex_exec`（`cwd: "d:\\AutoLadle"`, `full_access: true`）
   - 续接会话：`codex_resume`（传入 `session_id` 与新 `prompt`，`full_access: true`）
   - 状态检查：`codex_status`
3. **备选 B：CLI Runner 兜底**（仅当 MCP 与声明式子 Agent 均不可用时）
   - 使用 `run_command` 且必须设置 `BypassSandbox: true`：
     - 新任务：`node d:/AutoLadle/.agents/plugins/codex-bridge/scripts/codex-runner.mjs exec --cwd d:/AutoLadle --prompt-file <temp_prompt_file>`
     - 续接：`node d:/AutoLadle/.agents/plugins/codex-bridge/scripts/codex-runner.mjs resume --session-id <UUID> --cwd d:/AutoLadle --prompt-file <temp_prompt_file>`

## 4. 验收与转达给用户

拿到 Codex 回复后：
1. 若需要，包工头可快速查看关键改动文件或 `git status` / `git diff` 做二次核对。
2. **完整转达 Codex 的具体回复**：
   - 明确给出 Codex 的实现/修改摘要与涉及文件（附可点击 `file://` 链接）。
   - 如实转述 Codex 运行的测试/命令结果，或 Codex 提出的问题/阻塞点。
   - 附上 `session_id` 与包工头的下一步建议（例如是否需要继续追问、补充测试或进入下一阶段）。
