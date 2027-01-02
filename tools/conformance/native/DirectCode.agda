{-# OPTIONS --safe --without-K #-}

module DirectCode where

open import ManagedImage
open import ManagedRuntime
open import Fold
open import ManagedFold
open import ObservedImage using (program)
open Machine program
open Check program

entry = recursive 9
bank′ = callbacks 3

-- Calls to the global declaration and its implicit arguments create
-- the callback environment afresh before each explicit recursive call.
code : Lowered direct entry
code = lowered
  (λ n a c x last → last ▷ result)
  (λ t n a c x y b d z l r take′ prove′ join′ →
    result ▷ result ▷ l ▷
    result ▷ result ▷ r ▷
    take′ ▷ prove′ ▷ join′ ▷ result)

client : ∀ n → Implements ints (number n) (project (operations n)) bank′
client n = implements (λ _ _ → result) (λ _ _ → result) (λ _ _ _ → result)
  (λ _ → result) (λ _ → result)
