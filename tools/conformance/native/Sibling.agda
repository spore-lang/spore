{-# OPTIONS --safe --without-K #-}

module Sibling where

open import Foundation
open import Arithmetic.Integer using (pos)
import Inference.Program.Operands as O
import Inference.Program.OperandSoundness as Sound
open import SourceFolds using (module Input)
open Input.File using (signature)
open import Fold

module S = Sound.AtIndex (pos 0) Family signature

-- The validity proof is at all well-typed arguments. The second
-- operation produces an equality at its actual two argument indices.
valid : ∀ n → S.Valid O.unchanged (O.operations signature) (operations n)
valid _ 0 refl (p ∷ x ∷ []) refl _ = tt
valid _ 1 refl (b ∷ y ∷ []) refl _ = refl
valid _ 2 refl (b ∷ y ∷ d ∷ []) refl _ = tt
valid _ 3 refl (p ∷ []) refl _ = tt
valid _ 4 refl (p ∷ []) refl _ = tt
valid _ (suc (suc (suc (suc (suc j))))) () _ _ _

inputs : ∀ n p → S.Input O.unchanged (p ∷ []) (operations n)
inputs n p = S.supply′ refl (S.extend tt S.empty) (valid n)
