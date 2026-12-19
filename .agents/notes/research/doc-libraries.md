# 从 `spore doc` 反查 Spore 库的缺口

调研基线：`spore@67dc83b` 的三个内置模块和本次 `spore doc` 原型。下列是候选库与验收建议，不是已经提供的接口。

## 一个可以先跑通的用例

让纯 Spore 包读取传入的 `docs.toml` 内容，按声明顺序列出 13 个分组和 58 个显式成员；再读四份简体中文译文，按 `(kind, name)` 检出重复或缺失的记录。文件读取由调用方负责。用 Rust 版 `spore doc -f json` 的 `order` 与 `spore doc -f report` 的条目集合对照，不让新实现给自己出答案。

此处顺序有实际影响：原型第一次用默认排序的 TOML 表加载分组，所有标题和译文摘要都正确，但 46 个成员的展示次序变了。目录需要保留输入顺序，译文摘要的 JSON 却需要按键排序。两者不能共用一个隐含的迭代顺序。

本次检查的输入是 [`stdlib/docs.toml`](../../../stdlib/docs.toml)、`stdlib/locales/zh-Hans/*.toml` 和 `examples/**/spore.toml`，共 11 份。用 `tomllib` 遍历解析树，只出现表、数组、字符串和整数。第一版须覆盖点分表名、内联表、`[[entry]]`、多行文本、转义和中文。用重复键、表与值冲突、未闭合字符串和非法 UTF-8 验证拒绝位置。对暂不支持的值显式报错，不能称为完整 TOML；扩充后再跑 [toml-test](https://github.com/toml-lang/toml-test)。

## 依赖顺序

| 顺序 | 现有证据与缺口 | 建议的独立验收 |
| --- | --- | --- |
| 1. 字节、文本、位置 | [`Str`](../../../stdlib/builtin.sp) 只有 `same`、`scalars` 两个公开成员；[`os`](../../../stdlib/os.sp) 有 `Byte` 和私有 UTF-8 编码。缺少公开解码、标量构造、切片和拼接。 | 从 [UTF-8 示例](https://github.com/spore-lang/spore/pull/182) 提取分块扫描与首错偏移，复用其差分测试。先允许解析器返回字节区间和标量序列。若构造 `Str` 需要新原语，另行确认语言契约。 |
| 2. 集合与错误 | `List.inductor` 和 `Either` 可用，`os.Result` 固定了错误类型。SemVer 示例自己写了拆分、遍历、长度和字典序比较。 | 先提取列表操作、有序键值表和携带区间的解析错误。让 SemVer 和文档目录共用，验证重复键不会被覆盖。暂不要求哈希表、通用派生或新语法。 |
| 3. 格式库 | [项目清单](../../../crates/sporec-driver/src/platform/manifest.rs)与文档都由 Rust 解析 TOML；CLI 诊断、文档索引、译文基线依赖 JSON。 | TOML 先交付上述用例，项目清单的字段和权限仍由驱动解释。JSON 复用文本游标与错误区间，分开验证普通输出与规范化输出。 |
| 4. 手册与发布 | 原型使用 CommonMark、语言标签和 SHA-256。判定器另属 `spore-spec`。 | 保留可靠宿主实现，后续以代码槽位、链接安全、语言回退和全部复核摘要不变为替换条件。不要把预期值当作实现证据。 |

## 借鉴 MoonBit 的边界

[MoonBit core](https://github.com/moonbitlang/core) 随工具链发布，但其 `encoding/utf8`、`buffer`、集合、`json` 与测试工具并非全都自动打开。检查的 `core` 版本为 `0.10.14+7d59c7ec9`。[moonbit-community/toml](https://github.com/moonbit-community/toml-parser) `0.5.0` 则是独立包，依赖词法库，公开 `parse` 和值模型，命令行工具另有模块。

建议同样区分预加载名字、可导入的基础模块、独立格式包和 Platform。解析内容不应自动获得文件权限。[纯测试](https://github.com/spore-lang/spore/pull/184)与 [basic-cli 宿主](https://github.com/spore-lang/spore/pull/185) 分别验证算法和真实 I/O。先用本地路径依赖，不把[注册表与锁文件](https://github.com/spore-lang/spore/issues/138)设为首个库的前置条件。
