{-# OPTIONS --safe --without-K #-}

module ManagedImage where

open import Foundation public
open import Evidence.Decision public using (Choice; hit; miss) renaming (then-match to _>>=_)
open import Agda.Builtin.Nat public using (_==_; _<_; _-_; div-helper; mod-helper)
open import Agda.Builtin.String public using (String; primStringEquality; primStringToList)
open import Agda.Builtin.Char using (primCharToNat)

infix  0 if_then_else_
infixr 6 _and_
infixl 7 _div_ _mod_

if_then_else_ : ∀ {A : Set} → Bool → A → A → A
if true then a else b = a
if false then a else b = b

_and_ : Bool → Bool → Bool
true and b = b
false and _ = false

_div_ _mod_ : ℕ → ℕ → ℕ
n div zero = 0
n div suc k = div-helper 0 k n k
n mod zero = n
n mod suc k = mod-helper 0 k n k

at : ∀ {A : Set} → List A → ℕ → Choice A
at [] _ = miss
at (x ∷ _) zero = hit x
at (_ ∷ xs) (suc n) = at xs n

-- The register banks and runtime locals use the same last-write-wins
-- table. Explicit entries avoid nested substitution through all earlier
-- frames during symbolic execution.
latest : ∀ {A : Set} → ℕ → List (ℕ × A) → Choice A
latest _ [] = miss
latest i ((j , v) ∷ rest) = if i == j then hit v else latest i rest

record Function : Set where
  constructor function
  field
    slots : ℕ
    words : List ℕ

record Pool : Set where
  constructor pool
  field
    strings : List String
    keys : List (List ℕ)

record Image : Set where
  constructor image
  field
    constants : Pool
    functions : List Function

open Function public
open Pool public
open Image public

-- Re-encode the supported postcard Data (Script::Function, Int view).
-- Offsets are determined by the lengths of the actual instruction blocks,
-- including alignment padding. No independent entry-point oracle.
private
  varint : ℕ → ℕ → List ℕ
  varint zero n = n ∷ []
  varint (suc k) n = if n < 128 then n ∷ []
    else (128 + n mod 128) ∷ varint k (n div 128)

  nat = varint 4

  vector : ∀ {A : Set} → (A → List ℕ) → List A → List ℕ
  vector f [] = []
  vector f (x ∷ xs) = f x ++ vector f xs

  counted : ∀ {A : Set} → (A → List ℕ) → List A → List ℕ
  counted f xs = nat (length xs) ++ vector f xs

  ascii : String → List ℕ
  ascii s = counted (λ c → primCharToNat c ∷ []) (primStringToList s)

  entries : ℕ → List Function → List ℕ
  entries _ [] = []
  entries n (f ∷ fs) =
    nat n ++ nat (slots f) ++ entries (n + 4 * length (words f)) fs

metadata : Image → List ℕ
metadata (image (pool ss ks) fs) =
  0 ∷ 1 ∷ counted ascii ss ++ counted (counted nat) ks ++
  0 ∷ 1 ∷ ascii "Int" ++ 0 ∷ 0 ∷ nat (length fs) ++ entries 0 fs

text : Image → List ℕ
text p = vector words (functions p)

record Matches (p : Image) (code data-bytes : List ℕ) : Set where
  constructor matches
  field
    exact-code : text p ≡ code
    exact-data : metadata p ≡ data-bytes

-- Read each group of four bytes in file order. The candidate blocks
-- above use the host's u32::from_le_bytes, not this computation.
le32 : ℕ → ℕ → ℕ → ℕ → ℕ
le32 a b c d = a + (b + (c + d * 256) * 256) * 256

private
  little : ℕ → ℕ → List ℕ
  little zero n = []
  little (suc k) n = n mod 256 ∷ little k (n div 256)

-- The remaining 32 header bytes are the digest checked by text::load.
record Mounted (p : Image) (capacity : ℕ) (prefix : List ℕ) : Set where
  constructor mounted
  private
    size = length (text p) * 4
    data-size = length (metadata p)
    magic = map primCharToNat (primStringToList "Spore.Program.v1")
  field
    header : magic ++ little 4 size ++ little 4 data-size ++ little 8 capacity ≡ prefix
    fits : (size + data-size + 64 < suc capacity) ≡ true
