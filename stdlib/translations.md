# 标准库译文

每个公开入口在 `.sp` 中有一份[英文原文](README.md#查阅目录)。译者只维护帮助读者理解它的文字。[目录](docs.toml)登记原文语言和接受的译本。删除整个 `locales/` 后仍可保留完整的英文源码文档。

## 从声明找到译文

以 `builtin.symm` 为例。解析器把 `##` 或 `@doc(...)` 附着到函数声明。工具根据当前包、声明种类和容器路径得到 `(stdlib, fn, builtin.symm)`。简体中文译文是 [locales/zh-Hans/builtin.toml](locales/zh-Hans/builtin.toml) 中 `kind = "fn"`、`name = "builtin.symm"` 的唯一记录。参数、行号、签名排版和读者使用的短名都不参与定位。

- `pub` 成员需要所有外层容器都对外公开。受限公开成员的说明随源码检查，公开手册、搜索和译文集合只收录对外可见的入口。
- 同一作用域内，公开签名与同种类、同名且声明头词法单元一致的单个实现共用一个入口。两处重复写正文会报错。文档工具无法确认的组合会报告冲突。兼容性最终由 [S-static-unique](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-static-unique) 检查。
- 实例成员和容器侧声明可以同名。遇到两者同名时用 `field:m.T.n` 和 `fn:m.T.n` 分别查阅。改名后的旧译文只出现在维护报告里，新入口需显式复核。
- `builtin.refl` 是公开的 `static` 透明别名，单独维护说明和示例。由于声明省略类型标注，初值 `Id.refl@<u>` 也参与译文依据的计算。

## 提取与对比

在仓库根目录读工作树，不传 `--stdlib` 则查阅已安装版本。先保存原文基线，修改源码后再对比：

```bash
spore doc --stdlib stdlib -f review -o before.json
spore doc --stdlib stdlib -f review --baseline before.json -o changes.json
spore doc --stdlib stdlib -f report -l zh-Hans --strict
```

`review.items` 以 `kind:name` 为键。`source` 是复核依据，`signature`、`location` 指向声明，`template` 和 `slots` 分开列出可译内容与代码。给出基线后，`changes` 列出每个变化字段的前后内容，`removed` 列出移除的键。工具不会自动更新摘要或改写译本。

`report` 分开统计模块、声明、分组、父语言命中和界面支持。`--strict` 要求指定的精确译本全部完整，未选语言时检查所有登记译本。严格检查失败时仍会输出 `report` 并返回状态码 2，其他格式不会写入文件。

## 译本文件结构

每个译本放在 `locales/<语言标签>/`。每个模块一个 UTF-8 TOML 文件，文件头为 `format = 1`、`language` 和 `module`。文件名、模块名和目录标签必须匹配。每个文件至多 1 MiB。文件和语言目录均不得使用符号链接。模块本身使用 `kind = "module"` 和完整模块名。分组在 [groups.toml](locales/zh-Hans/groups.toml) 中用 `kind = "group"`、分组 ID 和 `title` 维护。

一条 `[[entry]]` 包含 `kind`、`name`、`based_on` 和 `text`。原文有弃用说明时必须附上 `deprecated`。分组用 `title` 代替正文。允许改写叙述和语序，需保留以下内容。

- 行内代码和链接目标的内容及次数保持一致。`~=`、`~~` 与参数名都按原样保留。
- 把 `{{code.1}}` 等代码槽位按原顺序各写一次，独立成行。围栏和程序由原文回填。案例、选中的绑定、结果和实现观察由[符合性套件](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/README.md)提供。
- 不能添加签名、来源、验证状态、自定义字段、原始 HTML、图片或终端控制字符。构建只读取包内登记的资源。

## 复核与语言选择约定

`based_on` 是 `v1:sha256:` 加上规范化 `source` 对象的 SHA-256（UTF-8 JSON，按键排序，保留非 ASCII 字符，不加多余空白）。摘要涵盖身份、原文语言、正文、弃用说明、声明与容器的公开接口、最终目标，以及按顺序引用的完整程序和所选预期。字段默认值和缺少类型注解的公开静态值保留初始化表达式。

等价的 `##` 和块字符串、整体缩进、位置、`@since`、分组排序、实现观察不改变正文依据。改变分组标题单独复核。纯实现改动仍需人工判断行为是否改变。改变行为时同步调整原文和案例。尤其要区分同一证明的定义归约和立方路径的显式见证。摘要不能判断译文是否忠实，也无法识别完全相同的接口和文字背后的语义更替。

| 状态 | 处理 |
| --- | --- |
| `current` | 可以发布，计入该语言覆盖 |
| `missing` | 缺译，继续选择下一候选 |
| `outdated` | 依据变化，对照差异复核后再更新摘要 |
| `orphaned` | 已移除、改名或不再对外公开，清理旧记录，不计入覆盖分母 |
| `invalid` | 身份冲突、资源格式错误、字段不完整或保护内容损坏，隔离并诊断 |

语言标签采用 BCP 47 解析规则（按请求顺序逐一尝试精确标签与文字系统相容的父标签，最终回退到英文原文）。`zh` 与 `zh-CN` 匹配 `zh-Hans`，显式 `zh-Hant-CN` 保留繁体。每条正文和弃用说明整体选择，分组标题单独选择。`spore doc symm -l zh-TW -l zh-Hans` 在没有繁体译文时尝试简体；只传 `-l zh-TW` 则回退到原文。可用 `--ui en` 单独选择英文界面。未指定偏好时不读取机器的语言设置。
