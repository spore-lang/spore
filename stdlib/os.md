# os 模块

[os.sp](os.sp) 定义 Unix 路径及只读目录访问接口。调用方通过 `import os;` 使用模块。`os.Path` 保存 `List[os.Byte]`，其中 `Byte` 是取值范围为 0 到 255 的整数精化。构造 `Path` 保留原始字节，包括非 UTF-8、NUL 和空序列。[列表定义](builtin.sp)与[精化模式](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-refinement-pattern)

## D-os-path

`path.is_absolute()` 在首字节为 `/`（47）时返回 `true`，空路径返回 `false`。`os.Path.join(base, relative)` 的调用者提供绝对基路径和相对路径。若相对路径为空，返回 `base`。否则保留两段原始字节，仅在基路径末尾缺少 `/` 时补一个。

两种操作只读字节列表。例如将 `/a/` 与 `../b` 拼接得到 `/a/../b`。已有的重复斜杠、非 UTF-8 字节和 NUL 均保留到结果中。[字节级符合性案例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/os-path-bytes.sp)

## D-os-result

`Ok(value).map(f)` 调用一次 `f(value)` 并把结果包装为 `Ok`。`Ok(value).and_then(f)` 也调用一次回调，直接返回其 `Result`。两者对 `Err` 都原样传递错误，跳过回调。回调的静态纯度传播到调用者。[结果分支案例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/os-result-branches.sp)

## 从文本到字节

`os.Path.from_text(text)` 调用本模块的纯函数 `encode_utf8`。它对 [Str.scalars](builtin.md#文本与宿主资源) 的结果做[右折叠](builtin.md#列表与分块扫描)，把当前标量的一至四个字节放在已编码的尾部之前。取余只保留各段载荷位，加入相应前缀后核对 `Byte` 精化。空串、内嵌 NUL 和组合字符的顺序都保留。比如 `"中"` 对应单个标量 20013，编码为 `[228, 184, 173]`。这段算法随普通库源码检查，不索取 `FileRead`，也不向平台请求编码。

`os.encode_scalars(xs)` 接受计算得到的 `List[Int]`，复用同一个编码器。成功时 `Right` 携带 `List[os.Byte]`，失败时 `Left` 携带首个非法整数的零基下标。例如 `[20013, 55296]` 在下标 1 失败，即便第一个标量编码后占三个字节。该函数不构造 `Str`，也不进行 Unicode 规范化。

[平台字节通道](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-platform)直接传递 `List[os.Byte]`。例如 `[0, 255, 65]` 含 NUL 和无效 UTF-8 字节，传输后仍可按普通列表匹配和读取。详见[标量与字节案例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/scalar-utf8.sp)。

## 目录访问

[`os.open_dir`](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/accept/overload-directory.sp) 提供两个公开的调用形式，两者都通过 `fs: os.FileRead` 在运行时箭头 `~>` 下返回 `Result[Directory]`。

| 输入 | 选定的调用 |
| --- | --- |
| `(fs: os.FileRead, path: os.Path)` | `os.Directory.open(fs, path)` |
| `(fs: os.FileRead, text: Str)` | 私有函数 `open_text(fs, text)`，调用 `os.Directory.open(fs, os.Path.from_text(text))` |

此[重载集](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-overload)通过 `os.open_dir` 调用。传给 `and_then` 时可写 `text => os.open_dir(fs, text)`。私有函数的名字留在模块内。

`os.current_dir(fs)` 读取进程当前目录，返回 `Result[os.Path]`，成功时路径为绝对字节路径。`os.Directory.open(fs, path)` 先按当前目录解析相对路径并跟随符号链接，再检查目标的类型、可读和可搜索权限。返回的 `Directory.path` 是检查时的绝对规范路径，后续访问仍可能失败。

`current_dir` 读取失败时返回 `Err`。`Directory.open` 遇到空路径、NUL、缺失目标、循环链接、非目录、不可搜索的父目录、权限或读取失败时返回 `Err`。它按字节解析给定路径，跳过 shell 展开，整个过程只读文件系统。非 UTF-8 字节是合法的 Unix 路径数据。目录变化和权限变化须在真实宿主上验证。

`os.FileRead` 是宿主平台传入的只读能力记录，包含三个运行时函数字段：`current_dir`、`canonicalize` 与 `inspect_path`。`os.current_dir(fs)` 调用 `fs.current_dir()`；`Directory.open(fs, path)` 依次调用 `fs.canonicalize(path)` 与 `fs.inspect_path(target)`，前者失败就跳过后者。成功时 `fs.inspect_path(target)` 返回的 `PathInfo[target]` 以同一次观察的目标为索引。`map` 和 `and_then` 用同一 `p: Purity` 连接回调与方法的调用纯度，即使某次收到 `Err` 也保留静态上界。
