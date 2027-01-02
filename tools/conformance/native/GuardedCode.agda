{-# OPTIONS --safe --without-K #-}

module GuardedCode where

open import ManagedImage
open import ManagedRuntime
open import Fold
open import ManagedFold
open import ObservedImage using (program)
open Machine program
open Check program

entry = recursive 10
bank′ = callbacks 4

code : Lowered (guarded true) entry
code = lowered
  (λ n a c x last → last ▷ result)
  (λ t n a c x y b d z l r take′ prove′ join′ →
    result ▷ result ▷ l ▷
    result ▷ result ▷ result ▷ r ▷
    take′ ▷ prove′ ▷ join′ ▷ result)

short : ShortCircuit entry
short = shortcut (λ _ _ _ → result)
  (λ _ _ _ _ l → result ▷ result ▷ l ▷ result)

client : ∀ n → Implements ints (number n) (project (operations n)) bank′
client n = implements (λ _ _ → result) (λ _ _ → result) (λ _ _ _ → result)
  (λ _ → result) (λ _ → result)

option : ∀ {X : Set} → Representation X → Choice X → Value
option r (hit x) = some (Representation.C r x)
option r miss = none

runs : ∀ {X} (r : Representation X) ok xs n p {f c} → Implements r n f c →
  Calls entry (arguments (guarded ok) (spine xs) n (Representation.B r p) c)
    (option r (select ok (fold xs p f)))
runs r true xs n p ops = All.computes code r n xs p ops
runs r false xs n p {c = c} ops = ShortCircuit.skips short xs n (Representation.B r p) c
