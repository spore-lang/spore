{-# OPTIONS --safe --without-K --two-level #-}

module Guarded where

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
open import GuardedCode
import GuardedSource

module Simulation {X : Set} (d : X) (P : ℕ → List X → X → Set)
    (xs : List ℤ) (ok : Bool) (n : ℤ) (p : X) {f : O.Algebra X}
    (valid′ : Sound.AtIndex.Input d P Input.File.signature O.unchanged (p ∷ []) f) where
  ρ = list xs ∷ flag ok ∷ lit n ∷ []
  env : Envs base (Query.Γ Input.File.query′) ρ ρ
  env = extend (data-list xs) tt (extend (scalar ok) tt (extend (scalar n) tt nil′))
  module R = A.Run d P env valid′

  value = select ok (fold xs p (project f))
  source : R.answer ≡ value
  source = trans R.computes (GuardedSource.For.computes d n p xs ok refl [] R.Read.history f)

  preserves : ∀ (r : Representation X) {c} → Implements r (number n) (project f) c →
    Σ (Choice X) λ y → (R.answer ≡ y) ×
      Calls entry (arguments (guarded ok) (spine xs) (number n) (Representation.B r p) c)
        (option r y)
  preserves r impl = value , source , runs r ok xs (number n) p impl

open Example
-- Infer the bit from the source snapshot. Certified.declaration still
-- requires an exact match to the full rendering, also in the false case.
enabled = primStringEquality ObservedImage.source (Input.text <> render (guarded true) xs n a)
module App = Simulation (pos 0) Family xs enabled n a (inputs n a)

main : ∀ z → Calls entry (arguments (guarded enabled) (spine xs) (number n) (number a) bank′)
  (option ints z) → Runs start (number (readout z))
main (hit z) e = result ▷ (result ▷ result ▷ result ▷ e ▷ result) ▷ result
main miss e = result ▷ (result ▷ result ▷ result ▷ e ▷ result) ▷ result

end-to-end : Certified (render (guarded enabled) xs n a) (Family 1 []) readout App.R.answer
end-to-end =
  let z , source , machine = App.preserves ints (client n)
  in seal (render (guarded enabled) xs n a) (Family 1 []) readout z App.R.typed source refl (main z machine) refl refl
