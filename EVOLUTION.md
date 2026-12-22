# 项目演进

## 初始意图

软件开发的核心工作是表达意图，但类型签名、文档、测试和口头约定常常各说一部分。
Spore 希望把意图作为一等公民，让函数签名携带蓝图，hole 表达尚未完成的部分，
填洞后形成可执行程序。开发者先写签名与类型，编译器验证骨架，再按依赖顺序逐洞实现；
人和 Agent 通过同一份自包含 HoleReport 协作。

[2026-03-30 的初始设计](https://github.com/spore-lang/spore/commit/243ebe1b2351bedfde9bd234231756596f655e27)已确定以下方向：

- 构建编译型通用语言，让输入、输出、错误、副作用与代价意图进入可检查的签名。
- 带 hole 的部分程序可以编译、分析与模拟，不把未完成状态当成类型错误或可执行成果。
- 无状态编译器 sporec 与有状态 Codebase Manager spore 分工，诊断同时服务人和机器。
- 以接口 hash 和实现 hash 区分兼容性与缓存；内容寻址取代 semver，不同 hash 可共存，
  模块图禁止循环依赖。
- 采用四维计算代价、结构化并发与消息传递；不引入 async/await 着色或共享可变状态。
- Rust bootstrap，先考虑 Cranelift，后续再评估 LLVM；纯计算组件逐步自举。

设计参考 Agda 的 hole、Idris 的 elaboration、Unison 的内容寻址、Elm 的诊断和
Roc 的 Platform。面向希望先固定意图再实现的开发者、需要精确上下文的 Agent，
以及对副作用和计算预算敏感的场景。

类型表达力优先用泛型、关联类型和 GAT 覆盖，避免 HKT 损害签名可读性。
不追求 Rust 式所有权/借用检查器、自定义操作符或独立 MIR；成功的标志是开发者写完
签名即可得到骨架反馈，Agent 能据 HoleReport 填洞，接口不变的实现修改无需级联重检。

## 2026-04-13

### 触发

诊断、handler、Platform 和 native backend 需要共同的边界，避免每个功能形成自己的语言合同。

### 变化

以共享 Diagnostic IR 作为终端、JSON 和 LSP 的事实源；无明确下一步时不伪造 help。
Handler 采用词法作用域、one-shot、non-resumable 语义，优先证明可实现的边界。
Platform 是提供 IO handler 的普通包，也是唯一 FFI 表面；项目入口选择与 startup contract
分开，每个项目绑定一个 Platform。

Cranelift 先做单模块、纯标量 skeleton，不一次接管完整运行时。
HostValue、ADT、Option、Result 的布局冻结前不扩展 aggregate ABI；Platform host model
泛化前不推进 foreign fn 与 effect lowering。

相关决策见
[诊断合同](https://github.com/spore-lang/spore/pull/82)、
[handler 语义](https://github.com/spore-lang/spore/pull/91)、
[Platform 定义](https://github.com/spore-lang/spore/pull/92)和
[backend 里程碑](https://github.com/spore-lang/spore/pull/93)。

### 理由

先冻结共用合同和最小 native 对照切片，可以将语言语义、数据布局与宿主运行时分开验证，避免用尚未落地的全量后端承诺掩盖不确定性。

## 2026-04-24

### 触发

早期 capability 与 trait 混用，以及 property 表达式的含义，需要统一到可检查的 effect 与行为规范。

### 变化

统一使用 effect / uses / perform，trait 约束与 effect system 在类型层分离。
函数签名以 where / uses / cost / spec 承载约束、副作用、四维预算和行为断言。
Property 返回受限输入上的期望值，由测试基础设施与实际返回值比较。

Cranelift 作为实验性纯标量 backend 接入，复杂数据、foreign、effect 和 package runtime
继续受到 skeleton 边界限制，不作静默回退。

见 [effect 术语统一](https://github.com/spore-lang/spore/pull/114)、
[property 语义](https://github.com/spore-lang/spore/pull/116)与
[实验后端](https://github.com/spore-lang/spore/pull/115)。

### 理由

显式且统一的语义能同时服务用户、类型检查与 Agent。行为规范表达期望结果，避免让同一 spec 在文档、测试和编译器中产生不同解释。

## 2026-05-16

### 触发

effect、错误集、代价和 laws 都需要组合与检查，为它们各造一套规则会增加实现和规范之间的分歧。

### 变化

将这些对象视为可组合、可规范化、可检查的语义，复用合成、合并、顺序和规则检查。
工程侧采用 spore.combine / spore.merge / spore.order / spore.laws 组织，不新增用户可见的
std.algebra 表面。目标覆盖 handler discharge、错误集等价与 checked residual budget。

见 [组合语义设计](https://github.com/spore-lang/spore/pull/140)。

### 理由

组合机制首先服务工程实现与规范对齐，避免为了内部共性扩张表面语言。细化类型 L1 的工程化路径和运行时代价收敛仍待解决，with_cost_limit 不因此成为可用表面语法。

## 2026-05-17

### 触发

HoleReport 需要携带更完整的 effect、residual context 和拒绝原因，同时让现有消费者继续依赖清楚的协议谱系。

### 变化

扩展现有 v0.x HoleReport，而不是另起协议命名。
报告继续提供类型、可见绑定、可用 effect、预算、候选函数和约束，协作遵循
DISCOVER → ANALYZE → PROPOSE → VERIFY → ACCEPT/REJECT，拒绝必须返回结构化原因。

详细语义由 [SEP 规范](https://github.com/spore-lang/spore-evolution/tree/main/seps)维护；
实际语法和工具行为以本仓库 [README](README.md)、编译器与测试为准。
见 [HoleReport 扩展](https://github.com/spore-lang/spore/pull/145)。

### 理由

沿着已有协议扩展上下文，才能让人和 Agent 使用同一协作界面。单 hole 原子修改后重新验证，比让自由文本或过时实现快照承担合同更可靠。

## 2026-12-12

### 触发

新规范改变了声明、作用和证明的表达方式。主仓已有的签名检查与多文件诊断需要一个可以分步迁移的基线。

### 变化

在 `next` 保留引导编译器的签名检查。泛型约束写在参数上，`budget` 约束调用、分支和洞等源码形态，`properties` 记录可运行的性质。HoleReport 同时携带这些约束。运行时资源保证、宿主作用与原生数据布局仍需分别验证。

通过 `spore check --next` 和 `spore run --next` 验证独立程序。每层调用箭头有自己的作用上界。对递归组组合参数的大小关系，无法证明终止时传播 `Diverge`。定义上的多余作用由 `unused_effect` 报告。解释器通过保存与恢复求值栈实现深处理器。

### 理由

引导语法和新语法对无标记箭头给出不同承诺。显式选择版本可以避免已有程序在迁移期间改变含义。先让既有的示例、格式化和诊断在同一基线上通过，再逐项对照规范替换语法与检查规则。这样能分别定位旧程序的兼容性问题和新规则的实现缺口。

## 2026-12-16

### 触发

作用箭头原型只能验证单一名字空间中的一部分程序。依赖结果、抽象回调、处理器和退出清理放在同一个程序里时，仅有签名上的作用集合无法回答请求交给谁、哪些值要保留，以及丢弃续延时谁完成清理。

### 变化

`check --next` 按显式导入装配模块，检查依赖记录、分支索引、层级、相等证据、递归度量和擦除承诺。`run --next` 解释同一次检查得到的项，在调用处传入回调的作用来源，跟踪处理器和清理栈。Unix 上的目录接口须显式启用。引导编译器仍使用原有命令。可从[组合示例](examples/README.md)复现检查和运行结果。

### 理由

把名称绑定、视图转换和隐式实参的选择留在检查阶段，可以让类型归约与运行求值共享同一份展开结果。把处理器的生存期留给每次实际调用，可以避免闭包沿用已退出的处理器。独立的观察接口使外部案例能检验这些行为，并保留与原型有分歧的预期。

## 2026-12-17

### 触发

同一回调既能参与纯计算，也能在运行时操作共享状态。把请求藏在处理器中时，调用方难以从普通数据看到取消后还要完成的清理。元组主语预先求值也会发出本应被短路的请求。

### 变化

`--next` 用 `Purity` 区分纯全调用与运行时调用，通过 `Ref` 和显式能力记录访问状态与目录。元组匹配按需推进并在臂之间复用已经求得的分量，普通解构要求穷尽。导入只绑定一个模块名，写 `import task;` 后通过 `task.Task` 访问公开成员。纯函数可以构造 `Task`，运行时通过 `Driver` 执行，等待已承诺的清理结束再继续。见[可运行示例](examples/README.md)。

### 理由

类型检查要知道计算能否进入定义归约，执行器要知道请求何时提交、获取是否完成和清理何时结束。纯度箭头和结构化任务分别给出这些信息。让直接元组匹配和异步展开遵循相同的求值次序，可以通过提交日志检查短路与清理顺序。保留模块限定名让调用处直接显示声明来源，成员导入与再导出留待后续设计。

## 2026-12-19

### 触发

应用想直接调用平台公开模块，同时需要在同一进程运行多个实例。原先的执行器在等待和清理时一直占用调用栈，事件循环无法在同一线程接手。同时，`main` 长期滞留在五月引导实现、`next` 分支与 `--next` 双轨并行已带来重复维护成本。同一路径的两次读取可能收到重复应答，已关闭的资源也可能留在返回的闭包里。记录投影和自动构造也需要分开：能从记录读出整数，不代表给定整数就能补全记录。

同一份捕获计划在不同应用实例中可以拥有不同权限。外部工具和 CPU 工作还会在请求取消后继续运行，子进程退出时也可能仍有后代持有输出管道。文件检查和进程编排应用还得各写一个 Rust 启动器，复制到源码树外就无法运行。

打包解释器省去了重复检查，但处理输入时仍逐字节解释执行。另配编译器、运行时库和匹配的 Rust 工具链，又让安装好的 `spore` 无法独立生成机器码。跨工作树重复构建同一应用时，Cargo 也无法复用 Spore 自己生成的机器码。

### 变化

1. 应用可通过 `spore.toml` 选择本地平台。普通纯函数 `connect(app)` 产生宿主可调用的导出记录。私有宿主操作按来源、目标和签名装配，每个实例保存自己的状态。共用执行器在虚拟机栈里保存任务进度，阻塞与分步入口复用相同的取消、清理和应答顺序。见[命令行与回调宿主示例](examples/platform/README.md)。
2. 归档旧引导编译器到 tag `archive/bootstrap-v0`，移除 `next` 分支与 `--next` 双轨开关，直接将 `main` 切换至新 Spore 语言编译器与运行时。
3. 根 [`stdlib/`](stdlib/) 直接在主仓作为一级资产维护（包含 `builtin.sp`、`os.sp`、`task.sp` 及其目录与译文），Rust 符合性观察与 Agda 重放脚本迁入 [`tools/conformance/`](tools/conformance/README.md)；`spore-spec` 仅保留语言规范、形式化证明、最小文法预设 `spec/grammar/prelude.sp` 与实现中立的检查工具。
4. [执行器](examples/platform/README.md)逐次签发凭证，宿主把资源核验与取得操作权合并。不同服务共用平台请求与依赖应答族。单请求可在清理后交付高层计划。标准库通过标量遍历实现 UTF-8 编码，平台独立传递原始字节。见[六项决策与证明](https://github.com/spore-lang/spore-spec/blob/4b7dbd014a01140f81f21ea2c9374962787d7d6b/proofs/DesignReview.md)。
5. 按[记录规则](https://github.com/spore-lang/spore-spec/pull/62)，`as super = raw;` 只提供向上投影，`refines raw;` 还允许从唯一保留的字段自动构造记录。其余字段必须擦除，证据不能取自默认值。`from` 恢复为普通名字。
6. [批处理平台](examples/batch/README.md)用同一协议组合进程捕获和计算工作。宿主逐次检查实例授权，独立排空两路输出，在交付前等待所负责的工作停止并完成清理。普通 Spore 包用状态、拉取任务和自然数归纳实现有限消费。
7. `check` 和 `test` 不链接宿主。`fetch` 按固定提交保存依赖源码，其他命令离线读取并重新检查。`spore build` 与 `spore run` 直接用 Cranelift 编译已检查的程序。CLI 自带预链接的运行时和宿主，构建者选择授权规则，宿主每次启动按实参签发权限。`run --interpret` 保留为显式对照。见[四个应用](examples/applications.md)。
8. [原生运行时](crates/spore-rt)管理闭包、尾调用和任意精度整数，与解释器共用[任务调度器](crates/spore-rt/src/task.rs)的提交、应答、取消和清理规则。`sporec build --object` 另行导出标量 C 接口，供[独立调用者](crates/spore/tests/native.rs)在编译完成后提供输入。
9. 构建者可显式启用[本机共享缓存](README.md#sharing-native-builds-across-checkouts)。标量后端按函数复用机器码，在新模块中重新定位；应用按编译器、运行时、编译后的程序表示及授权规则复用可执行文件。

### 理由

入口类型和模块可见性可沿用现有检查规则。把 I/O 和唤醒交给宿主，执行器就能在等待时交还控制权，同时保留清理义务。直接将 `main` 切到单一新语言实现，并将标准库与 Rust 符合性适配器收回主仓维护、让 `spore-spec` 专注语言标准与实现中立检查工具，可以消除跨仓耦合与双轨漂移，让后续格式化器、LSP 与用户 skill 都建立在同一套语义事实上。一次提交的身份、暂停调用的恢复权与资源的使用权各有生命周期，分别核验可以避免误收旧应答或操作复用后的资源。记录的自动构造只补证据，不选择其他运行时数据；分支合并后显式投影，保证定义归约与执行读取同一字段。

把工具授权和回收范围交给具体宿主，可以在同一份已检查的程序上使用不同策略。将截断、EOF 和终止状态分开，应用才能判断数据是否完整。按需读取只依赖现有任务组合与良基归纳。

把静态检查与宿主链接分开，纯测试无需授权。让编译器和运行时一起分发，可以固定两者的私有调用约定，不让应用指定本机库。标量接口的有符号 64 位边界不改变 `Int` 的数学语义，超界必须报告失败。修改证明可能不改变机器码，同一程序的权限也可能不同，因此每次先检查源码、证明和本次授权，再查找可复用的产物。

## 2026-12-20

### 触发

模板和三个命令行应用都得在清单里重复同一条 Git 地址和完整提交号。两个包依赖同一个模块时，项目还需要知道它们能否共用一个版本。临时运行 SemVer 检查器时，调用方又不应该为了使用工具而把它加入项目依赖。新工具链从 Alpha 重新编号后，首批工具还没有稳定版。

### 变化

[包索引](https://github.com/spore-lang/spore-registry) 通过 Git 和 PR 维护版本、固定提交、依赖和源码摘要。`spore add` 添加依赖，`spore fetch` 首次解析并按内容保存源码，`spore update` 显式重选版本。应用提交 [spore.lock](examples/semver/spore.lock)，普通检查和构建仍然离线。固定 Git 提交和本地路径继续可用。`spore why` 展示约束来源，`spore update --dry-run` 预览版本变化。

`spore x` 单独运行[工具](examples/platform/README.md#registry-tools)，按上游应用提交的锁恢复依赖。只有在工具名前写 `--fetch` 才查询索引并获取源码。`sp`、`spx`、`spc` 和全名一起安装。

新工具链从 `0.0.1-alpha.1`（Python 分发名下的 `0.0.1a1`）开始。`spx --fetch` 按名称获取工具时优先选稳定版，没有可用稳定版才选最新预发布版。项目依赖仍要显式声明预发布版本。

### 理由

模块按包名限定，同名包需要一个满足所有要求的版本。把版本选择和内容校验分开，撤回有问题的版本就不会改动既有应用。索引只提供源码身份，不能替应用选择本机库或授权。项目依赖由项目锁定，临时工具由上游锁定；简写只缩短输入，不改变下载、执行和授权规则。这样既能试用只有 Alpha 版的工具，也不会把已发布稳定版的工具自动升级到测试版。

## 2026-12-21

### 触发

仓库里的维护脚本需要接收参数、调用宿主并导入同目录模块。原来的单文件入口无法选择平台，改成项目又要为每个脚本单独建立目录；同时项目清单、内联脚本头和锁文件需要统一的字段约束。

### 变化

`spore run --script` 默认原生编译并复用编译缓存（`SPORE_NATIVE_CACHE`）运行[单文件脚本](examples/scripts/argc.sp)，`--interpret` 保持为正交的参考解释器开关。脚本可在前导 `# /// script` 注释块中声明 `requires-spore`、`platform`、`entry`、`platform-packages` 和 `[dependencies]`，并用旁路 `FILE.sp.lock` 固定索引来源；含该注释块的文件在 `check`、`test`、`run`、`build`、`fetch`、`update`、`why` 与 `spx` 中自动识别，显式 `--script` 把路径后的全部参数原样交给应用。同步在 `spore.toml` 的 `[package]` 中对齐 `requires-spore`，并补充 JSON Schema (Draft 2020-12) 校验清单、脚本元数据与锁文件。

### 理由

`--script` 表达单文件自包含模式，`--interpret` 表达执行后端，两者解耦后热脚本可直接复用编译缓存，未来引入 JIT 或其他后端也不改变命令行与元数据协议。内联清单与 `spore.toml`、`FILE.sp.lock` 同构，既不借用外围项目的锁，也不把应用参数当作授权。

## 2026-12-22

### 触发

在 Rill 中反复运行同一个工作树计数脚本时，即使机器码已缓存，每次仍要检查整张依赖图、计算编译器自身的摘要，再用降级后的程序查缓存。脚本启动比直接运行 Python 还慢。

### 变化

把工具链指纹移到构建时计算。原生 `run`、`build` 和 `x` 解析并核验本次输入后，先按完整源码图、清单、锁定来源、宿主接口和授权规则查找[可信本机缓存](README.zh-CN.md#在工作树之间共享原生构建缓存)。只有无警告构建的产物通过校验才跳过重复检查。`check`、`test` 和 `run --interpret` 仍完整检查源码。

### 理由

降级后的程序不能区分已经擦除的证明，源码快照可以。只改证明也会使原命中失效；只改运行参数则无需重新编译，由宿主按本次实参签发权限。缓存不提供诊断、授权或执行结果。
