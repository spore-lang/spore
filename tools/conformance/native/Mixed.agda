{-# OPTIONS --safe --without-K --two-level #-}

module Mixed where

open import ManagedImage hiding (_<_; at)
open import ManagedRuntime
open import ManagedFold using (some)
open import Client
open import Delivery
open import SourceFold using (list; data-list)
open import SourceFolds using (module Input)
open import Inference.Program.SourceCertificate using (group)
open import Inference.Program.Rank group using (Envs; base; extend; nil′)
open import Inference.Program.Relation group using (scalar)
open import Inference.Program.Replay 0 using (Query; lit)
import Inference.Program.BranchSoundness as Typed
import Inference.Program.Operands as O
import Inference.Program.OperandSoundness as Sound
import SourceAgreement as A
open import ObservedImage using (program)
open Machine program
open import Indexed
open import IndexedCode
import IndexedSource

module Simulation {X : Set} (d : X) (P : ℕ → List X → X → Set)
    (xs : List ℤ) (n : ℤ) (p : X) {f : O.Algebra X}
    (valid′ : Sound.AtIndex.Input d P Input.File.signature O.unchanged (p ∷ []) f) where
  ρ = list xs ∷ lit n ∷ []
  env : Envs base (Query.Γ Input.File.query′) ρ ρ
  env = extend (data-list xs) tt (extend (scalar n) tt nil′)
  module R = A.Run d P env valid′

  value = visit xs p (project f)
  source : R.answer ≡ hit value
  source = trans R.computes
    (IndexedSource.For.computes d xs n refl [] R.Read.history p f O.unchanged)

  preserves : ∀ (r : Layout X) {c} → Implements r (number n) (project f) c →
    Σ X λ z → (R.answer ≡ hit z) ×
      Calls entry (arguments (spine xs) (number n) (B r p) c)
        (some (C r (change (project f) p) z))
  preserves r impl = value , source , computes r xs (number n) p impl

open Example
module App = Simulation (point (pos 0)) Family xs n (point a) (IndexedSource.inputs n a)

payload : Choice Cell → ℤ
payload miss = pos 0
payload (hit z) = snd z

target = point (a +ℤ n)
typed-result = Family 1 (target ∷ [])

-- The runtime record contains an anchor even though the client prints
-- only its payload. Recover the erased equality from the source proof.
anchor : fst App.value ≡ a +ℤ n
anchor = extract (subst (Typed.Answer Input.File.mode typed-result) App.source App.R.typed)
  where
  extract : ∀ {z} → Typed.Answer Input.File.mode typed-result (hit z) → fst z ≡ a +ℤ n
  extract (Typed.some e) = e

main : ∀ z → Calls entry (arguments (spine xs) (number n) (number a) bank′)
  (some (C concrete target z)) → Runs start (number (snd z))
main z e = result ▷ (result ▷ result ▷ e ▷ result) ▷ result

end-to-end : Certified (render-indexed xs n a) typed-result payload App.R.answer
end-to-end =
  let z , source , machine = App.preserves concrete (client n)
  in seal (render-indexed xs n a) typed-result payload (hit z)
       App.R.typed source refl (main z machine) refl refl
