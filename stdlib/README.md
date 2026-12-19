# Spore 标准库

本目录是 Spore 核心标准库（`builtin`、`os`、`task`）的权威源码与模块手册。语言具体语法、静态与动态语义、形式化证明及符合性案例由 [`spore-lang/spore-spec`](https://github.com/spore-lang/spore-spec) 定义；其中 `builtin.sp` 顶层的预加载重载与运算符结合性登记与规范的 [`spec/grammar/prelude.sp`](https://github.com/spore-lang/spore-spec/blob/main/spec/grammar/prelude.sp) 保持一致。

## 包、库与模块

每个 `.sp` 文件定义同名模块。标准库提供 `builtin`、`os` 和 `task`。`builtin` 的公开声明预加载到模块外层作用域，裸名可以被本地绑定遮蔽。`import builtin;` 绑定模块名，便于按 `builtin.Path` 等限定名访问原声明。使用 `os.Path` 与 `task.Task` 须分别写 `import os;` 与 `import task;`。模块导入及语法固定引用的规则见 [S-container-scope](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-container-scope)。

标准库以英语（`en`）为原文语言。每个模块及其公开声明都在源码中提供英文[文档注释](https://github.com/spore-lang/spore-spec/blob/main/spec/syntax.md#文档注释)，包括分支、字段、方法和透明别名。第一句说明调用者能构造、取得或观察什么。有前提、计算规则、作用或可见错误时，紧接着写出。跨声明的用法和共用规则由各模块手册解释。

## 查阅目录

`spore doc` 列出内置模块。用完整名称或唯一后缀查阅公开入口。`Path` 同时匹配 `builtin.Path` 和 `os.Path`，需要写出模块名。指定名称生成 HTML 时，手册打开在对应的条目，仍可搜索整个库。按 `/` 搜索、回车打开第一项、Esc 返回。切换语言保留当前条目。

```bash
spore doc Id.inductor
spore doc builtin.symm -l zh-Hans --ui en
spore doc List.inductor -f html -o stdlib.html
spore doc os.Path -f json
```

默认使用随二进制发布的源码、目录、译文和示例。维护本仓时在仓库根目录运行 `spore doc --stdlib stdlib --check` 读取工作树。检查覆盖文档归属、缺失正文、代码围栏语法、示例绑定、分组与非法译文。缺译和过期不阻止原文更新；发布译本可另加 `--strict`。输出文件须放在库目录外，不能覆盖复核基线。

`-f json` 的版本 1 保留原文；指定名称时只导出该条目及其示例。`entries` 中的 `file` 相对本仓根目录，`line` 从 1 开始，`[start, end)` 使用 UTF-8 字节偏移，保留的 `target` 为 `null`。`examples` 以案例或案例绑定为键，`file` 相对规范仓库，`source` 为完整程序，`snippet` 为选中的声明。`stop`、`type`、`value` 是预期，`verified_by` 仅列通过判定的实现版本。

加 `-l` 时导出版本 2。`docstring` 仍是原文，`localized`、`resolved_language`、`selection` 和 `skipped` 说明所选译文和回退过程。缓存须区分原文快照 `snapshot`、偏好 `requested`、界面语言 `ui` 及所选译本的 `revision`。`based_on` 用于译文复核。

[docs.toml](docs.toml) 记录原文语言和分组。每个分组用稳定的键标识，`title` 是显示标题，`members` 按展示顺序列出完整公开名。成员默认沿用其容器的分组，可单独指定。未分组的入口仍出现在模块下。改名或收回公开性时同步更新目录。

一句话说明用 `##` 或 `@doc("…")`。分段和示例适合写在 `@doc` 的[块字符串](https://github.com/spore-lang/spore-spec/blob/main/spec/syntax.md#块字符串)中。文件模块可以用 `@doc.module`。分组调整只需改目录。其他语言的说明和标题由[外置译文](translations.md)维护。

## 示例与反例

把适合在查阅单个声明时阅读的示例放在该声明的说明里。用 Markdown 排版，行内代码标出参数和关联接口。完整程序用 `spore` 围栏，排版片段用 `text`。带预期结果的示例用[声明属性](https://github.com/spore-lang/spore-spec/blob/main/spec/syntax.md#声明属性)引用[符合性案例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/README.md)，复用案例的源程序和预期。

例如 [`Id.inductor`](builtin.sp) 同时说明了计算和动机的限制。

- `@doc.example("builtin-mltt-computation#from_id")` 选取[反身归纳](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/builtin-mltt-computation.sp)中的 `from_id`。名称必须同时出现在程序的顶层和对应的预期绑定里。
- `@doc.example("id-fixed-endpoint-motive")` 展示[固定终点的反例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/reject/id-fixed-endpoint-motive.sp)。该案例预期在静态检查时遭拒，读者能看到哪些参数需要一起变化。

可以引用 `static/accept`、`static/reject`、`dynamic/ok`。有预期绑定时使用 `案例 ID#绑定名`，其余使用案例 ID。示例中展示的类型、值和拒绝条件来自规范。只有匹配当前源码、文法、检查层和绑定的[实现观察](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/protocol.md)通过判定后，才能标明对应实现和版本。

[examples.json](examples.json) 是离线用的案例子集，不包含实现观察。`spore doc` 用本仓解析器核对程序和顶层绑定，不把预期当作运行结果。要读取当前案例与实现证据，请显式传入**可信**的 `spore-spec` 仓库路径。该选项会用 `python3`（3.12 或更新版本）执行该仓库的案例加载器和判定器。过期观察不计入核对结果，引用案例的冲突证据会中止构建。

```bash
spore doc --stdlib stdlib --spec-repo ../spore-spec Id.inductor
spore doc --stdlib stdlib --spec-repo ../spore-spec -f examples -o cases.json
```

增删案例引用或更新规范后，对比 `cases.json` 与 `stdlib/examples.json`，复核后替换后者并检查译文。不改动规范预期，也不提交观察记录。

## MLTT 基础与同一类型

`builtin` 提供 MLTT 基础类型、依赖消去器和具有 Kan 结构的同一类型 `Id`（`a ~= b`）。[模块接口](builtin.md#mltt-基础)按类型列出构造与计算，[builtin.sp](builtin.sp) 给出声明和定义体。

`List` 提供左右折叠、拼接、计数和逐项检查。[列表与分块扫描](builtin.md#列表与分块扫描)展示如何用 `List.fold_left_append` 证明两段输入可以分开处理。

## 算术与相等比较

`add`、`multiply` 和 `same` 是预加载的[具名重载集](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-overload)。`+`、`*` 和 `==` 依次引用这三个集合。输入类型和选定的函数见[普通运算符](builtin.md#普通运算符)。

## 立方路径与函数外延性

`Path`（`a ~~ b`）和路径操作也由 `builtin` 提供。`id_to_path` 和 `path_to_id` 显式转换两种证据。`funext` 通过这两个函数和逐点路径构造证明依赖函数的外延性。[立方路径与 Kan 契约](builtin.md#立方路径与-kan-契约)

[标量遍历与宿主句柄](builtin.md#文本与宿主资源)由 `builtin` 提供。[平台规则](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-platform)规定字节通道、资源核验和操作结果。

## Unix 路径与目录访问

`import os;` 后可用 `os.encode_scalars` 将计算得到的标量序列编码成 UTF-8 字节，用 `os.Path` 表示文件系统的字节路径。`os.open_dir` 接受字节路径或字符串。纯路径操作、`Result` 和只读目录访问的宿主契约见 [os 模块](os.md)，定义见 [os.sp](os.sp)。

## 异步任务、结构化清理与状态机

`import task;` 后可用 `task.Task`、`task.Cleanup`、`task.Machine` 与 `task.Driver` 构造纯异步任务、不可中断资源清理及长期交互状态机，并配合 `task { ... }` 与前缀 `await` 语法糖。模块契约见 [task 模块](task.md)，定义见 [task.sp](task.sp)。
