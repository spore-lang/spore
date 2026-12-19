# task 模块

[task.sp](task.sp) 定义良基纯异步任务 `Task`、不可中断清理序列 `Cleanup`、长期交互状态机 `Machine`，以及平台异步事件循环能力记录 `Driver`。调用方通过 `import task;` 使用模块。

## 结构化任务与不可中断清理

`Task[Req, Reply, A]` 以请求类型 `Req`、依赖应答族 `Reply: Req -> Type` 与最终结果类型 `A` 构成良基归纳树（位于 `Type@<u \/ v \/ (w + 1)>`）。构造、映射与组合任务全是纯函数 `->`，可以参与静态分析、确定性测试与证明，不引入语言内建的代数作用或续延原语。

- `Done` / `Task.done`：立即产生纯值。
- `Suspend` / `Task.request`：挂起于单个请求并按依赖类型 `Reply(req)` 接收应答。
- `Bracket` / `Task.with_resource`：将原子获取请求 `acquire`、使用体 `use`、不可中断清理 `release: Reply(acquire) -> Cleanup[Req, Reply]` 与后续续接 `next` 打包为同一结构节点。一旦获取完成，退出该作用域前必须执行一次 `release`。正常路径随后执行 `next`，取消路径跳过 `next`。
- `Race` / `Task.race`：先推进左侧。它立即完成时不启动右侧，否则再推进右侧，两路均等待时可以并发。取消败者并等到取消确认及必要清理全部结束，才执行 `next`。
- `All` / `Task.all`：并发提交列表中的全部子任务，按原输入顺序收集结果；外层取消时取消全部活跃子任务，每个分支内部的嵌套清理按后进先出执行。
- `Task.sequence`：用右折叠把每项任务接在剩余计划之前，执行时严格从左到右，结果也保持输入顺序。
- `Task.bind` 与 `Task.map`：按结构递归续接结果，且只延展 `Bracket`/`Race`/`All` 的 `next` 字段，严格守住资源释放与败者取消的作用域边界。两者当前要求输入结果类型与输出结果类型处于同一宇宙层。

`Cleanup[Req, Reply]` 仅含 `Done` 与 `Step`，与 `Task` 分离。执行器必须通过 `Driver.submit_cleanup` 应答其中的每一步，不得取消清理请求，从而在数据结构层区分普通请求与清理义务。[任务语法与展开](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-task)、[任务执行契约](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-task)与[纯组合子案例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/task-pure-combinators.sp)

### 按需读取

[可执行示例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/task-stream.sp)在普通库中定义 `Stream[R, P, S, A]`，由初始状态 `S` 和纯函数 `pull: S -> task.Task[R, P, Step[S, A]]` 组成。`Step` 要么结束，要么返回一个元素和后继状态。示例让状态、元素和折叠结果在同一宇宙层，符合当前 `Task.bind` 的约束。该库没有加入预加载模块或 `task` 的声明。

`fold` 以自然数为上界，在前一次拉取完成后才决定下一次拉取。用尽次数不预读，遇到结束后不再拉取。`take` 用这个折叠保持来源顺序。上界为零时不读取，若外层已经获取资源，仍须释放。一次拉取可以运行多个请求，次数上界不能限制单次请求的字节量和等待时间。无限交互由 `Machine` 与平台事件循环驱动。

复制计划只复制普通值。对于纯数据源，从同一状态可以重新计算。若状态含资源句柄，重用时仍要逐次检查，不能假定游标可回退、资源仍存活或并发读取彼此独立。可重跑的消费计划应把获取、读取和关闭一起置于 `Task.with_resource` 中。示例的两次执行分别开关资源，提前取消也在取得确认后关闭一次。见[按需读取的证明](https://github.com/spore-lang/spore-spec/blob/main/proofs/Task/Stream.agda)。

### 组合多个服务

一棵任务树共用 `Req` 和 `Reply`。例如[字节读取与计时](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/task-shared-protocol.sp)把 `Bytes` 与 `Tick` 放在同一请求类型中。前者返回 `List[os.Byte]`，后者返回 `Int`。`Task.race` 用 `Either` 保留胜者类型。`Task.all` 则先把字节列表映射为整数，两个整数按输入顺序返回。平台提供这些封装与相应驱动。[混用不同协议](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/reject/task-mixed-protocols.sp)会被拒绝。

### 请求之后交出一份计划

`Task.request_then[R, P, X](q, k)` 直接构造 `Suspend { request: q, next: k }`。`k` 收到 `P(q)`，返回 `Task[R, P, X]`。例如[读取配置并生成计划](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/task-request-then.sp)选择 `X = Task[Int, Reply, Int]`，用第 2 步的应答构造一次尚未执行的第 3 步请求。外层的第 1 步获取和第 5 步释放都已经完成，交付时日志为 `125`。调用方运行这份计划后日志才变为 `1253`。

`task { ... }` 中的 `await` 仍按 [S-task](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-task) 展开。[先等待普通任务再返回高层计划](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/reject/task-cross-bind.sp)需要跨层 `bind`，不在这个辅助函数的能力范围内。

## 状态机与平台异步驱动

长期运行或无界交互程序不放入良基 `Task`，而是用 `Machine[S, Event, Command]` 表示：`initial` 给出初态，`update: (S, Event) -> (: S, : List[Command])` 是纯全状态转移函数。

- `Machine.step` 执行单步转移。
- `Machine.simulate` 从 `initial` 出发，按输入顺序对有限事件序列做[左折叠](builtin.md#列表与分块扫描)，只保留最终状态，不执行命令。
- `run_machine` 在 `~>` 运行时边界无限拉取外部事件，并用 `run` 与 `Task.all` 执行每次转移发出的命令列表。[状态机语义](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-machine)

`Driver[Req, Reply]` 是普通运行时记录，既能封装平台私有的宿主操作，也能用脚本模拟。`run` 使用[共用执行器](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-platform)。平台实施实际 I/O 和唤醒，执行器按 [D-task](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-task) 决定何时恢复续接。

| 驱动操作 | 输入与义务 |
| --- | --- |
| `submit(t)` | 保存已登记的凭证 `t`，非阻塞提交 `t.request`，返回 `()` |
| `submit_cleanup(t)` | 同样保存原票，完成不可中断的清理请求 |
| `poll()` | 立即返回 `Pending` 或 `Ready { completed }` |
| `wait_any()` | 可以交还控制权。恢复后返回 `Ready { completed }`，返回 `Pending` 属于驱动错误 |
| `cancel(t)` | 返回 `Cancelled` 或 `AlreadyCompleted { reply }`。后者的获取仍须释放 |

每次提交都得到新票。`t.same(u)` 可供驱动索引待决队列。复制或保存一张票不会增加完成次数。[相同请求连续读取](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/task-fresh-ticket.sp)时两张票不同。`Completed.reply` 的类型由 `ticket.request` 决定。先暂存再投递也只占用一次完成权。即使凭证合法，驱动仍须保证应答内容真实。

`with_resource` 负责安排释放。使用体可以返回捕获 `HostHandle` 的闭包。以后使用时，[宿主资源表](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-platform)要重新核验身份，关闭后返回 `HandleResult[A].StaleHandle`。

例如工具分支已进入释放时收到计时器应答，执行器先保存该应答。若工具随后完成，计时器的已完成结果直接消费，不再向驱动发送取消。若计时器先完成而工具仍在获取，须等驱动给出 `Cancelled` 或 `AlreadyCompleted`，后一种情况还须完成释放。见[竞争轨迹](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/task-race-order.sp)。
