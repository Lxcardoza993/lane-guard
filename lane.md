---
description: 并发派发 subagent。单终端时直接派；两个终端并行时先声明可写范围、查撞车，再派
argument-hint: "[--lane A|B] [--own <glob>...] [--ro <glob>...] [--branch <名>] [--worktree <路径>] [--task <id>...] [--max-agents N] [--dry-run]"
---

# /lane — 并发 subagent 派发

把「$ARGUMENTS」里的任务并发派给多个 subagent。**先判断当前是单终端还是双终端，模式不同。**

前置条件：仓库里已有 `lane-guard` 可执行文件（在 PATH 里）。没有就先看 README 装。

## 第一步：看有没有别的 Lane 在声明所有权

仓库根目录记作 `<root>`（当前工作目录所在仓库根）。执行：

```
lane-guard --root <root> status
```

### 情况 A：两个 Lane 都「未声明」→ 单终端轻量模式

直接派发，不写清单、不建 worktree。只需在每条 subagent prompt 里写明它能写哪些路径（从任务描述里读出来，读不清就问用户）。

### 情况 B：已有 Lane 声明 → 双终端模式，必须走归属检查

先声明本 Lane 范围，**派任何 agent 之前**：

```
lane-guard --root <root> claim --lane A --own "src/auth/**" --branch lane-a/auth
```

- `--own` 必须至少给一个，否则工具直接失败——**不要猜范围，先问用户或从任务描述里读出来**。
- `--worktree`：两个 Lane 都要写代码时必须各自独立工作区。
- 只想先看会不会撞车、不落盘：用 `check` 代替 `claim`。
- 工具在两边 `--own` 重叠、同一分支、同一工作目录都要写、双 config owner、同端口段时**拒绝并返回退出码 2**。
- 撞车时**停下报告**，按工具给的「改法」调整范围或让其中一个 Lane 进 worktree，不要绕过。

退出码：`0` 通过，`2` 撞车拒绝，`1` 用法或 IO 错误。

## 第二步：并发派发

用 Agent 工具在**同一条消息里多个调用**并发派发，每个 subagent 一条独立任务：

| 任务类型 | subagent 类型 |
|---|---|
| 实现 | `general-purpose` 或 `oh-my-claudecode:executor` |
| 测试 | `test-runner` |
| 审查 | `adversarial-reviewer` 或 `feature-dev:code-reviewer` |
| 只读调查 | `Explore` 或 `code-analyzer` |

每条 prompt 必须写明：具体任务、**允许写的 glob（双终端模式就是 `--own` 那几个）**、禁止碰的路径、验收命令。

子代理硬边界：只能在声明范围内写文件。碰到共享文件（配置、锁文件、`.env`、docker-compose、live config）**停下写交接说明**，不许改、不许 PUT、不许重启共享服务。

## 第三步：汇总（判绿要有证据）

等所有 agent 返回，逐任务列：改了什么 / 验证结果（命令 + 退出码）/ 失败原因。
判绿只认退出码 0 或框架输出 `N passed, 0 failed`；**禁止**用 `pytest | tail` 这类会把退出码吞掉的管道当绿。

## 第四步：交接（仅双终端模式）

写交接包（一条命令，路径和 glob 用引号包住）：

```
lane-guard --root <root> handoff --lane A --to B --task auth-login --commit <sha> --file "src/auth/login.rs" --verify-cmd "cargo test" --verify-exit 0 --release "src/auth/**"
```

写完**所有权仍在 A**，直到 B 确认接收：

```
lane-guard --root <root> ack --lane B --handoff "<交接包路径>"
```

`ack` 才会把 `--release` 的范围从 A 挪到 B。交接包是可读 Markdown，落在 `.claude/handoff/`。

本 Lane 彻底收工：`lane-guard --root <root> release --lane A`。

## 纪律

- 关键状态落盘在 `.claude/lanes/` 和 `.claude/handoff/`，不要只留在对话里。
- **不要把 `.claude/lanes/` 藏起来或删掉**：实测任何代理只要读到清单就会自我约束（无规则的代理也会主动跑 `lane-guard check` 并遵守退出码 2）。清单被看见才有约束力。
- 私库走分支 + PR，不推 main；force push / 合并 PR / 动生产服务仍需用户明确确认。
