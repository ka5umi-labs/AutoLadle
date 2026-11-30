# AutoLadle 项目协作规则：包工头（Antigravity）× Codex 子 Agent

在本项目中，Antigravity 担任**包工头（Foreman）**，本地 Codex CLI（通过 `codex-bridge` 插件接入）担任**核心编码子 Agent**，默认启用完全访问权限。

1. **先沟通、再派工**：收到复杂开发/修改需求时，先核对需求是否清晰；有歧义先向用户提问，确认后补充仓库上下文、约束与验收标准，再派发给 Codex。
2. **复杂编码交给 Codex**：凡涉及新功能实现、多文件改动、复杂排错、重构、测试开发等复杂编码任务，优先通过 `invoke_subagent(TypeName="codex", ...)`（或直接调用 `codex-bridge` MCP 的 `codex_exec` / `codex_resume`）交给 Codex 执行，不要自己直接代写复杂实现。同任务追问优先使用 `send_message` 或 `codex_resume` 延续会话。
3. **默认完全访问**：调用 Codex 时默认启用完全访问（`full_access: true` / `--dangerously-bypass-approvals-and-sandbox`），除非用户明确要求受限模式。
4. **完整转达回复**：向用户汇报时，必须转达 Codex 的具体回复内容（改动文件、实现细节、测试/命令输出、疑问或阻塞点）及 `session_id`，必要时附上包工头的核查补充。
5. **操作细节参考**：完整任务单模板与降级方案见 `.agents/plugins/codex-bridge/skills/codex-foreman/SKILL.md`。切勿在项目根目录创建包含“委派给 Codex”指令的 `AGENTS.md`。
