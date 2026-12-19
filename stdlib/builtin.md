# builtin 模块

[builtin.sp](builtin.sp) 定义预加载的公开名字。类型 T 的依赖归纳器统一写作 `T.inductor`，例如 `List.inductor`。每个归纳器的定义与公开说明都在所属类型的正文中。`Type`、函数和元组的绑定与投影由语言提供，零元组类型记号 `(:)` 与值记号 `()` 分别指向库中声明的普通空记录类型 `Unit` 和它的唯一值。[模块作用域](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-container-scope)

## 普通运算符

[builtin.sp](builtin.sp) 顶层的登记同时给出[分组](https://github.com/spore-lang/spore-spec/blob/main/spec/syntax.md#g-precedence)和[调用目标](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-operator)。表中同一列的二元运算接收两个同类型参数，除法和取余的第二个参数须满足 `Int.NonZero`。空缺表示没有预设候选。

| 符号 | `Int` | `Nat` | `Str` |
| --- | --- | --- | --- |
| 前缀 `-` | `Int.negate` | | |
| `+` | `Int.add` | `Nat.plus` | |
| 中缀 `-` | `Int.subtract` | | |
| `*` | `Int.multiply` | `Nat.multiply` | |
| `/`、`%` | `Int.divide`、`Int.remainder` | | |
| `==` | `Int.same` | `Nat.same` | `Str.same` |
| `!=` | 对 `Int.same` 取反 | 对 `Nat.same` 取反 | 对 `Str.same` 取反 |
| `<`、`<=`、`>`、`>=` | `Int.lt`、`Int.le`、`Int.gt`、`Int.ge` | `Nat.lt`、`Nat.le`、`Nat.gt`、`Nat.ge` | |

预加载的[具名重载集](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-overload) `add`、`multiply`、`same` 分别是 `+`、`*`、`==` 的目标。例如 [`add(one, one)` 和 `one + one`](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/overload-arithmetic.sp) 都选择 `Nat.plus`。局部同名绑定不改变已有符号的目标。`!=` 和有序比较使用匿名集合。`/`、`%` 直接绑定具体函数，允许按形参类型为 `2` 检查非零证据。

`Int` 和 `Nat` 的计算由普通定义与已有原语给出。`Str.same` 是按 Unicode 标量序列比较的原语，见 [D-lit](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-lit)。[同一作用域里的运算](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/operator-values.sp)展示默认选择。[局部登记](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/operator-contains.sp)可以直接引用结构字段。

## 文本与宿主资源

`Str.scalars(text)` 返回 `List[Int]`。每一项是原文的一个 Unicode 标量值。例如 `"é"` 的列表为 `[233]`，由 `e` 与组合重音构成的文本得到 `[101, 769]`。闭项与中性项的计算规则见 [D-lit](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-lit)。[UTF-8 编码](os.md#从文本到字节)由 `os` 模块的纯函数完成。

`HostHandle` 是可保存的不透明宿主引用。没有公开构造器，也不提供直接读写。每次实际操作都由[宿主核验](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-platform)。`HandleResult[A]` 用 `Ok { value }` 携带获准操作的结果，用 `StaleHandle` 报告本次引用已失效。`A` 还可以区分业务层的成功与失败。

## 整数的分类、加法与比较

`Int.of_nat(n)` 表示 n，`Int.neg_succ(n)` 表示 −(n+1)。`Int.inductor(C, p, q, x)` 按 x 的符号选取 p 或 q，传入的自然数分别为 x 和 −x−1。例如 [−7 的负数分支](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/integer-signs.sp)得到 6。更多计算例子见[整数的计算规则](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-integer-model)。

需要传递上界或下界时可以显式调用以下函数。

| 调用 | h 的类型 | 结果类型 |
| --- | --- | --- |
| `Int.succ_nonneg(x, h)` | `when (x >= 0)` | `when (x + 1 >= 0)` |
| `Int.succ_lt_succ(x, y, h)` | `when (x < y)` | `when (x + 1 < y + 1)` |
| `Int.add_one_le_of_lt(x, y, h)` | `when (x < y)` | `when (x + 1 <= y)` |

[字节与切片边界](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/byte-successor.sp)用前两个函数保持字节的两端约束，再用第三个函数将合法下标移到元素右边的切片终点。终点可以等于长度，此时[不能用作下标](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/reject/integer-index-endpoint.sp)。

## 整数除法与取余

`Int.is_nonzero(x)` 对零返回 `false`，对其他整数返回 `true`。`Int.NonZero` 持有整数及其非零证据。`Int.divide(x, y)` 和 `Int.remainder(x, y)` 都要求第二个参数满足此约束。商和非负余数按[欧几里得除法](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-lit)计算。[分支检查和调用示例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/integer-division.sp)

## MLTT 基础

| 类型及其形成 | 构造 | 消去与计算 |
| --- | --- | --- |
| `Unit`（记作 `(:)`）、`Empty` 均在 `Type@<0>` | `()` 是 `(:)`／`Unit` 的唯一项，`Empty` 的构造子集合为空 | `Unit.inductor(C, d, ())` 给出 `d`。对 `x : Empty` 的 `match x {}` 给出 `C(x)`，没有构造子计算分支。 |
| `Either[A, B] : Type@<u \/ v>` | `Left` 携带 A，`Right` 携带 B | `Either.inductor` 选中对应分支，用其中的值调用该分支函数。 |
| `Bool`、`Nat` 均在 `Type@<0>` | Bool 的两支给出 `false`、`true`。Nat 用 `Zero` 和 `Succ` | `Bool.inductor` 分别返回两端的证明或值。`Nat.inductor(C, z, s, Zero)` 给出 `z`，在 `Succ(k)` 上给出 `s(k, Nat.inductor(C, z, s, k))`。 |
| `List[A] : Type@<u>`，其中 `A : Type@<u>` | `Empty {}` 与 `Item { value: x, rest: xs }` | `List.inductor(C, e, step, [])` 得到 `e`。在 `Item` 上把首项、原尾部及尾部的归纳结果传给 `step`。 |
| `W[A, B] : Type@<u \/ v>`，`B(a)` 是标签 a 的分支索引类型 | `Sup(a, children)`，其中 `children : B(a) -> W[A, B]` | `W.inductor(C, step, Sup(a, f))` 给出 `step(a, f, i => W.inductor(C, step, f(i)))`。递归只作用于构造子给出的直接子树。 |
| `Id[A, a, b] : Type@<u>`，其中 `a, b: A` | `refl(a): Id[A, a, a]` | `Id.inductor(C, d, p): C(p)`，`Id.inductor(C, d, Id.refl(a)) ≡ d`。 |

消去器的动机 `C` 可以依赖被消去的值，其宇宙层级单独量化。表中的 `Succ(k)` 和 `Sup(a, f)` 简写对应源码里的具名字段构造。`Bool` 在声明中指定默认模式 `Bool.True {}`，在 `Bool` 下，预加载的字面量 `true` 与 `Bool.True {}` 定义相等，`false` 与 `Bool.False {}` 定义相等。根模式在 `Bool.True` 分支上恒成功，在 `Bool.False` 分支上恒失败。[宇宙](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-universe)、[归纳类型](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-inductive)与[默认匹配](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-default-match)

`List` 是列表字面量、显式构造和 `os.Path.bytes` 共用的归纳族。`List.inductor[A](C, empty, item, xs)` 对原尾部递归一次，`item(x, tail, ih)` 中的归纳假设具有类型 `C(tail)`。空列表的元素类型由调用上下文给出。[列表字面量](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-list-literals)

`Refined[A, P]` 通过 `value` 和擦除字段 `erased field valid` 分别保存基础值与类型为 `P(value)` 的证据。`valid` 在运行时不保留载荷，只能用于类型、静态证明、擦除位置和空类型消去；需要携带运行时可读数据时，使用依赖元组或不含 `erased` 的普通记录。`refines value;` 按[普通记录规则](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-record-projection)提供基础投影和基础模式，并在期望该记录时允许[自动引入](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-refinement-intro)。不能合成 `valid: _` 时须显式提供 `P(value)` 的见证。

## 列表与分块扫描

`List.length[X](xs)` 以 `Int` 返回元素个数。`List.every[X](xs, test)` 从左向右检查，遇到第一个失败的元素就停止。空列表的长度为零，对任意谓词都返回 `true`；要求非空的输入须另外检查。

`List.append[X](xs, ys)` 把 `ys` 接在 `xs` 后面。只关心折叠结果时，不必先拼接列表。元素类型 `X` 和状态类型 `S` 可以处在不同的宇宙层。两种折叠都接收纯函数，空列表都返回初态。

| 调用 | 结果 |
| --- | --- |
| `List.fold_left[X, S](step, s, [x, y])` | `step(step(s, x), y)` |
| `List.fold_right[X, S](step, s, [x, y])` | `step(x, step(y, s))` |

例如按十进制从左到右读入数字，先读 `[1, 2]` 得到 12，再读 `[3]` 得到 123。`List.fold_left_append` 证明了对任意两段输入，传递中间状态和一次读完整段的结果相同。这个等式不允许交换两段的顺序，也不替调用方验证数字的范围。

```spore
fn digit(n: Int, x: Int) -> Int { 10 * n + x }
fn read(n: Int, xs: List[Int]) -> Int { List.fold_left[Int, Int](digit, n, xs) }
fn chunks(n: Int, xs: List[Int], ys: List[Int]) -> (
    read(n, List.append[Int](xs, ys)) ~= read(read(n, xs), ys)
) { List.fold_left_append[Int, Int](digit, n, xs, ys) }
```

## 运行时可变单元

`Ref[A]` 是 `Type@<u>`（其中 `A : Type@<u>`）上的原语可变单元类型。`Ref.new(initial)` 分配独立的新单元，`Ref.get(cell)` 读取当前值，`Ref.set(cell, value)` 原地更新单元内容并返回 `()`。三个原语均标为 `~>`，只能在运行时上下文中调用；复制 `Ref[A]` 值共享同一单元身份。详见 [D-ref](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#d-ref) 与[可变单元示例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/ref-basic.sp)。

## 同一类型与相等

`a ~= b` 形成 `builtin.Id[A, a, b]`。这个原语类型族具备 Kan 结构，允许沿路径运输同一证明。`Id.refl(a)` 给出反身证明，模块级透明别名 `refl` 在每个层级展开为 `Id.refl`。`Id.inductor` 实现同一类型的依赖归纳规则（J 规则）。动机 `C[x: A]: (q: Id[A, a, x]) -> Type@<v>` 从 q 的类型取得端点 x。对于任意动机 C 和基例 d，`Id.inductor(C, d, Id.refl(a)) ≡ d` 是定义等式，因此 `Id.refl(d)` 就能证明 `Id.inductor(C, d, Id.refl(a)) ~= d`。[同一类型](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-id)

`transport(F, p, v)` 以 `[x] => _ => F(x)` 为动机使用 `Id.inductor`，得出 `F(b)` 的值。反身运输直接定义归约为 v，因而 `Id.refl(v)` 足以证明 `transport(F, Id.refl(a), v) ~= v`。`symm`、`compose` 和 `congr_arg` 均由运输定义。`Subsingleton[A]` 表示任意两个 A 的值之间都有 `Id` 证据，`UniqueId[A]` 表示同端点的两条 `Id` 证据之间都有高阶 `Id`；给定 `unique: UniqueId[A]` 后，`squash(unique, p, q)` 用 `unique(p, q)` 构造 `p ~= q`，端点从两份证据推断。

## 立方路径与 Kan 契约

`a ~~ b` 形成 `builtin.Path[A, a, b]`，按定义展开为 `@i -> A@[i = 0 => a, i = 1 => b]`。`Path.refl(a)` 用普通函数体给出常值路径 `@_ => a`。`path_congr_arg` 把函数作用在路径的每个点上，`function_path_from_pointwise` 将逐点路径提升为函数路径。`path_symm` 和 `path_compose` 由 `path_transport` 定义。给定 `UniquePath[A]`，`path_squash(unique, p, q)` 构造 `p ~~ q`。[立方路径](https://github.com/spore-lang/spore-spec/blob/main/spec/semantics.md#s-path)与[端点计算示例](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/dynamic/ok/builtin-path-computation.sp)

`Path.inductor`、`Path.inductor_refl`、`path_transport` 与 `path_transport_refl` 是 Cartesian-Minimal 的 Kan 原语接口。反身情形一般需要[显式路径见证](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/accept/path-isset.sp)。

| 调用 | 见证的路径 |
| --- | --- |
| `Path.inductor_refl[A, a](C, d)` | `Path.inductor[A, a, a](C, d, Path.refl(a)) ~~ d` |
| `path_transport_refl[A, a](F, v)` | `path_transport[A, a, a](F, Path.refl(a), v) ~~ v` |

若两端恰好定义相等，可以使用常值路径。仅凭输入是 `Path.refl(a)`，不能将[路径归纳](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/reject/path-induction-refl-not-defeq.sp)或[路径运输](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/reject/path-transport-refl-not-defeq.sp)的结果按定义归约到基例或原值。

## 同一证明、路径与函数外延性

`id_to_path(p)` 沿同一证明 p 运输常值路径，`path_to_id(q)` 沿路径 q 运输反身证明。两者保持端点，需显式调用。[往返证明](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/accept/identity-path-bridges.sp)分别给出 `path_to_id(id_to_path(p)) ~~ p` 和 `id_to_path(path_to_id(q)) ~~ q`。

`funext(h)` 从 `h: (x: A) -> (f(x) ~= g(x))` 得到 `f ~= g`。`id_to_path` 把每个 `h(x)` 转为路径，`function_path_from_pointwise` 把它们组合为函数路径，`path_to_id` 再给出函数的同一证明。`funext` 按[函数体展开](https://github.com/spore-lang/spore-spec/blob/main/spec/conformance/cases/static/accept/funext-unfolds.sp)，不依赖函数外延性公设。
