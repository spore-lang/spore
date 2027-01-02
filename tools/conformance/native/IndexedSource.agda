{-# OPTIONS --safe --without-K #-}

module IndexedSource where

open import Foundation
open import Arithmetic.Integer using (ℤ; pos)
open import Evidence.Decision using (hit)
open import Inference.Program.Replay 0 using (lit)
open import Inference.Program.SourceCertificate using (group)
open import Inference.Program.Telescope group using (load; done′; given)
open import Inference.Program.SourcePath group using (via; at-site; match-step; try-step; commit-step; determined)
import Inference.Program.Branch as B
import Inference.Program.Operands as O
import Inference.Program.OperandSoundness as Sound
open import SourceFolds using (module Input)
open import SourceFold
open import Indexed
open H using (node; module Visit; module Descent; same-arguments)
open I using (Trace; Address; original)

module S = Sound.AtIndex (point (pos 0)) Family Input.File.signature

valid : ∀ n → S.Valid O.unchanged (O.operations Input.File.signature) (operations n)
valid _ 0 refl (a ∷ []) refl _ = refl
valid _ 1 refl (a ∷ y ∷ []) refl _ = refl
valid _ 2 refl (a ∷ []) refl _ = refl
valid _ 3 refl (a ∷ y ∷ w ∷ []) refl _ = refl
valid _ 4 refl (a ∷ l ∷ r ∷ []) refl _ = refl
valid _ 5 refl (a ∷ []) refl _ = refl
valid _ (suc (suc (suc (suc (suc (suc j)))))) () _ _ _

inputs : ∀ n a → S.Input O.unchanged (point a ∷ []) (operations n)
inputs n a = S.supply′ refl (S.extend refl S.empty) (valid n)

-- Keep the current family substitution open. The first child changes
-- both its data index and its dependent field, capturing the old field.
module For {X : Set} (d : X) where
  open I.Execute d using (walk)

  computes : ∀ xs n {t v γ} → γ ≡ list xs ∷ lit n ∷ [] → (a : Address) →
    (h : Trace t v γ) → ∀ p f α →
    fst (walk original a h (p ∷ [] , f , α)) ≡ hit (visit xs p (project f))
  computes [] n refl a (node position _ kids) p f α
    with determined (Visit.arrived position)
      (via (match-step (load refl)) (via (try-step refl) (via commit-step at-site)))
  ... | refl , refl = refl
  computes (x ∷ xs) n refl a (node position _ kids) p f α
    with determined (Visit.arrived position)
      (via (match-step (load refl)) (via (try-step refl) (via (try-step refl) (via commit-step at-site))))
  ... | refl , refl
    rewrite computes xs x (same-arguments (Descent.evaluated (kids B.this))
              (given (load refl) (given (load refl) done′)))
            (((1 ∷ []) , []) ∷ a) (Descent.subtree (kids B.this))
            (change (project f) p) (update d p f (kids B.this)) (reindex d p f α (kids B.this))
          | computes xs n (same-arguments (Descent.evaluated (kids (B.next B.this)))
              (given (load refl) (given (load refl) done′)))
            (((1 ∷ []) , (0 ∷ [])) ∷ a) (Descent.subtree (kids (B.next B.this)))
            p (update d p f (kids (B.next B.this))) α = refl
