{-# OPTIONS --safe --without-K #-}

module ManagedFold where

open import ManagedImage
open import ManagedRuntime
open import Fold

nil : Value
nil = object "builtin.List.Empty" []

cons : Value → Value
cons t = object "builtin.List.Item" (("rest" , t) ∷ [])

-- No branch inspects the list head. This is exactly the field layout
-- after demand analysis, including the absence of the erased equality.
spine : List ℤ → Value
spine [] = nil
spine (_ ∷ xs) = cons (spine xs)

gap : Value → Value
gap v = object "#root.Gap" (("value" , v) ∷ [])

some : Value → Value
some x = object "builtin.Option.Some" (("value" , x) ∷ [])

none = object "builtin.Option.None" []

closed : ℕ → Value
closed i = closure i []

recursive : ℕ → Value
recursive i = closure i (unit ∷ unit ∷ unit ∷ level ∷ level ∷ level ∷ [])

callbacks : ℕ → Bank Value
callbacks j = bank (closed j) (closed (j + 1)) (closed (j + 2)) (closed (j + 3)) (closed (j + 4))

data Form : Set where
  direct : Form
  guarded : Bool → Form

arguments : Form → Value → Value → Value → Bank Value → List Value
arguments h t n p (bank a b c d e) =
  t ∷ flags h ++ n ∷ p ∷ a ∷ b ∷ c ∷ d ∷ e ∷ []
  where
  flags : Form → List Value
  flags direct = []
  flags (guarded b) = boolean b ∷ []

wrap : Form → Value → Value
wrap direct x = x
wrap (guarded true) x = some x
wrap (guarded false) _ = none

-- Universal calling convention, independent of a particular choice of
-- family, concrete integer input, or caller-provided callback bodies.
record Representation (X : Set) : Set where
  constructor represent
  field
    B C : X → Value
    D : X → X → X → Value

ints : Representation ℤ
ints = represent number number (λ b y v → gap (number v))

module Check (p : Image) where
  open Machine p

  record Implements {X : Set} (r : Representation X) (n : Value)
      (f : Bank (List X → X)) (c : Bank Value) : Set where
    constructor implements
    open Representation r
    field
      take-ok : ∀ b y → Calls (take c) (n ∷ B b ∷ C y ∷ []) (B (take f (b ∷ y ∷ [])))
      prove-ok : ∀ b y → Calls (prove c) (n ∷ B b ∷ C y ∷ []) (D b y (prove f (b ∷ y ∷ [])))
      join-ok : ∀ b y d → Calls (join c) (n ∷ B b ∷ C y ∷ D b y d ∷ []) (C (join f (b ∷ y ∷ d ∷ [])))
      alt-ok : ∀ b → Calls (alt c) (n ∷ B b ∷ []) (C (alt f (b ∷ [])))
      k-ok : ∀ b → Calls (k c) (n ∷ B b ∷ []) (C (k f (b ∷ [])))

  -- These two obligations must reduce against machine words. In the
  -- inductive case the supplied child derivations are the only calls
  -- whose return values can be used to resume the parent.
  record Lowered (h : Form) (entry : Value) : Set where
    constructor lowered
    fn = λ t n a c → Calls entry (arguments h t n a c)
    field
      empty : ∀ n a c x → Calls (k c) (n ∷ a ∷ []) x → fn nil n a c (wrap h x)
      step : ∀ t n a c x y b d z →
        fn t n a c (wrap h x) → fn t n a (swap c) (wrap h y) →
        Calls (take c) (n ∷ a ∷ x ∷ []) b →
        Calls (prove c) (n ∷ b ∷ y ∷ []) d →
        Calls (join c) (n ∷ b ∷ y ∷ d ∷ []) z →
        fn (cons t) n a c (wrap h z)

  module All {X : Set} {h entry} (proof : Lowered h entry) (r : Representation X) (n : Value) where
    open Lowered proof
    open Representation r
    open Implements

    computes : ∀ xs a {f c} → Implements r n f c →
      fn (spine xs) n (B a) c (wrap h (C (fold xs a f)))
    computes [] a {f} {c} ops = empty n (B a) c _ (k-ok ops a)
    computes (x ∷ xs) a {f} {c} ops =
      let l = fold xs a f
          y = fold xs a (swap f)
          b = take f (a ∷ l ∷ [])
          d = prove f (b ∷ y ∷ [])
          other : Implements r n (swap f) (swap c)
          other = implements (take-ok ops) (prove-ok ops) (join-ok ops) (k-ok ops) (alt-ok ops)
      in step (spine xs) n (B a) c (C l) (C y) (B b) (D b y d) _
           (computes xs a ops) (computes xs a other)
           (take-ok ops a l) (prove-ok ops b y) (join-ok ops b y d)

  record ShortCircuit (entry : Value) : Set where
    constructor shortcut
    absent = λ t n a c → Calls entry (arguments (guarded false) t n a c) none
    field
      skip-empty : ∀ n a c → absent nil n a c
      skip-rest : ∀ t n a c → absent t n a c → absent (cons t) n a c

    skips : ∀ xs n a c → absent (spine xs) n a c
    skips [] = skip-empty
    skips (_ ∷ xs) n a c = skip-rest (spine xs) n a c (skips xs n a c)
