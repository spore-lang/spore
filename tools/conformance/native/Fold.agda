{-# OPTIONS --safe --without-K #-}

-- A common interface for the open source computation and the actual
-- managed entry points. The two recursive invocations have different
-- arguments even when their results happen to be equal.
module Fold where

open import Foundation
open import Evidence.Decision using (Choice; hit; miss)
open import Arithmetic.Integer using (ℤ; pos; _+ℤ_; invert)
import Inference.Program.Operands as O
import Callback

select : ∀ {X : Set} → Bool → X → Choice X
select false _ = miss
select true x = hit x

record Bank (A : Set) : Set where
  constructor bank
  field
    take prove join alt k : A
open Bank public

swap : ∀ {A} → Bank A → Bank A
swap (bank t d j a k′) = bank t d j k′ a

private
  variable X : Set

project : O.Algebra X → Bank (List X → X)
project f = bank (f 0) (f 1) (f 2) (f 3) (f 4)

combine : Bank (List X → X) → X → X → X → X
combine c p x y =
  let b = take c (p ∷ x ∷ [])
      d = prove c (b ∷ y ∷ [])
  in join c (b ∷ y ∷ d ∷ [])

fold : List ℤ → X → Bank (List X → X) → X
fold [] p c = k c (p ∷ [])
fold (_ ∷ xs) p c = combine c p (fold xs p c) (fold xs p (swap c))

-- Gap stores b - y. Its erased equality must hold at those exact
-- indices, not just at some pair of integers.
Family : ℕ → List ℤ → ℤ → Set
Family 0 [] _ = ⊤
Family 1 [] _ = ⊤
Family 2 (b ∷ y ∷ []) d = d ≡ b +ℤ invert y
Family _ _ _ = ⊥

operations : ℤ → O.Algebra ℤ
operations = Callback.Eval.siblings
