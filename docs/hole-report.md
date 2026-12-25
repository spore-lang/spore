# HoleReport v1

A hole is an unfinished expression, not a proof or an executable value. `spore check --json` still exits unsuccessfully on `@{}`. When checking reaches that expression, the `unsolved_hole` diagnostic carries a `hole` object. This is a report for **one location**, not an inventory: checking stops at the first error. An unrelated error can prevent a report. An inference request (`_`) never gets a hole ID.

## Preview a replacement

In a copy of [grow.sp](../examples/grow.sp), change only the first function to `fn grow(n: Int) -> Int { @{} }`. Keep the law and its proof intact. The following commands use `jq` to extract the ID from the expected failure:

```sh
spore check --json grow.sp > report.json
id=$(jq -r '.diagnostics[] | select(.hole.schema_version == 1) | .hole.id' report.json)
spore check-fill grow.sp --hole "$id" --expr 'n + 2'
spore check-fill grow.sp --hole "$id" --expr 'n + 1'
```

Both expressions have type `Int`. The first fails the original law. The second prints one JSON edit with `file`, `byte_start`, `byte_end` and `replacement` (here `"(n + 1)"`). By default the command does **not** write files, execute the program, run tests or fetch dependencies. On failure it returns nonzero and prints a JSON error instead of an edit.

Use the same target and compiler for both commands: one `.sp` file with sibling imports, or a project directory or `spore.toml`. If you used `check --script`, use `check-fill --script` too. Both commands recognize inline metadata and resolve the same script dependencies offline. For a project, use the project target, not an individual source file. The check includes the resolved project graph and platform contract; only an application module may be edited. A standalone check cannot validate other projects that import the file.

## Schema

The CLI location is `diagnostics[i].primary_span` (file and one-based line/column range). The LSP location is the document URI and diagnostic `range` (zero-based UTF-16). `diagnostics[i].hole` and the LSP diagnostic's `data` share these required fields:

| Field | JSON type | Meaning |
| --- | --- | --- |
| `schema_version` | integer | `1`. Reject unknown versions; ignore additional fields within v1. |
| `id` | string | Opaque ID bound to this hole's file and offset, ordered source names and contents, resolved project manifests and the project lockfile, if present. |
| `byte_start`, `byte_end` | integers | Zero-based half-open UTF-8 byte range of the exact `@{}` token in that file. |
| `definition` | string or null | Unqualified name of the enclosing module or type member for a supported body, otherwise null. Not an edit permission. |
| `expected_type` | string or null | Displayed goal supplied by the checker. Null if the expression must synthesize a type. |
| `static_position` | boolean | Whether the checker is in a static position, not a summary of what the enclosing function may do. |
| `bindings` | array | Visible locals by name. Each has `name` and `ty` strings and an `erased` boolean. An erased binding is not a runtime input. |
| `evidence` | array of strings | Distinct propositions from the current branches. Patterns on one subject stay distinct, e.g. `when (let x = d)` and `when (0 = d)`. No search for additional consequences. |
| `related_signatures` | array of strings | Signature hints mentioning the enclosing declaration's name. A token match in the same scope is neither name resolution nor a complete list of laws. |

Type and evidence strings are for display, not stable syntax or proof certificates. The historical bootstrap batch format and `spore holes` are not this interface. Named holes, batch solving, ranking, budgets and cross-module dependency discovery are not supported.

## What is fixed?

The caller selects a hole in a trusted original and retains its ID. Only holes in the bodies of `fn`, `static`, `method` and `property` declarations at module or type scope are eligible. Signatures, block-local declarations, assertions and `test_` definitions are report-only. A definition without a written result type has no such constraint to preserve.

`check-fill` checks the original again, parses one expression, groups it to preserve precedence and replaces the reported range in memory. A proposal cannot introduce a new explicit hole, axiom declaration, primitive declaration or import. An ordinary name such as `axiom` is allowed. The ordinary checker must accept the entire modified snapshot, including its original signatures, purity constraints, properties and proofs. A second outstanding hole prevents success.

An ID detects stale input; it is **not** authorization. Do not accept a new ID or a modified checkout from the proposer. After reviewing a preview, the author can authorize that expression for one invocation:

```sh
spore check-fill grow.sp --hole "$id" --expr 'n + 1' --apply
```

The CLI locks the regular target file, stages the edit next to it, checks the snapshot and replacement again, then replaces the file by rename. Reusing the ID after a successful edit fails. This is an explicit local write, not a capability to hand to an untrusted proposer. Keep other writers out of the checkout: the advisory lock cannot stop an editor that ignores it, and the rename is not a transaction over other files. Recheck and test the saved project. A weak property can still [admit a wrong answer](verification.md#what-if-the-specification-is-wrong).

## Editor actions

Hover over the reported token to see the goal, bindings, evidence and signature hints. `textDocument/codeAction` can offer a `quickfix` when a single non-erased local has the displayed goal type. For a goal `p ~= q` between local identity proofs (or `p ~~ q` between local paths), a single matching local `Id.is_set` (or `is_set`) proof can instead yield an explicit `Id.by_uniqueness(u, p, q)` (or `Path.by_uniqueness(u, p, q)`) suggestion. No proof is merged implicitly. Matching text alone is insufficient: the proposed replacement must pass a fresh check with the open sibling buffers. The edit targets the reported UTF-16 range and document version; it is never applied automatically. For `grow`, substituting `n` breaks the law, so no such fix is offered. The editor checks a document and its sibling imports, not the platform project.
