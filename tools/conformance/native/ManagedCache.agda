{-# OPTIONS --safe --without-K #-}

-- Program.start clears the closed-function cache. A later Global can
-- reuse its result, including across a nested call to a sibling.
open import ManagedImage
open import ManagedRuntime

module ManagedCache (p : Image) where

open import Evidence.Decision using (nat?; hit-injective)
open Machine p

Cache = ℕ → Choice Value

empty : Cache
empty _ = miss

store : Cache → ℕ → Value → Cache
store c i v j with nat? i j
... | yes _ = hit v
... | no _ = c j

data Cached : Cache → Work → Cache → Value → Set where
  return : ∀ {c v} → Cached c (done v) c v
  call : ∀ {a b c f xs k x y} → Cached a (body f xs) b x → Cached b (k x) c y →
    Cached a (ask (invoke-value f xs) k) c y
  reuse : ∀ {a c i k x y} → a i ≡ hit x → Cached a (k x) c y →
    Cached a (ask (global i) k) c y
  fill : ∀ {a b c i k x y} → a i ≡ miss → Cached a (resolve (global i)) b x →
    Cached (store b i x) (k x) c y → Cached a (ask (global i) k) c y

private
  Safe : Cache → Set
  Safe c = ∀ i {x} → c i ≡ hit x → Runs (resolve (global i)) x

  fresh : Safe empty
  fresh _ ()

  extend : ∀ {c} i {x} → Safe c → Runs (resolve (global i)) x → Safe (store c i x)
  extend i h proof j eq with nat? i j
  ... | no _ = h j eq
  ... | yes refl = subst (Runs (resolve (global i))) (hit-injective eq) proof

  simulate : ∀ {a w y} → Safe a → Runs w y → Σ Cache λ c → Safe c × Cached a w c y
  simulate {a} h result = a , h , return
  simulate h (_▷_ {invoke-value f xs} left right) =
    let _ , h′ , l = simulate h left
        c , h″ , r = simulate h′ right
    in c , h″ , call l r
  simulate {a} h (_▷_ {global i} left right) with a i in eq
  ... | hit x =
    let c , h′ , r = simulate h right
        same = deterministic (h i eq) left
    in c , h′ , reuse (trans eq (cong hit same)) r
  ... | miss =
    let _ , h′ , l = simulate h left
        c , h″ , r = simulate (extend i h′ left) right
    in c , h″ , fill eq l r

  erase : ∀ {a w b y} → Safe a → Cached a w b y → Safe b × Runs w y
  erase h return = h , result
  erase h (call l r) =
    let h′ , x = erase h l
        h″ , y = erase h′ r
    in h″ , x ▷ y
  erase h (reuse {i = i} eq r) =
    let h′ , y = erase h r in h′ , h i eq ▷ y
  erase h (fill {i = i} _ l r) =
    let h′ , x = erase h l
        h″ , y = erase (extend i h′ x) r
    in h″ , x ▷ y

Executes : Value → Set
Executes v = Σ Cache λ c → Cached empty start c v

realize : ∀ {v} → Runs start v → Executes v
realize e = let c , _ , h = simulate fresh e in c , h

unique : ∀ {x y} → Executes x → Executes y → x ≡ y
unique (_ , x) (_ , y) = deterministic (snd (erase fresh x)) (snd (erase fresh y))
