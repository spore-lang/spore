{-# OPTIONS --safe --without-K #-}

module GuardedSource where

open import Foundation
open import Arithmetic.Integer using (ℤ)
open import Inference.Program.Replay 0 using (lit; flag)
open import Inference.Program.SourceCertificate using (group)
open import Inference.Program.Machine group using (move)
open import Inference.Program.Telescope group using (load; done′; given)
open import Inference.Program.SourcePath group using (via; at-site; match-step; try-step; guard-step; commit-step; determined)
import Inference.Program.Branch as B
import Inference.Program.Operands as O
open import Fold
open import SourceFold
open H using (node; module Visit; module Descent; same-arguments)
open I using (Trace; Address; original)

module For {X : Set} (d : X) (n : ℤ) (p : X) where
  open I.Execute d using (walk)

  computes : ∀ xs ok {t v γ} → γ ≡ list xs ∷ flag ok ∷ lit n ∷ [] → (a : Address) →
    (h : Trace t v γ) → ∀ f →
    fst (walk original a h (p ∷ [] , f , O.unchanged)) ≡ select ok (fold xs p (project f))
  computes [] true refl a (node position _ kids) f
    with determined (Visit.arrived position)
      (via (match-step (load refl)) (via (try-step refl)
        (via (guard-step (load refl) refl) (via commit-step at-site))))
  ... | refl , refl = refl
  computes [] false refl a (node position _ kids) f
    with determined (Visit.arrived position)
      (via (match-step (load refl)) (via (try-step refl)
        (via (guard-step (load refl) refl) (via (try-step refl) (via commit-step at-site)))))
  ... | refl , refl = refl
  computes (x ∷ xs) ok refl a (node position _ kids) f
    with determined (Visit.arrived position)
      (via (match-step (load refl)) (via (try-step refl) (via (try-step refl)
        (via (try-step refl) (via commit-step at-site)))))
  ... | refl , refl
    rewrite computes xs ok (same-arguments (Descent.evaluated (kids B.this))
              (given (load refl) (given (load refl) (given (load refl) done′))))
            (((2 ∷ []) , []) ∷ a) (Descent.subtree (kids B.this)) (update d p f (kids B.this))
          | computes xs true (same-arguments (Descent.evaluated (kids (B.next (B.first B.this))))
              (given (load refl) (given (λ k → move refl) (given (load refl) done′))))
            (((2 ∷ []) , (0 ∷ 0 ∷ [])) ∷ a)
            (Descent.subtree (kids (B.next (B.first B.this)))) (update d p f (kids (B.next (B.first B.this))))
    with ok
  ...   | false = refl
  ...   | true = refl
