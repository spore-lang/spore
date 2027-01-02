{-# OPTIONS --safe --without-K #-}

module DirectSource where

open import Foundation
open import Arithmetic.Integer using (ℤ)
open import Evidence.Decision using (hit)
open import Inference.Program.Replay 0 using (lit)
open import Inference.Program.SourceCertificate using (group)
open import Inference.Program.Telescope group using (load; done′; given)
open import Inference.Program.SourcePath group using (via; at-site; match-step; try-step; commit-step; determined)
import Inference.Program.Branch as B
import Inference.Program.Operands as O
open import Fold
open import SourceFold
open H using (node; module Visit; module Descent; same-arguments)
open I using (Trace; Address; original)

-- Determine the row from the actual source history. No equality of
-- recursive histories, proof irrelevance or function extensionality.
module For {X : Set} (d : X) (n : ℤ) (p : X) where
  open I.Execute d using (walk)

  computes : ∀ xs {t v γ} → γ ≡ list xs ∷ lit n ∷ [] → (a : Address) →
    (h : Trace t v γ) → ∀ f →
    fst (walk original a h (p ∷ [] , f , O.unchanged)) ≡ hit (fold xs p (project f))
  computes [] refl a (node position _ kids) f
    with determined (Visit.arrived position)
      (via (match-step (load refl)) (via (try-step refl) (via commit-step at-site)))
  ... | refl , refl = refl
  computes (x ∷ xs) refl a (node position _ kids) f
    with determined (Visit.arrived position)
      (via (match-step (load refl)) (via (try-step refl) (via (try-step refl) (via commit-step at-site))))
  ... | refl , refl
    rewrite computes xs (same-arguments (Descent.evaluated (kids B.this))
              (given (load refl) (given (load refl) done′)))
            (((1 ∷ []) , []) ∷ a) (Descent.subtree (kids B.this)) (update d p f (kids B.this))
          | computes xs (same-arguments (Descent.evaluated (kids (B.next B.this)))
              (given (load refl) (given (load refl) done′)))
            (((1 ∷ []) , (0 ∷ [])) ∷ a)
            (Descent.subtree (kids (B.next B.this))) (update d p f (kids (B.next B.this))) = refl
