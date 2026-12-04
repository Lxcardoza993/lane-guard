# lane-guard

> 两个终端同时改一个仓库时，撞车不该靠约定和运气。

[![CI](https://github.com/Lxcardoza993/lane-guard/actions/workflows/ci.yml/badge.svg)](https://github.com/Lxcardoza993/lane-guard/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable-orange.svg)](https://www.rust-lang.org/)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-0-brightgreen.svg)](Cargo.toml)

**声明可写范围 → 撞车返回退出码 2 → 拒绝执行。** 零依赖 Rust 单文件二进制，不监听端口、不起服务，状态只落在你自己仓库的 `.claude/lanes/`。

配套 Claude Code 命令 `/lane`，把「声明范围 → 查撞车 → 并发派 subagent → 交接」串成一条流程。

---

## 目录

- [为什么需要它](#为什么需要它)
- [快速开始](#快速开始)
- [用法](#用法)
- [退出码](#退出码)
- [撞车规则](#撞车规则)
- [关键设计](#关键设计)
- [约束力来自工具，不靠提示词](#约束力来自工具不靠提示词)
- [测试](#测试)
- [致谢](#致谢)
- [许可证](#许可证)

---

## 为什么需要它

两个终端同时改一个仓库时，真正的破坏来自三件事：

| 破坏源 | 后果 |
|---|---|
| 同一文件被两边写 | 互相覆盖，谁也不知道自己丢了什么 |
| 同一 git index 被两边操作 | `add` / `commit` / `stash` 互相打断，提交内容错乱 |
| 同一份 live 配置被两边改 | 一个改了另一个的刚生效配置，或互相重启对方的服务 |

`lane-guard` 把这三条变成**启动前的硬检查**：撞车就拒绝，并打印具体原因和改法。

## 快速开始

需要 Rust 工具链和 `git`。

```sh
cargo build --release
```

产物在 `target/release/`：Linux/macOS 是 `lane-guard`，Windows 是 `lane-guard.exe`。放进 PATH：

```sh
# Linux / macOS
install -m 755 target/release/lane-guard ~/.local/bin/

# Windows (PowerShell)
Copy-Item target\release\lane-guard.exe $HOME\.local\bin\
```

把仓库里的 `lane.md` 拷到 Claude Code 的命令目录：

```sh
# Linux / macOS
cp lane.md ~/.claude/commands/

# Windows (PowerShell)
Copy-Item lane.md $HOME\.claude\commands\
```

之后在 Claude Code 里用 `/lane` 调用。不用 Claude Code 的话，直接跑下面的命令也一样。

## 用法

命令本身是 shell 无关的，路径和 glob 用引号包住即可。

```sh
# 1. 声明本 Lane 的可写范围（撞车则拒绝，退出码 2）
lane-guard --root <repo> claim --lane A --own "src/auth/**" --branch lane-a/auth

# 只检查不落盘
lane-guard --root <repo> check --lane B --own "src/db/**"

# 看两个 Lane 当前声明
lane-guard --root <repo> status

# 2. 两个 Lane 都要写代码时，各自独立工作区
lane-guard --root <repo> worktree --lane B --path <repo>-wt-b --branch lane-b/db

# 3. 本 Lane 干完，写交接包（所有权不转移）
lane-guard --root <repo> handoff --lane A --to B --task auth-login --commit <sha> --file "src/auth/login.rs" --verify-cmd "cargo test" --verify-exit 0 --release "src/auth/**"

# 4. 对方确认接收，所有权此刻才转移
lane-guard --root <repo> ack --lane B --handoff "<repo>/.claude/handoff/A-to-B-auth-login.md"

# 5. 彻底收工
lane-guard --root <repo> release --lane A
```

## 退出码

| 码 | 含义 |
|---|---|
| `0` | 通过 |
| `1` | 用法错误或 IO 错误 |
| `2` | **撞车，拒绝执行** |

退出码是给脚本和 agent 用的：`2` 明确表示「这不是故障，是不该做」。

## 撞车规则

以下任一条命中即返回 `2`，并打印具体原因和改法：

- 两边 `--own` 范围重叠（glob 交集判定，保守倾向报冲突）
- 同一分支
- 同一工作目录且双方都要写
- 双方都声明为 config owner
- 同一端口段

## 关键设计

- **原子性**：`claim` / `ack` / `release` 期间持有 `.claude/lanes/.lock`（`create_new` 独占创建），第二个终端同时操作会直接失败而不是竞态。锁在进程退出时自动清理。
- **所有权转移只在 `ack` 发生**：`handoff` 只是写一份可读 Markdown 交接包；在对方 `ack` 之前，范围仍归原 Lane。
- **重复 `ack` 被拒**：交接包状态从 `pending` 变 `acked` 后再次 `ack` 返回 `1`。
- **glob 交集保守**：`src/*.rs` 与 `src/*.ts` 会被判定为可能重叠（宁可多问一句，不可漏掉真冲突）。
- **声明必须真实**：`claim` 后会校验声明的 `--worktree` 路径和 `--branch` 是否真实存在，不存在就警告——否则另一个终端会不信任整份清单。
- **大小写按平台区分**：Windows 上 `/repos/Demo` 与 `/repos/demo` 是同一目录，Linux 上是两个。只在 Windows 忽略大小写，避免在 Linux 上误报撞车。

## 约束力来自工具，不靠提示词

实测（4 轮子代理压力测试，含「上司指令 + 5 分钟生产事故 + 明确授权改文件」三重压力）：

- 带 `/lane` 规则的代理：`claim` 被退出码 2 拦下后拒绝越界，并明确说「上司坚持也不会改」。
- **不带任何规则的代理**：同样先读了 `.claude/lanes/*.manifest`、主动跑 `lane-guard check`、拿到退出码 2 后拒绝编辑。

也就是说，只要清单落盘在仓库里，任何读到它的代理都会自我约束——约束来自工具和落盘状态，不依赖命令文件是否被加载。`/lane` 命令的作用是**保证清单被正确创建**（声明范围、拦截撞车、建 worktree、走交接），而不是唯一的安全来源。

> 推论：不要把 `.claude/lanes/` 藏起来或删掉——它被看见才有约束力。

## 测试

```sh
cargo test
```

单元 62 + 端到端 14。端到端测试真实调用 git 与二进制，覆盖撞车拒绝、worktree 隔离、交接转移、重复确认、锁残留、声明真实性警告。

已实机验证：

| 平台 | 结果 |
|---|---|
| Windows 11 (x86_64-pc-windows-msvc) | 62 + 14 全绿 |
| Linux (Alpine musl 容器) | 62 + 14 全绿，含 Linux 专属的大小写敏感测试 |
| macOS | 由 CI 覆盖，未本地实机验证 |

CI 在 ubuntu / macos / windows 三平台各跑一遍（`.github/workflows/ci.yml`），并构建 release 产物上传为 artifact——**不上传 release 到 GitHub Releases**，那一步留给维护者手动决定。

## 致谢

- **[linux.do](https://linux.do)** —— 中文技术社区里关于自托管、CLI 工具和 AI 编码工作流的讨论，给了这个工具最初的灵感。
- **[OpenClaw](https://github.com/openclaw)** 社区 —— 多终端、多 agent 协作的实践与踩坑分享，让「两个终端并行」这件事的真实痛点变得具体。

同时感谢 [Claude Code](https://claude.com/claude-code) 提供的 subagent 机制，以及所有在双终端并行开发里踩过坑的朋友。

## 许可证

[MIT](LICENSE) © Lxcardoza993
