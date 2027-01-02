# Spore（孢子）

[English](README.md) · **简体中文** · [官网](https://spore-lang.dev/zh/) · [在线试写](https://spore-lang.dev/zh/playground/) · [文档](https://docs.spore-lang.dev/zh/getting-started/) · [语言对比](https://spore-lang.dev/zh/compare/) · [示例](examples/README.md) · [语言规范](https://github.com/spore-lang/spore-spec) · [社区讨论](https://github.com/spore-lang/spore/discussions)

**Spore 是一门依赖类型编程语言。程序、规格和证明都用 Spore 写。**

## 为什么用 Spore？

把一个加一函数改成加二，它仍然返回整数。你或 AI 编程助手重写函数时，编译器怎样才能发现这个错误？在 Spore 里，可以用另一个函数的返回类型写出要求，让编译器检查证明。

```spore
fn grow(n: Int) -> Int { n + 1 }

fn grows_by_one(n: Int) -> (grow(n) ~= n + 1) { refl(n + 1) }

fn main() -> Int { grow(41) }
```

运行程序得到一个结果：`42`。检查 `grows_by_one` 则证明：对**任意整数** `n`，`grow(n)` 都等于 `n + 1`。展开 `grow` 后，等式两边是同一个表达式，因此可以用自反性 `refl` 完成证明。

## 快速开始

Spore 目前是**研究预览版**，提供 Apple Silicon Mac 和 Linux（x86_64、ARM64）的预编译包。[官方安装脚本](https://spore-lang.dev/install.sh)将命令行工具和语言服务器安装到 `~/.local/bin`。无需安装 Rust 或 Agda。想先在浏览器里试写（包括 Windows 或 Intel Mac 用户）？直接打开[在线 Playground](https://spore-lang.dev/zh/playground/)。

```sh
curl -fsSL https://spore-lang.dev/install.sh | sh
spore --version
```

如果找不到 `spore`，请将 `~/.local/bin` 加入 `PATH`。固定版本、手动下载和 uv 安装方式见[安装指南](https://docs.spore-lang.dev/zh/getting-started/)。从 PyPI 安装时请指定版本：[0.0.3](https://pypi.org/project/spore-lang/0.0.3/) 虽然版本号更高，却是旧实现。

在空目录里下载[上面的示例](https://spore-lang.dev/grow.sp)。如果已把代码保存为 `grow.sp`，跳过第一条命令。

```sh
curl -fsSLO https://spore-lang.dev/grow.sp
spore check grow.sp
spore run grow.sp
```

只把 `grow` 的函数体改成 `n + 2`，再运行 `spore check grow.sp`。编译器会在证明处报告 `type_mismatch`。改回 `n + 1`，检查就能通过。

## 语言速览

| 你关心的问题 | Spore 的表达方式 |
| --- | --- |
| 哪些输入有效？ | `Int when (self >= 0)` 要求提供整数非负的证据。 |
| 函数能做什么？ | `->` 表示纯计算且保证终止，`~>` 允许修改状态、调用宿主和一般递归。[高阶函数可以继承回调的纯度。](examples/tick.sp) |
| 哪些性质必须保持？ | 用 `~=` 表达相等，用 `~~` 描述[立方路径](examples/paths.sp)。编译器先检查[可以擦除的证据](examples/README.md#check-the-laws-of-a-family)，运行时不必保留它。 |
| 缩窄坐标精度时，怎样让包围盒仍包含原坐标？ | 从 `numeric.F64` 转为 `numeric.F32` 时[向外舍入两个端点](examples/float_bounds.sp)，再检查原坐标是否落在区间内。 |
| 实现还没写完怎么办？ | 用 `@{}` 留一个洞。通过 `spore check --json grow.sp` 查看目标，还可以[不改文件就验证候选表达式](docs/hole-report.md)。 |
| 任务取消后谁来清理？ | `task` 和 `await` 描述工作，驱动负责执行，协调[取消与资源清理](examples/README.md#cancel-an-acquisition)。 |

想看一个更实际的证明？[UTF-8 流式解码器](examples/formats/text/src/utf8.sp)证明了任意两段字节分两次读取和拼起来一次读完，解码器的最终状态相同。这个性质排除了分块边界造成的差异，但不能证明解码器恰好接受所有合法输入。

使用编程助手时，可以让它读取 [Spore 技能](skills/spore/SKILL.md)，只填洞，保留签名和证明。记得检查差异：[放宽要求](docs/verification.md#what-if-the-specification-is-wrong)也可能让检查通过。如果要用 Spore 规格对照其他语言的实现，请看 [spore-verify](skills/spore-verify/SKILL.md)。

[动手学 Spore](https://docs.spore-lang.dev/zh/language/) · [配置编辑器与排错](https://docs.spore-lang.dev/zh/tooling/) · [标准库参考](https://docs.spore-lang.dev/zh/reference/stdlib/)

## 开发应用

在新目录里创建一个 Unix 命令行项目。模板已锁定兼容的 [basic-cli](https://github.com/spore-lang/basic-cli) 平台，首次获取依赖需要 Git 和网络。

```sh
spore new hello-app
cd hello-app
spore fetch
spore check
spore test
spore run
spore build
```

`spore run` 输出 `Hello, Spore!`，`spore build` 生成 `target/hello-app`。获取依赖后，检查、测试、运行和构建都使用本地源码。

| 接下来想做什么 | 命令 |
| --- | --- |
| 查询随编译器提供的[标准库](stdlib/) | `spore doc List.fold_left_append` |
| 预览依赖变化 | `spore sync --dry-run --json` |
| 在 CI 中按锁文件恢复依赖 | `spore sync --locked` |
| 与解释器的结果对照 | `spore run --interpret` |

**使用当前仓库的源码构建？** Spore `0.0.1-alpha.6` 配套 `basic-cli` `0.0.1-alpha.4`，请[同时更新平台并迁移源码](examples/platform/README.md#package-sources)。`Str.scalars` 现在返回 `List[Scalar]`，`Byte` 是 `numeric.U8` 的别名，缓冲区分配和读取返回 `Option`。用 `Scalar.to_int` 取得码点，用 `numeric.U8.to_int` 将字节转换为整数。

### 不添加依赖，直接运行工具

`spore install NAME` 准备索引中的工具，`spx NAME` 离线运行它。本地项目使用 `spx ./path`。使用 `spx --fetch NAME` 前请确认来源，因为它会下载并立即执行工具。使用 alpha.6 时请从源码仓库运行 [SemVer 示例](examples/platform/README.md#registry-tools)：先执行 `spore fetch --locked examples/semver`，再执行 `spx ./examples/semver compare 1.0.0 2.0.0`。索引里的 `semver@0.0.1-alpha.2` 仍需 Spore alpha.5。

### 配置本机缓存

Unix 上的检查缓存和原生缓存仅供当前账号使用。用 `spore cache stats` 查看用量。脚本、包管理和缓存选项见[应用开发指南](https://docs.spore-lang.dev/zh/applications/)。

### 在工作树之间共享原生构建缓存

Spore 复用可执行文件前会重新核对源码、锁定依赖、宿主接口和权限规则，不会复用上次运行的结果。

### 复用成功的检查

只有无警告的成功检查才会写入缓存。用 `SPORE_CACHE=off spore check` 可以强制重新检查。

## 开发平台

应用在 `spore.toml` 里选择平台。平台规定应用能调用哪些接口，以及宿主怎样启动应用。启动器选择提供者来实现这些操作，并决定授予哪些权限。应用无法自行授权。

在与编译器版本匹配的[源码仓库](https://github.com/spore-lang/spore/releases)根目录里，用同一个[应用](examples/write-cli/README.md)比较选择标准输出提供者前后的差异：

```sh
spore audit examples/write-cli/app
spore audit examples/write-cli/app --host examples/write-cli/host.toml --json
spore run examples/write-cli/app --host examples/write-cli/host.toml
```

应用调用的是 `cli.write`。第一次审计显示，平台声明的 `native.write` 还没有绑定提供者。加上 `--host` 后，第二次审计能追踪到宿主操作 `stdout.write_some`，并列出所需能力 `stdout.write`。两次审计都只检查依赖。只有最后一条命令会运行应用，输出 `Hi, 孢子!`。

[平台开发指南](https://docs.spore-lang.dev/zh/platforms/) · [实现驱动](examples/platform/README.md#implement-a-driver) · [构建原生应用](examples/applications.md#build-machine-code)

## 与其他语言对比

下面从具体任务出发，介绍可以对照的机制，不做性能排名。网站上还有[带可运行示例的完整语言对比](https://spore-lang.dev/zh/compare/)（含 Koka 和 MoonBit）。

| 语言 | 熟悉的做法 | 在 Spore 里可以试什么 |
| --- | --- | --- |
| [Lean 4](https://lean-lang.org/theorem_proving_in_lean4/Tactics/) | 用证明项或策略证明定义满足某个定理。 | 像 `grows_by_one` 一样，把定理写成返回证据的函数。 |
| [Idris 2](https://idris2.readthedocs.io/en/latest/tutorial/interactive.html) | 根据类型和洞交互式地开发程序。 | 查看洞的上下文，在不改源码的情况下检查候选实现。 |
| [Agda](https://agda.readthedocs.io/en/latest/language/cubical.html) | 在 Cubical Agda 中研究相等与路径。 | 在[路径示例](examples/paths.sp)里比较 `~=` 和 `~~`。 |
| [F*](https://fstar-lang.org/tutorial/book/intro.html) 和 [Dafny](https://dafny.org/dafny/VerificationOptimization/VerificationOptimization) | 让自动求解器处理验证条件。 | 为一条定律显式提供证明，观察哪些步骤可以通过计算完成。 |
| [Rust](https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html) | 用所有权约束资源的使用。 | 观察[句柄关闭、槽位复用后](examples/platform/README.md#combine-a-buffer-service-and-a-clock)，宿主如何拒绝旧句柄。 |
| [Roc](https://www.roc-lang.org/docs/stable/langref/platforms/) | 将应用与提供外部能力的平台分离。 | 用 `spore audit` 查看外部声明和选定的提供者。 |

## 参与编译器开发

使用 [rust-toolchain.toml](rust-toolchain.toml) 指定的 Rust 工具链。从源码运行编译器并检查示例，不会替换已安装的发行版：

```sh
git clone https://github.com/spore-lang/spore.git
cd spore
cargo run --locked -p spore -- check examples/grow.sp
```

完整开发环境依次运行 `mise install`、`mise run setup`、`mise run check` 和 `mise run test`。包索引测试仅使用本地 Git 临时仓库，不需要签名密钥或索引账号。

[跟着一个程序读编译器](docs/README.md)，找到要改的模块和对应的测试。[驱动层](crates/sporec-driver)将[命令行工具](crates/spore)和[语言服务器](crates/spore-lsp)接入编译器。[原生后端](crates/sporec-codegen)和[解释器](crates/sporec-interp)共用[执行契约](crates/sporec-exec)。[实验性 Core 解释器](bootstrap/README.md)由 Spore 编写。

## 形式化验证

| 验证对象 | 验证方式 |
| --- | --- |
| 用户程序声明的性质 | `spore check` 检查程序中的证明是否符合声明的类型。 |
| 编译器可观察的行为 | [符合性套件](tools/conformance/README.md)将编译器结果与[规范案例](https://github.com/spore-lang/spore-spec/tree/main/spec/conformance)对照。 |
| 核心演算与运行时模型的性质 | 语言设计者用 [Agda](https://github.com/spore-lang/spore-spec/tree/main/proofs) 检查关于这些模型的证明。 |

目前**没有覆盖 Rust 编译器或运行时的端到端正确性证明**。详见[验证结果与前提](docs/verification.md)。

## 社区与许可证

欢迎到 [GitHub Discussions](https://github.com/spore-lang/spore/discussions) 提问、讨论类型系统与证明设计或分享作品。[报告问题](https://github.com/spore-lang/spore/issues)时请附上命令、版本、预期结果和最小复现。安全问题请[私下报告](SECURITY.md)。

[贡献指南](docs/README.md) · [设计演进](EVOLUTION.md) · [发布流程](docs/release.md) · [MIT 许可证](LICENSE)
