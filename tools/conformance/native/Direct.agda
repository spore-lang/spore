{-# OPTIONS --safe --without-K --two-level #-}

module Direct where

open import ManagedImage hiding (_<_; at)
open import ManagedRuntime
open import ManagedFold
open import Fold
open import Client
open import Delivery
open import SourceFold
open import Sibling
open import SourceFolds using (module Input)
open import Inference.Program.SourceCertificate using (group)
open import Inference.Program.Rank group using (Envs; base; extend; nil′)
open import Inference.Program.Relation group using (scalar)
open import Inference.Program.Replay 0 using (Query; lit; flag)
import Inference.Program.Operands as O
import Inference.Program.OperandSoundness as Sound
import SourceAgreement as A
open import ObservedImage using (program)
open Machine program
open Check program
open import DirectCode
import DirectSource

module Simulation {X : Set} (d : X) (P : ℕ → List X → X → Set)
    (xs : List ℤ) (n : ℤ) (p : X) {f : O.Algebra X}
    (valid′ : Sound.AtIndex.Input d P Input.File.signature O.unchanged (p ∷ []) f) where
  ρ = list xs ∷ lit n ∷ []
  env : Envs base (Query.Γ Input.File.query′) ρ ρ
  env = extend (data-list xs) tt (extend (scalar n) tt nil′)
  module R = A.Run d P env valid′

  value = fold xs p (project f)
  source : R.answer ≡ hit value
  source = trans R.computes (DirectSource.For.computes d n p xs refl [] R.Read.history f)

  -- The same witness also covers a different target representation
  -- of each family and any closures satisfying the pointwise laws.
  preserves : ∀ (r : Representation X) {c} → Implements r (number n) (project f) c →
    Σ X λ z → (R.answer ≡ hit z) ×
      Calls entry (arguments direct (spine xs) (number n) (Representation.B r p) c)
        (Representation.C r z)
  preserves r impl = value , source , All.computes code r (number n) xs p impl

open Example
module App = Simulation (pos 0) Family xs n a (inputs n a)

main : ∀ z → Calls entry (arguments direct (spine xs) (number n) (number a) bank′) (number z) →
  Runs start (number z)
main z e = result ▷ (result ▷ result ▷ e ▷ result) ▷ result

end-to-end : Certified (render direct xs n a) (Family 1 []) readout App.R.answer
end-to-end =
  let z , source , machine = App.preserves ints (client n)
  in seal (render direct xs n a) (Family 1 []) readout (hit z) App.R.typed source refl (main z machine) refl refl
