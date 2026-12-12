# Type relations in the language design

The bootstrap compiler implements trait declarations and `impl Trait for Type`.
The language design places subtype declarations in the header of a `type`
or `case`. This page describes the migration target. It has no effect on
which programs the compiler accepts.

## Declaring a relation

```text
type Named { pub field name: Str; }
type Card <: Named { pub field rank: Int; }
static ace: Named = Card { name: "Ace", rank: 1 };
```

`Card` inherits the `name` requirement. The same obligation can be written
`type Card where Card <: Named { pub field rank: Int; }`. Each `where`
entry names its subject, either a parameter bound by the declaration or
the current definition. Parameter constraints are assumptions. A relation
on the current definition needs independent evidence.

`Child <: Parent` and `Parent :> Child` describe the same direction of use.
When the parent is defined later, its requirements must already be available
from the child or satisfiable by permitted defaults. The parent cannot add
required storage to existing values or replace a fixed member.

## Checking a view

- Verify required fields, derived members and evidence. A view into an
  inductive root must cover its branches.
- Check variance and agreement of all paths to the same instantiated
  target. A diamond is valid when both paths produce equivalent observations.
- Distinguish type-item membership (`type T: Contract`) from subtyping.
  A standalone `T: Contract;` checks an existing fact. It adds no members.

In this grammar `impl` is an ordinary name. Standalone declarations such as
`impl Card <: Named;` and external subtype completion bodies are invalid.
See the Spore Spec rules G-relations, S-where, S-membership-completion,
S-relation-completeness, S-variance and S-path-coherence.
