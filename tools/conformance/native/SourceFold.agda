{-# OPTIONS --safe --without-K #-}

-- All names and positions below come from the source reader. At replay
-- time ObservedSources checks this declaration against the Rust checker.
module SourceFold where

open import Foundation
open import Arithmetic.Integer using (ℤ)
open import Inference.Program.Replay 0 using (pack; item; lit; none; Value)
open import Inference.Program.SourceCertificate using (group)
import Inference.Program.BranchInvocation as Invocation
import Inference.Program.CallTrace as History
import Inference.Program.Operands as O
open import SourceFolds using (module Input)
open Input using (module File; module Proof)
open File using (query′; signature; layout; mode)

module H = History group query′ layout
module I = Invocation group query′ layout signature mode (fst Proof.typed)

list : List ℤ → Value
list [] = none
list (x ∷ xs) = pack item (lit x) (list xs)

open import Inference.Program.Relation group using (Spine; Scalar; scalar; empty′; cell′)

data-list : ∀ xs → Spine (Scalar lit) (list xs) (list xs)
data-list [] = empty′
data-list (x ∷ xs) = cell′ (scalar x) (data-list xs)

-- Recover the actual argument and family substitutions from the
-- selected occurrence; do not transcribe a second copy of the syntax.
update : ∀ {X : Set} (d p : X) (f : O.Algebra X)
  {K v ξ ts c} → H.Descent K v ξ ts c → O.Algebra X
update d p f {c = c} _ = snd (O.Eval.advance d f c (p ∷ []))

reindex : ∀ {X : Set} (d p : X) (f : O.Algebra X) (α : O.Indices X)
  {K v ξ ts c} → H.Descent K v ξ ts c → O.Indices X
reindex d p f α {c = c} _ = snd (snd (O.shift d (p ∷ [] , f , α) c))
