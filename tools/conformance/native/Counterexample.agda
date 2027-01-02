{-# OPTIONS --safe --without-K #-}

module Counterexample where

open import ManagedImage
open import ManagedRuntime
open import Client using (show; _<>_; module Example)
open import Fold
open import ManagedFold
open import ObservedImage using (program; interpreted; stdout)
open Machine program
open Check program

entry = recursive 9
bank′ = callbacks 3
open Example

client : Implements ints (number n) (project (operations n)) bank′
client = implements (λ _ _ → result) (λ _ _ → result) (λ _ _ _ → result)
  (λ _ → result) (λ _ → result)

expected = show (fold xs (pos 0) (project (operations n)))

matched : (interpreted ≡ expected) × (stdout ≡ expected <> "\n")
matched = refl , refl

one = pos 8 ∷ []

-- The negative image passes (k,alt) to both children. On the compiled
-- seed 0 the mistake is invisible. A different input distinguishes it.
observed : Calls entry (arguments direct (spine one) (number n) (number a) bank′)
  (number (pos 7))
observed =
  result ▷ result ▷ (result ▷ result) ▷
  result ▷ result ▷ (result ▷ result) ▷
  result ▷ result ▷ result ▷ result

would-require : Lowered direct entry → Calls entry
  (arguments direct (spine one) (number n) (number a) bank′) (number (pos 15))
would-require h = All.computes h ints (number n) one a client

reject : ¬ (Lowered direct entry)
reject h with deterministic observed (would-require h)
... | ()
