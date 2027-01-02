{-# OPTIONS --safe --without-K --two-level #-}

module Delivery where

open import ManagedImage
open import ManagedRuntime
open import Client
open import Inference.Program.BranchSoundness using (Answer)
open import SourceFolds using (module Input)
import CheckedApplication as Checker
open import ObservedImage using (program; exact; source; interpreted; stdout; code; data-bytes;
  capacity; prefix; loaded)
open Machine program
import ManagedCache program as Cache

-- A proof about this source snapshot and this artifact. The two strings
-- come from different executions and neither supplies a machine result.
record Certified {X : Set} (caller : String) (P : X → Set) (output : Choice X → ℤ)
    (answer : Choice X) : Set where
  constructor certified
  field
    read-declaration : Checker.prefix ≡ Input.text
    checked-file : Checker.source ≡ source
    declaration : source ≡ Input.text <> caller
    header : Mounted program capacity prefix
    artifact : Matches program code data-bytes
    typing : Answer Input.File.mode P answer
    executes : Cache.Executes (number (output answer))
    interpreter : interpreted ≡ show (output answer)
    printed : stdout ≡ show (output answer) <> "\n"

  unique : ∀ {v} → Cache.Executes v → v ≡ number (output answer)
  unique e = Cache.unique e executes

seal : ∀ {X : Set} caller (P : X → Set) (output : Choice X → ℤ) {answer} y →
  Answer Input.File.mode P answer → answer ≡ y →
  source ≡ Input.text <> caller →
  Runs start (number (output y)) →
  interpreted ≡ show (output y) → stdout ≡ show (output y) <> "\n" →
  Certified caller P output answer
seal _ _ _ _ typed refl full proof i o =
  certified refl refl full loaded exact typed (Cache.realize proof) i o
