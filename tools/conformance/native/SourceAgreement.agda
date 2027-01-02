{-# OPTIONS --safe --without-K --two-level #-}

-- Use both executions. The open answer and events come from the Rust
-- checker replay. The computation we induct over comes from reading
-- the source alone. The spec proves that these agree after instantiation.
module SourceAgreement where

open import Foundation
open import Evidence.Decision using (Choice)
open import Inference.Program.SourceCertificate using (group)
open import Inference.Program.Replay 0 using (Query)
open import Inference.Program.Rank group using (Envs; base)
open import Inference.Program.BranchRun using (turn)
open import Inference.Program.BranchSoundness using (Answer)
import Inference.Program.Operands as O
import Inference.Program.OperandSoundness as Sound
open import SourceFolds using (module Input)
open Input using (module Proof; module File)
import ObservedSources
module Observed = ObservedSources.Input

-- Keep both histories parametric during type checking. In particular,
-- none of these equalities reduces a termination witness on an open list.
module Both (reader checker : Proof.Semantics.Execution)
    {X : Set} (d : X) (P : ℕ → List X → X → Set)
    {ρ} (env : Envs base (Query.Γ File.query′) ρ ρ)
    {p} {f : O.Algebra X}
    (input : Sound.AtIndex.Input d P File.signature O.unchanged (p ∷ []) f) where
  module Read = Proof.Semantics.Given reader env
  module Checked = Proof.Semantics.Given checker env
  module Source = Read.With d P input
  module Terms = Checked.With d P input
  module Compare = Proof.Semantics.Compared reader checker env

  answer : Choice X
  answer = Terms.read-term

  typed : Answer File.mode (P (O.count File.signature) Terms.inferred) answer
  typed = Terms.from-source

  same : Source.read-term ≡ answer
  same = cong (turn (O.Eval.value d f (p ∷ []))) Compare.same-answer

  computes : answer ≡ Source.value
  computes = trans (sym same) Source.computes

  -- Includes the environment, argument and branch labels in the log.
  events : Read.events ≡ Checked.events
  events = Compare.same-events

-- Keep the concrete trees folded when instantiating the open theorem.
-- Their definitions remain available to clients via `unfolding`.
opaque
  read-execution checked-execution : Proof.Semantics.Execution
  read-execution = Proof.execute
  checked-execution = Observed.checkedRun

module Run = Both read-execution checked-execution
