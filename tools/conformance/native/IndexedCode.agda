{-# OPTIONS --safe --without-K #-}

-- The changing result family requires a representation indexed by the
-- field. In the first child that index is fixed to the caller's field.
module IndexedCode where

open import ManagedImage
open import ManagedRuntime
open import ManagedFold using (closed; recursive; some; gap; nil)
open import Indexed
open import ObservedImage using (program)
open Machine program

record Layout (X : Set) : Set where
  constructor layout
  field
    B : X → Value
    C : X → X → Value
    W : X → X → X → Value
open Layout public

restrict : ∀ {X} → Layout X → X → Layout X
restrict r a = layout (B r) (λ _ → C r a) (λ _ → W r a)

record Closures : Set where
  constructor closures
  field
    update prove initial raise combine finish : Value
open Closures public

arguments : Value → Value → Value → Closures → List Value
arguments xs n p (closures u w s b m k) = xs ∷ n ∷ p ∷ u ∷ w ∷ s ∷ b ∷ m ∷ k ∷ []

record Implements {X : Set} (r : Layout X) (n : Value) (f : Functions X) (c : Closures) : Set where
  constructor implements
  field
    changed : ∀ a → Calls (update c) (n ∷ B r a ∷ []) (B r (change f a))
    proof : ∀ a y → Calls (prove c) (n ∷ B r a ∷ C r a y ∷ []) (W r a y (witness f a y))
    seeded : ∀ a → Calls (initial c) (n ∷ B r a ∷ []) (C r a (seed f a))
    raised : ∀ a y w → Calls (raise c) (n ∷ B r a ∷ C r a y ∷ W r a y w ∷ [])
      (C r (change f a) (back f a y w))
    mixed : ∀ a l v → Calls (combine c) (n ∷ B r a ∷ C r a l ∷ C r a v ∷ [])
      (C r a (mix f a l v))
    base : ∀ a → Calls (finish c) (n ∷ B r a ∷ []) (C r (change f a) (last f a))
open Implements

entry = recursive 10
bank′ = closures (closed 3) (closed 4) (closed 5) (closed 6) (closed 7) (closed 8)

-- Here the list head becomes the next index, so it survives erasure.
cons : Value → Value → Value
cons x t = object "builtin.List.Item" (("value" , x) ∷ ("rest" , t) ∷ [])

spine : List ℤ → Value
spine [] = nil
spine (x ∷ xs) = cons (number x) (spine xs)

capture : Value → Value → Closures → Closures
capture n p c =
  let bind = λ i op → closure i (n ∷ p ∷ op ∷ [])
  in closures (closed 11) (bind 12 (prove c)) (bind 13 (initial c))
    (closed 14) (bind 15 (combine c)) (bind 16 (initial c))

-- The first child reinstantiates all six callbacks. Check the code of
-- those closures against the old laws at the captured argument.
derive : ∀ {X} (r : Layout X) n p {f c} → Implements r n f c → ∀ m →
  Implements (restrict r p) m (specialize f p) (capture n (B r p) c)
derive r n p ops m = implements
  (λ _ → result)
  (λ _ y → proof ops p y ▷ result)
  (λ _ → seeded ops p ▷ result)
  (λ _ _ _ → result)
  (λ _ l v → mixed ops p l v ▷ result)
  (λ _ → seeded ops p ▷ result)

-- Reduce the machine on variables first. The proof of a native
-- instruction never needs to normalize a recursive source computation.
private
  step : ∀ t x n p c b l v w u z →
    Calls (update c) (n ∷ p ∷ []) b →
    Calls entry (arguments t x b (capture n p c)) (some l) →
    Calls entry (arguments t n p c) (some v) →
    Calls (prove c) (n ∷ p ∷ l ∷ []) w →
    Calls (raise c) (n ∷ p ∷ l ∷ w ∷ []) u →
    Calls (combine c) (n ∷ b ∷ u ∷ v ∷ []) z →
    Calls entry (arguments (cons x t) n p c) (some z)
  step t x n p c b l v w u z change′ left right proof′ back′ mix′ =
    result ▷ result ▷ change′ ▷ left ▷
    result ▷ result ▷ right ▷ proof′ ▷ back′ ▷ change′ ▷ mix′ ▷ result

computes : ∀ {X} (r : Layout X) xs n p {f c} → Implements r n f c →
  Calls entry (arguments (spine xs) n (B r p) c) (some (C r (change f p) (visit xs p f)))
computes r [] n p ops = base ops p ▷ result
computes r (x ∷ xs) n p {f} {c} ops =
  let b = change f p
      l = visit xs b (specialize f p)
      v = visit xs p f
      w = witness f p l
      u = back f p l w
  in step (spine xs) (number x) n (B r p) c (B r b) (C r p l)
       (C r b v) (W r p l w) (C r b u) (C r b (mix f b u v))
       (changed ops p)
       (computes (restrict r p) xs (number x) b (derive r n p ops (number x)))
       (computes r xs n p ops)
       (proof ops p l) (raised ops p l w) (mixed ops b u v)

concrete : Layout Cell
concrete = layout (λ a → number (snd a))
  (λ a y → object "#root.Indexed"
    (("anchor" , number (snd a)) ∷ ("value" , number (snd y)) ∷ []))
  (λ a y w → gap (number (snd w)))

client : ∀ n → Implements concrete (number n) (project (operations n)) bank′
client n = implements (λ _ → result) (λ _ _ → result) (λ _ → result)
  (λ _ _ _ → result) (λ _ _ _ → result) (λ _ → result)
