# Spore（孢子）

[English](README.md) · **简体中文** · [官网](https://spore-lang.dev/zh/) · [示例](examples/README.md) · [语言规范](https://github.com/spore-lang/spore-spec)

**Spore 是一门依赖类型编程语言。程序、规格和证明都用 Spore 写。**

把一个函数交给同事或 AI 编程助手重写，哪些行为必须保持不变？在 Spore 里，你可以先把要求写进签名，在实现的位置留一个洞。填好洞后，编译器会检查原来的证明是否仍然成立。

> **研究预览版。** 语言和工具仍在实验阶段，请使用与示例同一版本的编译器。[Spore 验证了什么？](docs/verification.md)

## 一个「孢」字，分两次读

「孢」的 UTF-8 编码是 `E5 AD A2`。假设第一次只读到 `E5 AD`，第二次才读到 `A2`，解码器最后的状态和一次读完这三个字节一样吗？

[流式解码器](examples/formats/text/src/utf8.sp)里有一条更一般的证明：**从任意给定的状态出发，把两段字节依次读入，和拼起来一次读完，得到的状态相同。**

```spore
pub fn chunks(state: Decoder, a: List[os.Byte], b: List[os.Byte]) -> (
    feed(state, List.append[os.Byte](a, b)) ~= feed(feed(state, a), b)
) { List.fold_left_append[os.Byte, Decoder](step, state, a, b) }
```

`chunks` 是一个普通的 Spore 函数。返回类型写出要证明的等式，函数体借用[标准库里关于列表折叠的定理](stdlib/builtin.sp)完成证明。Spore 编译器直接检查这段证明，无需外部证明助手。

这条定理排除了分块方式对结果的影响。不过，如果解码器每次都把同一种非法编码当成合法编码，这个等式依然可能成立。

准备好 Rust 1.95 或更新版本，就可以从源码检查这条证明，运行[格式库测试](examples/formats/README.md)：

```sh
git clone https://github.com/spore-lang/spore.git
cd spore
cargo run --locked -p spore -- check examples/formats/text/src/utf8.sp
cargo test --locked -p sporec-driver --example formats
```

## 改一行，让证明失败

在 [grow.sp](examples/grow.sp) 里，第一个签名要求 `grow` 返回整数。第二个签名写明了**究竟该返回哪个整数**。

```spore
fn grow(n: Int) -> Int { n + 1 }

fn grows_by_one(n: Int) -> (grow(n) ~= n + 1) { refl(n + 1) }

fn main() -> Int { grow(41) }
```

```sh
cargo run --locked -p spore -- run examples/grow.sp
```

程序输出 `42`。证明对任意整数 `n` 都成立：展开 `grow(n)` 后，等式两边都是 `n + 1`，用自反性 `refl` 就能证明。现在**只改 `grow` 的函数体**，重新运行上面的命令：

| 函数体 | 结果 |
| --- | --- |
| `@{}` | `unsolved_hole`：这里留了一个洞，实现还没写完。 |
| `n + 2` | `type_mismatch`：返回值仍然是整数，但原来的证明不成立了。 |
| `n + 1` | 证明通过，程序输出 `42`。 |

也可以把 `grow` 的函数体留成 `@{}`，把 [Spore Skill](skills/spore/SKILL.md#fill-a-hole-under-a-fixed-specification) 交给编程助手，让它试试：

> 只填 `examples/grow.sp` 里的洞，保留所有签名和证明。运行 `cargo run --locked -p spore -- check examples/grow.sp`，把改动给我看。

`skills/` 下提供两个自包含的用户 Skill（可直接复制或安装到编程助手的 skills 目录；仓库内部的维护者 Skill 单独放在 `.agents/skills/` 下）：

- [`skills/spore`](skills/spore/SKILL.md) — 编写、调试与证明 Spore 程序（`*.sp`、`spore.toml`、`# /// script`、证明与 `@{}` 填洞）。
- [`skills/spore-verify`](skills/spore-verify/SKILL.md) — 将 Spore 作为面向非 Spore 代码库的独立形式化规格与 L1/L2 批量差分验证工具。

也可以[只验证候选表达式，不改文件](docs/hole-report.md)。先从 `spore check --json examples/grow.sp` 取出洞的 ID，再运行 `spore check-fill examples/grow.sp --hole ID --expr 'n + 1'`。

审阅改动时，别忘了核对原来的要求。哪怕有人[把要求改成了「结果等于它自己」](docs/verification.md#what-if-the-specification-is-wrong)，证明也能通过。

## 再试三个实验

- **超时了，谁来关掉刚打开的资源？** [两次竞争](examples/README.md#cancel-an-acquisition)都是超时方胜出。一次不需要清理，另一次宿主已经打开了资源，必须先释放。运行 `cargo run --locked -p spore -- run examples/cancellation.sp` 对比两条执行记录。
- **运行时用不到的证明，可以不检查吗？** 改动 [`Option` 的 `chain` 函数](examples/README.md#check-the-laws-of-a-family)，让其中一个分支丢弃输入。返回类型仍然匹配，但左单位律不再成立。标记为 `erased` 的证明字段也必须先通过检查，运行时才能省去。
- **槽位又被占用了，旧句柄还能用吗？** [缓冲区和时钟服务](examples/platform/README.md#combine-a-buffer-service-and-a-clock)关闭缓冲区后复用原来的槽位。即使槽位编号再次有效，宿主也会拒绝旧句柄。

在 Unix 上，运行 `cargo run --locked -p spore-batch --example report`，把一个子进程和两项 CPU 计算组合起来。[批处理宿主](examples/batch/README.md)为每个实例授权一个工具。程序通过[有限流消费器](examples/streams/src/stream.sp)读取数据，返回 `30`。

还可以[运行四个应用](examples/applications.md)：比较 SemVer 版本号，定位非法 UTF-8，用 Sprout 并行执行检查，或看看如何证明把表达式编译成栈指令不会改变求值结果。

## 语言设计

- **整组声明，逐臂匹配。** 用 `type Flag { cases { Off; On; } }` 声明分支，用 `match x { Flag.Off {} => false, Flag.On {} => true }` 匹配。`cases {}` 显式声明零个分支，`type T {}` 则是空记录。`cases` 是上下文关键字，`case` 是普通名字。
- **类型可以依赖值。** 例如，精化类型 `Int.NonZero` 用 `when` 要求除法的调用方提供除数非零的证据。用 `~=` 表达相等，也可以用[立方路径](examples/paths.sp) `~~` 描述两个端点之间的联系。
- **决定证明能展开哪些定义。** 在 `grow` 所属的模块里，证明可以展开函数体。写 `pub fn grow` 时，调用方可以使用 `grows_by_one` 这样的公开定理。写 `pub open fn grow` 时，调用方还可以展开函数体。每个辅助函数都要单独标记 `open` 才能跨模块展开，不写 `pub` 就仍是私有名字。
- **从签名就能看出纯度。** `->` 表示纯且终止的计算，可在类型中求值。`~>` 允许修改状态、调用宿主和一般递归。[高阶函数](examples/tick.sp)还可以用 `-[p]->` 让纯度取决于传入的回调。
- **先描述任务，再执行。** `task { ... }` 和 `await` 构造一棵纯任务树。运行时，`task.run` 和[驱动](examples/platform/README.md#implement-a-driver)协作处理请求、取消和清理。应用能使用哪些 I/O 操作，由它选择的 [Platform](examples/platform/README.md) 提供。

## 安装与使用

可安装[原生发行版](docs/release.md#consuming-published-releases)，或运行 `uv tool install 'spore-lang==0.0.1a6'`。`sync`、`remove` 和 `uninstall` 需要 `0.0.1-alpha.5` 或更新版本。如果想从源码安装，请在仓库根目录运行：

```sh
cargo install --path crates/spore --locked
spore check --verbose examples/algebra.sp
spore run examples/platform/spore.toml -- hello
spore doc List.fold_left_append -l zh-Hans
spore doc -l zh-Hans -f html -o stdlib.html
```

一次安装提供六个入口：`sp` 是 `spore` 的简写，`spx` 和 `sporex` 等同于 `spore x`，`spc` 是[编译器 `sporec`](examples/applications.md#export-a-scalar-function-to-c) 的简写。短命令启动同目录的程序，不依赖 shell 别名或 `PATH` 中的同名工具。请把它们放在一起。如果有命令重名，可以在安装时加 `--bin spore`，只安装 `spore`，仍可使用 `spore x`。

用 `sporec build --wasm` 可以把纯标量函数导出成独立的 [WebAssembly 模块](examples/applications.md#export-a-scalar-function-to-webassembly)。
使用 [`--wasm-batch`](examples/applications.md#process-columns-of-inputs-in-webassembly) 可以按列传入多组参数，逐行读取状态和结果。

```sh
sp c examples/grow.sp           # 检查
sp r examples/grow.sp           # 运行，输出 42
sp t examples/exprc.sp          # 测试
sp b examples/exprc.sp          # 构建
spx ./examples/platform --help  # 应用原样输出 --help
spc run examples/grow.sp        # 参考解释器
```

[标准库](stdlib/)自动加载的 `builtin` 提供精确有理数 `Rat`、Unicode 标量 `Scalar` 和可选值 `Option`。用 `import numeric;` 进行定宽整数和浮点运算，用 `import os;` 处理字节路径和目录，用 `import task;` 组合任务和清理操作。Unix 下的[目录读取示例](examples/README.md#read-directory-metadata)需要通过 `--allow-file-read` 显式授权。`basic-cli` 是独立的平台包。

**随附模块都处于实验阶段。** 公开名称和签名可能改变，不保证先经过弃用期。请把编译器和随附的标准库固定在同一提交。`spore doc -f json` 离线列出公开 API 和已有的弃用说明，添加 `-l zh-Hans` 可查阅简体中文手册。新工具链从 `0.0.1-alpha.1` 开始，Python 包版本写作 `0.0.1a1`。[PyPI 0.0.3](https://pypi.org/project/spore-lang/0.0.3/) 虽然版本号更高，却是旧实现。

用 `spore audit PATH` 检查公理、外部声明及其依赖，无需执行程序。[用 Spore 实现标准输出](examples/write-cli/README.md) 演示了如何声明 `extern fn`，以及如何用 `--host` 绑定实现。

`spore check`、`spore test` 和 `spore run` 接受项目目录，默认使用当前项目。检查和测试不需要宿主。`spore test` 运行应用或指定文件中签名为 `fn test_*() -> Bool` 的纯函数，不调用 `main`。找不到测试、签名不符或测试返回 `false` 都会使命令失败。

大型测试集可以用 `spore test --native [PATH]` 把相同的测试编译成一个原生程序。每个测试使用独立的运行时，没有平台绑定。总耗时包含编译，程序大小受原生模板容量限制。省略 `--native` 时使用解释器。

### 运行脚本

`spore run --script examples/grow.sp` 默认以原生编译（Unix 上默认复用[原生缓存](#配置本机缓存)）运行独立 `.sp` 文件；需要参考解释器时显式加 `--interpret`。普通单文件不需要额外配置。需要接收参数或使用 I/O 时，像 [argc.sp](examples/scripts/argc.sp) 一样，在第一条声明或导入前写一段 TOML 注释：

```spore
#!/usr/bin/env -S spore run --script
# /// script
# requires-spore = ">=0.0.1-alpha.1"
# platform = "basic-cli"
#
# [dependencies]
# basic-cli = "=0.0.1-alpha.4"
# ///
```

在 Unix 上，使用本仓库构建的 `spore`。已发布的编译器 `0.0.1-alpha.2` 虽满足脚本头的版本条件，但仍要求旧语法：

```sh
spore fetch --locked --script examples/scripts/argc.sp
spore check examples/scripts/argc.sp
spore test examples/scripts/argc.sp
spore run --script examples/scripts/argc.sp status --json  # 输出 2
./examples/scripts/argc.sp --help                         # 输出 1
spx examples/scripts/argc.sp --help                       # 输出 1
spore build examples/scripts/argc.sp -o target/argc
```

带有前导 `# /// script` 块的单文件会被 `check`、`test`、`run`、`build`、`fetch`、`sync`、`update`、`why` 和 `spx` 自动识别；在 shebang 中、需要把路径后的全部参数（含 `--`、`--fetch`、`--interpret` 和 `--allow-*`）原样交给应用时，或需要脱离外围项目运行普通 `.sp` 文件时，显式传入 `--script`。

`requires-spore` 在 `spore.toml`（`[package]`）和 `# /// script` 中都只检查当前版本，不自动安装编译器。脚本头也支持可选的 `entry`（默认 `main`）和 `platform-packages`，与 `spore.toml` 保持一致（见[清单 Schema](schemas/spore-manifest.schema.json)、[脚本元数据 Schema](schemas/spore-script.schema.json) 与[锁文件 Schema](schemas/spore-lock.schema.json)）。平台必须列为直接依赖。相对路径和同目录模块从脚本所在目录解析，不读取外围项目的清单和锁。在脚本头中添加或修改索引依赖后，运行 `spore sync --script FILE.sp`，把 `FILE.sp.lock` 和脚本一起提交。检查、测试、运行和构建都保持离线。

宿主授权写在脚本路径**之前**。内联清单不能授权。只有信任脚本首行时才用 `./` 直接执行，因为操作系统允许它指定命令和选项。

### 创建 Unix 项目

Spore `0.0.1-alpha.6` 与 `basic-cli` `0.0.1-alpha.4` 配套使用。迁移旧项目时请同时更新两者。`Str.scalars` 现在返回 `List[Scalar]`，可以用 `Scalar.to_int` 取得码点。`Byte` 是 `numeric.U8` 的别名。字节字面量写作 `255u8`，用 `numeric.U8.to_int` 转为整数。缓冲区分配和读取返回 `Option`。

项目模板声明 [basic-cli](https://github.com/spore-lang/basic-cli) `=0.0.1-alpha.4`，并附带 `spore.lock`。首次 `fetch` 需要 Git 和网络来获取锁定的源码，但不查询 [Spore 包索引](https://github.com/spore-lang/spore-registry)。此后 `check`、`test`、`run` 和 `build` 都校验[本地源码](examples/platform/README.md#package-sources)，不调用 Git，也不自动下载依赖。

```sh
spore new hello-app
spore fetch hello-app
spore check hello-app
spore test hello-app
spore run hello-app
spore build hello-app
./target/hello-app
```

用 `spore search` 浏览索引，或用 `spore search cli --json` 查看名称匹配的版本、来源和摘要，不下载包源码。[同名库与工具](examples/platform/README.md#one-package-with-a-library-and-tool)按发布目标显示为 `library`、`platform` 和 `tool`。旧版依赖记录仍显示为 `package`。

用 `spore add 包名[@版本要求]` 添加索引中的包，用 `spore remove 包名` 移除直接依赖。如果其他依赖仍然需要这个包，锁文件会保留它。

手动修改 `spore.toml` 后，运行 `spore sync` 补齐源码并同步 `spore.lock`，优先保留已锁定的版本。两个文件一起提交。CI 中用 `spore sync --locked`（等同于 `spore fetch --locked`）恢复已审核的依赖图，不改锁、不查索引。要主动升级到较新的兼容版本，用 `spore update`。也可以使用[本地路径和固定 Git 提交](examples/platform/README.md#package-sources)。

用 `spore sync --dry-run --json` 预览锁文件变化，不改项目文件，也不下载包源码。如果只改了版本要求，选中的版本不变，结果可能是 `lock_changed: true`，但 `changes` 为空。

用 `sp why basic-cli hello-app` 查看哪些依赖约束选中了这个平台。模板指定了精确版本，`spore update` 不会自动改动它。升级旧项目时，先[迁移源码并修改 `spore.toml` 里的版本要求](examples/platform/README.md#package-sources)，保留旧锁，用 `spore update --dry-run hello-app` 预览，再用 `spore update hello-app` 应用。预览会查询索引，但不下载包源码，也不改项目文件。

索引启用[签名发布](examples/platform/README.md#signed-publication)后，已登记的包和工具可以用 `spore publish --dry-run` 预览当前提交。`spore publish` 推送签名标签，另行提交签名请求并等待验收。只有索引收录才算发布。没收到回执时，用 `spore publish --status` 查询。

### 不添加依赖，直接运行工具

使用 Spore `0.0.1-alpha.6` 时，在仓库根目录依次运行 `spore fetch --locked examples/semver` 和 `spx ./examples/semver compare 1.0.0 2.0.0` 来体验本版 [SemVer](examples/platform/README.md#registry-tools)。

注册表中的 `semver@0.0.1-alpha.2` 锁定了 `basic-cli` `0.0.1-alpha.3`。下方的注册表示例使用 Spore `0.0.1-alpha.5`。

```sh
spore search semver --json
spore install semver                      # 只构建，不执行
spx semver compare 1.0.0 2.0.0            # 离线输出 less
spx semver validate 1.0.0                 # 离线输出 valid
```

再次运行 `spore install semver` 即可升级离线默认版本。优先选最新的有效稳定版，没有稳定版时才选预发布版。指定精确版本（如 `semver@0.0.1-alpha.2`）不会改变默认版本。两种安装方式都不改项目文件或 `PATH`。

`spore uninstall semver` 卸载这个工具的所有已安装版本。只卸载一个版本，用 `spore uninstall semver@0.0.1-alpha.2`。卸载默认版本后，Spore 不会自动改用其他版本；重新运行 `spore install semver` 即可设置默认版本。卸载全程离线，保留共享缓存。

`spx name` 不自动下载，也不查找本地同名程序。`spx --fetch name` 会获取**并运行**索引工具，请先确认名称和来源。授权选项要写在目标**之前**。`spx semver --help` 把 `--help` 传给 SemVer，`spx --help` 则查看运行器帮助。选中的版本和提交号写到标准错误，标准输出和退出码留给应用。

### 为当前机器构建程序

```sh
spore build examples/exprc.sp -o target/exprc
target/exprc
spore build examples/platform -o target/echo
target/echo hello
```

`spore build` 检查入口、证明和宿主接口，然后生成机器码，不执行应用。安装好的 `spore` 自带编译器和运行时。构建应用不需要另外安装 Rust 或链接器。未指定 `-o` 时，输出到 `target/<名称>`。再次构建可以替换能识别的 Spore 产物，不会覆盖无关文件。

`spore run` 默认编译并运行原生代码。禁用原生缓存或缓存不可用时，使用临时可执行文件。要对照参考解释器的结果，显式运行 `spore run --interpret examples/exprc.sp`。原生编译失败时不会切换执行方式。容量限制和独立的标量 C 接口见[原生构建说明](examples/applications.md#build-machine-code)。

未选择平台的单文件编译后不具备宿主能力。平台脚本和项目每次启动时，按构建时[选定的规则](examples/platform/README.md#run-a-unix-basic-cli-application)和本次实参授权。不要给不可信的参数授予执行权限。macOS 上用 `/usr/bin/codesign` 做临时签名和验证，发行签名与公证仍需另行处理。

### 配置本机缓存

在 Unix 上，Spore 默认在 `~/.cache/spore` 复用无警告的检查结果（`check`）和原生构建（`native`）。无需创建配置文件。要只缓存检查结果，在 `~/.config/spore/config.toml` 中写入以下配置。

```toml
[cache]
enabled = ["check"]
```

`enabled` 列出要启用的缓存。`["native"]` 只复用原生构建，`["check", "native"]` 指定这两种，`[]` 全部关闭。省略 `enabled` 会启用所有可用缓存。可用 `dir` 指定工作树之外的可信绝对路径。

单次命令可用 `SPORE_CACHE` 覆盖整个列表，名称用逗号分隔。单独用 `all` 全开，`off` 全关。`SPORE_CACHE_DIR` 只覆盖目录。旧的分项环境变量不再生效。

```sh
SPORE_CACHE=check,native spore cache stats
SPORE_CACHE=off spore check examples/exprc.sp
SPORE_CACHE=check SPORE_CACHE_DIR="$HOME/.cache/spore-ci" spore check examples/exprc.sp
```

`spore` 和 `sporec` 每个进程读取一次用户配置。项目文件和包存储目录 `SPORE_HOME` 都不提供缓存设置。在 `[cache]` 下，`report = true` 把命中情况写到标准错误，`read-only = true` 禁止写入和刷新访问时间，`salt = "ci"` 可隔离不同构建的指纹。这些选项对两种缓存都生效。`spore cache stats` 以 JSON 显示生效的列表、目录和用量。

两个缓存子目录都必须由当前用户所有且仅本人可访问。校验和能检测意外损坏，所有可写入缓存的程序仍须可信。缓存不可用时照常编译。

### 在工作树之间共享原生构建缓存

原生 `run`、`build` 和 `x` 每次先读取源码图、校验锁定依赖，再按本次权限选择宿主。工具链、模块名和源码内容、清单、锁定来源、宿主接口及授权规则都相同，且无警告构建的可执行文件通过校验时，才跳过类型检查、证明检查和降级。即使只改了会被擦除的证明，也会使这次命中失效。

`run` 直接启动校验通过的文件，`build` 输出独立文件。缓存不提供运行时权限或执行结果。`test` 和 `run --interpret` 始终检查源码。

`spore-native-v1/` 的默认预算为 512 MiB，可用 `[cache]` 下的 `native-bytes` 调整。写入和 `spore cache gc` 优先回收旧条目，跳过正在运行的程序，因此缓存可能暂时超出预算。用 `spore cache gc --dry-run` 预览回收量。统计结果的顶层用量字段对应原生缓存。

### 复用成功的检查

`spore check`、`spore watch` 和 `sporec check` 每次都重新确定输入。工具链、有序模块名、源码字节、入口、清单和锁定依赖全部匹配时，可以复用上次无警告的成功结果。命中后按当前格式输出。错误和警告都不会写入缓存。使用 `--verbose` 或 `SPORE_CACHE=off` 可强制完整检查。

启用检查缓存时，`spore watch` 还可以在编辑后复用高阶函数的终止性分析。语言服务器在内存中保留一份同类快照，关闭最后一个文档时释放。两者仍会检查当前声明并重新生成诊断。

`spore-check-v1/` 按首字节分组，每组最多保存 128 个指纹，组满时替换最早写入的记录。指纹总计最多 1 MiB，独立于原生缓存的回收机制。用量见 `spore cache stats` 的 `check` 字段。

## 验证边界与开放问题

`spore check` 直接检查 `.sp` 文件里的证明。编写、检查和运行 Spore 程序都不需要安装 Agda。

语言设计者用 [Agda](https://github.com/spore-lang/spore-spec/tree/main/proofs) 证明 Spore 核心演算和运行时语义模型的性质。[符合性套件](https://github.com/spore-lang/spore-spec/tree/main/spec/conformance)把[编译器的实际结果](tools/conformance/README.md)与规范预期逐项对照。目前还没有覆盖 Rust 编译器和运行时的端到端正确性证明。

我们正在探索两个问题：

- 填洞时，开发者和编程助手需要看到哪些上下文，才能在不修改要求的前提下完成实现？
- 当多层任务相互竞争，甚至在清理期间还有其他应答到达时，怎样证明执行器始终遵守取消模型？

可以查阅[验证结果与前提](docs/verification.md)。如果检查结果出乎意料，欢迎[提交最小复现](https://github.com/spore-lang/spore/issues)，附上命令、版本和预期结果。安全问题请[私下报告](SECURITY.md)。

## 参与开发

[编译器](crates/sporec-driver)的[原生后端](crates/sporec-codegen)和 [Rust 解释器](crates/sporec-interp)共用[执行契约](crates/sporec-exec)。本仓库还包含[命令行工具](crates/spore)、[语言服务器](crates/spore-lsp)和[标准库](stdlib/)。[语言规范](https://github.com/spore-lang/spore-spec)独立维护。[自举目录](bootstrap/README.md)包含用 Spore 编写的实验性 Core 解释器。最初的引导编译器保存在 `archive/bootstrap-v0` 标签下。

包索引集成测试需要 Git 和 GnuPG（`gpg`、`gpgconf`）。测试使用临时签名密钥，不需要个人密钥或索引账号。

```sh
mise install
mise run setup
mise run check
mise run test
```

[贡献指南](AGENTS.md) · [设计演进](EVOLUTION.md) · [MIT 许可证](LICENSE)
