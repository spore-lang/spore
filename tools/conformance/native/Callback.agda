{-# OPTIONS --safe --without-K #-}

module Callback where

open import Foundation
open import Arithmetic.Integer using (pos; _+ℤ_; invert)
import Inference.Program.Operands as O
open import Agda.Builtin.String using (String; primStringAppend)

-- Give the closed caller's arithmetic one definition. The source printer
-- supplies variable names (including projections); the source computation
-- supplies the corresponding payloads. The fallback is unreachable by
-- a well-typed call, as for Operands.Eval.
module Bodies {A : Set} (plus minus : A → A → A) (fallback : A) where
  siblings : A → O.Algebra A
  siblings _ 0 (a ∷ x ∷ []) = plus a x
  siblings _ 1 (b ∷ y ∷ []) = minus b y
  siblings _ 2 (b ∷ y ∷ d ∷ []) = plus b d
  siblings i 3 (a ∷ []) = minus i a
  siblings i 4 (a ∷ []) = plus i a
  siblings _ _ _ = fallback

  indexed : A → O.Algebra A
  indexed i 0 (a ∷ []) = plus a i
  indexed _ 1 (a ∷ y ∷ []) = minus a y
  indexed i 2 (a ∷ []) = minus i a
  indexed _ 3 (a ∷ y ∷ w ∷ []) = plus a w
  indexed _ 4 (a ∷ l ∷ r ∷ []) = plus l r
  indexed i 5 (a ∷ []) = plus a i
  indexed _ _ _ = fallback

infixr 5 _<>_
_<>_ = primStringAppend

module Print = Bodies (λ a b → a <> " + " <> b) (λ a b → a <> " - " <> b) ""
module Eval = Bodies _+ℤ_ (λ a b → a +ℤ invert b) (pos 0)
