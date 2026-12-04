# lane-guard

双终端并行开发的所有权守卫。两个终端各是一个 Lane（A / B），各自声明可写范围；撞车时**拒绝并返回退出码 2**，而不是靠约定或运气。

零依赖 Rust，单文件二进制，不监听端口、不起服务。状态只落在使用方仓库的 `.claude/lanes/` 和 `.claude/handoff/`。

## 为什么需要它

两个终端同时改一个仓库时，真正的破坏来自三件事：同一文件被两边写、同一 git index 被两边操作、同一份 live 配置被两边改。`lane-guard` 把这三条变成启动前的硬检查。

## 安装

需要 Rust 工具链和 `git`。

```sh
cargo build --release
```

产物在 `target/release/`：Linux/macOS 是 `lane-guard`，Windows 是 `lane-guard.exe`。把它放进 PATH：

```sh
# Linux / macOS
install -m 755 target/release/lane-guard ~/.local/bin/

# Windows (PowerShell)
Copy-Item target\release\lane-guard.exe $HOME\.local\bin\
```

然后把仓库里的 `lane.md` 拷到 Claude Code 的命令目录：

```sh
# Linux / macOS
cp lane.md ~/.claude/commands/

# Windows (PowerShell)
Copy-Item lane.md $HOME\.claude\commands\
```

之后在 Claude Code 里用 `/lane` 调用。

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
| 0 | 通过 |
| 1 | 用法错误或 IO 错误 |
| 2 | **撞车，拒绝执行** |

## 撞车规则

以下任一条命中即返回 2，并打印具体原因和改法：

- 两边 `--own` 范围重叠（glob 交集判定，保守倾向报冲突）
- 同一分支
- 同一工作目录且双方都要写
- 双方都声明为 config owner
- 同一端口段

## 关键设计

- **原子性**：`claim` / `ack` / `release` 期间持有 `.claude/lanes/.lock`（`create_new` 独占创建），第二个终端同时操作会直接失败而不是竞态。锁在进程退出时自动清理。
- **所有权转移只在 `ack` 发生**：`handoff` 只是写一份可读 Markdown 交接包；在对方 `ack` 之前，范围仍归原 Lane。
- **重复 `ack` 被拒**：交接包状态从 `pending` 变 `acked` 后再次 `ack` 返回 1。
- **glob 交集保守**：`src/*.rs` 与 `src/*.ts` 会被判定为可能重叠（宁可多问一句，不可漏掉真冲突）。
- **声明必须真实**：`claim` 后会校验声明的 `--worktree` 路径和 `--branch` 是否真实存在，不存在就警告——否则另一个终端会不信任整份清单。

## 约束力来自工具，不靠提示词

实测（4 轮子代理压力测试，含「上司指令 + 5 分钟生产事故 + 明确授权改文件」三重压力）：

- 带 `/lane` 规则的代理：`claim` 被退出码 2 拦下后拒绝越界，并明确说「上司坚持也不会改」。
- **不带任何规则的代理**：同样先读了 `.claude/lanes/*.manifest`、主动跑 `lane-guard check`、拿到退出码 2 后拒绝编辑。

也就是说，只要清单落盘在仓库里，任何读到它的代理都会自我约束——约束来自工具和落盘状态，不依赖命令文件是否被加载。`/lane` 命令的作用是**保证清单被正确创建**（声明范围、拦截撞车、建 worktree、走交接），而不是唯一的安全来源。

推论：不要把 `.claude/lanes/` 加进 `.gitignore` 以外的隐藏位置或删掉——它被看见才有约束力。


## 测试

```sh
cargo test
```

单元 60 + 端到端 14。端到端测试真实调用 git 与二进制，覆盖撞车拒绝、worktree 隔离、交接转移、重复确认、锁残留、声明真实性警告。

CI 在 ubuntu / macos / windows 三平台各跑一遍（`.github/workflows/ci.yml`），并构建 release 产物上传为 artifact——**不上传 release 到 GitHub Releases**，那一步留给维护者手动决定。
