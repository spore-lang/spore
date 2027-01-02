{-# OPTIONS --safe --without-K #-}

-- A child can change the field, the result motive and every callback.
-- Its result belongs to C(n,p); the other one belongs to C(n,change(n,p)).
module Indexed where

open import Foundation
open import Arithmetic.Integer using (ℤ; pos; _+ℤ_; invert)
import Inference.Program.Operands as O
import Callback

record Functions (X : Set) : Set where
  constructor handlers
  field
    change : X → X
    witness : X → X → X
    seed : X → X
    back mix : X → X → X → X
    last : X → X
open Functions public

private
  variable X : Set

project : O.Algebra X → Functions X
project f = handlers
  (λ a → f 0 (a ∷ []))
  (λ a y → f 1 (a ∷ y ∷ []))
  (λ a → f 2 (a ∷ []))
  (λ a y w → f 3 (a ∷ y ∷ w ∷ []))
  (λ a l r → f 4 (a ∷ l ∷ r ∷ []))
  (λ a → f 5 (a ∷ []))

specialize : Functions X → X → Functions X
specialize f p = handlers id (λ _ → witness f p) (λ _ → seed f p)
  (λ _ y _ → y) (λ _ → mix f p) (λ _ → seed f p)

visit : List ℤ → X → Functions X → X
visit [] p f = last f p
visit (_ ∷ xs) p f =
  let b = change f p
      l = visit xs b (specialize f p)
      r = visit xs p f
  in mix f b (back f p l (witness f p l)) r

-- At the client, retain the index of each payload before erasure.
-- A witness has to establish the difference for those very operands.
Cell = ℤ × ℤ

point : ℤ → Cell
point i = i , i

Family : ℕ → List Cell → Cell → Set
Family 0 [] a = fst a ≡ snd a
Family 1 (a ∷ []) y = fst y ≡ snd a
Family 2 (a ∷ y ∷ []) w = w ≡ point (snd a +ℤ invert (snd y))
Family _ _ _ = ⊥

operations : ℤ → O.Algebra Cell
operations n j xs =
  let f = Callback.Eval.indexed n
      a = snd (O.get (point (pos 0)) xs 0)
      changed = f 0 (a ∷ [])
      index : ℕ → ℤ → ℤ
      index = λ { 2 _ → a ; 3 _ → changed ; 4 _ → a ; 5 _ → changed ; _ v → v }
      v = f j (map snd xs)
  in index j v , v
