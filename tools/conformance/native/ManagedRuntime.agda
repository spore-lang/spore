{-# OPTIONS --safe --without-K #-}

module ManagedRuntime where

open import ManagedImage
open import ManagedArm
import ManagedApi as A
open import Arithmetic.Integer public using (ℤ; pos; neg; _+ℤ_; invert)
open import Agda.Builtin.Char using (Char; primCharToNat)

-- The observable values of the pure fragment. A record retains its tag
-- and ordered fields. Its display label cannot be inspected here.
data Value : Set where
  unit level : Value
  number : ℤ → Value
  boolean : Bool → Value
  closure : ℕ → List Value → Value
  object : String → List (String × Value) → Value

-- A body executes up to a runtime call. Only the inductive relation below
-- can supply its result and resume the actual continuation.
data Demand : Set where
  invoke-value : Value → List Value → Demand
  global : ℕ → Demand

data Work : Set where
  stuck : Work
  done : Value → Work
  ask : Demand → (Value → Work) → Work

private
  record Frame : Set where
    constructor frame
    field
      size : ℕ
      bindings : List (ℕ × Value)
      inputs : List Value
  open Frame

  local : Frame → ℕ → Choice Value
  local f i = latest i (bindings f)

  write : Frame → ℕ → Value → Choice Frame
  write (frame n vars xs) d v =
    if d < n then hit (frame n ((d , v) ∷ vars) xs) else miss

  push : Frame → Value → Frame
  push (frame n vars xs) v = frame n vars (xs ++ v ∷ [])

  clear : Frame → Frame
  clear (frame n vars _) = frame n vars []

  data Response : Set where
    advance : Bool → Frame → Response
    call : Demand → ℕ → Frame → Response
    finish : Work → Response

  digits : ℕ → List Char → Choice ℕ
  digits n [] = hit n
  digits n (c ∷ cs) =
    let x = primCharToNat c in
    if (47 < x) and (x < 58) then digits (n * 10 + (x - 48)) cs else miss

  decimal : List Char → Choice Value
  decimal [] = miss
  decimal ('-' ∷ []) = miss
  decimal ('-' ∷ cs) = digits 0 cs >>= λ n → hit (number (invert (pos n)))
  decimal cs = digits 0 cs >>= λ n → hit (number (pos n))

  lookup : String → List (String × Value) → Choice Value
  lookup _ [] = miss
  lookup k ((i , v) ∷ ps) = if primStringEquality k i then hit v else lookup k ps

  member : Frame → ℕ → ℕ → String → Choice Response
  member f d i k = do
    object _ ps ← local f i
      where _ → miss
    let store = λ v → write f d v >>= λ g → hit (advance true g)
    maybe-field (lookup k ps) store
    where
    maybe-field : Choice Value → (Value → Choice Response) → Choice Response
    maybe-field miss _ = hit (advance false f)
    maybe-field (hit v) store = store v

  as-int : Value → Choice ℤ
  as-int (number n) = hit n
  as-int _ = miss

  module Service (literals : Pool) (env args : List Value) where
    name = at (strings literals)
    key = at (keys literals)

    fields : Frame → List ℕ → List ℕ → Choice (List (String × Value))
    fields f [] [] = hit []
    fields f (k ∷ ks) (i ∷ is) = do
      s ← name k
      v ← local f i
      rest ← fields f ks is
      hit ((s , v) ∷ rest)
    fields _ _ _ = miss

    construct : Frame → ℕ → ℕ → Choice Value
    construct f k is = do
      t ∷ l ∷ ks ← key k
        where _ → miss
      tag ← name t
      _ ← name l
      ids ← key is
      ps ← fields f ks ids
      hit (object tag ps)

    tagged : String → List ℕ → Choice Bool
    tagged t [] = hit false
    tagged t (i ∷ is) = do
      tag ← name i
      if primStringEquality t tag then hit true else tagged t is

    module _ (f : Frame) where
      save : ℕ → Value → Choice Response
      save d v = write f d v >>= λ g → hit (advance true g)

      arithmetic : (ℤ → ℤ → ℤ) → ℕ → ℕ → ℕ → Choice Response
      arithmetic op d x y = do
        a ← local f x >>= as-int
        b ← local f y >>= as-int
        save d (number (op a b))

      -- Api discriminants are emitted by the same Rust crate that links
      -- SERVICES. Unknown services and unsuccessful operations fail closed.
      apply : Request → Choice Response
      apply (request A.Unit d _ _) = save d unit
      apply (request A.Bool d b _) = save d (boolean (0 < b))
      apply (request A.Int d k _) = do
        s ← name k
        v ← decimal (primStringToList s)
        save d v
      apply (request A.Level d k is) = do
        [] ← hit (inputs f)
          where _ → miss
        [] ← key is
          where _ → miss
        s ← name k
        if primStringEquality s "0" then save d level else miss
      apply (request A.Parameter d _ i) = at args i >>= save d
      apply (request A.Arg d i _) = at args i >>= save d
      apply (request A.Capture d i _) = at env i >>= save d
      apply (request A.Copy d i _) = local f i >>= save d
      apply (request A.Push i _ _) = do
        v ← local f i
        hit (advance true (push f v))
      apply (request A.Closure d i _) = do
        g ← write (clear f) d (closure i (inputs f))
        hit (advance true g)
      -- A cache hit in Rust does not consume pending arguments.
      -- Admit the closed form only when this list is empty.
      apply (request A.Global d i 0) = hit (call (invoke-value (closure i []) (inputs f)) d f)
      apply (request A.Global d i 1) = do
        [] ← hit (inputs f)
          where _ → miss
        hit (call (global i) d f)
      apply (request A.Call d i _) = local f i >>= λ v → hit (call (invoke-value v (inputs f)) d f)
      apply (request A.Tail i _ _) = do
        v ← local f i
        hit (finish (ask (invoke-value v (inputs f)) done))
      apply (request A.Return i _ _) = local f i >>= λ v → hit (finish (done v))
      apply (request A.Record d k is) = construct f k is >>= save d
      apply (request A.Field d i k) = name k >>= member f d i
      apply (request A.Tag i k _) = do
        object t _ ← local f i
          where _ → miss
        ks ← key k
        b ← tagged t ks
        hit (advance b f)
      apply (request A.IsBool i b _) = do
        boolean v ← local f i
          where _ → miss
        hit (advance (if v then 0 < b else b == 0) f)
      apply (request A.IntAdd d x y) = arithmetic _+ℤ_ d x y
      apply (request A.IntSubtract d x y) = arithmetic (λ a b → a +ℤ invert b) d x y
      apply _ = miss

    epilogue : Flow → Work → Work
    epilogue exit w = w
    epilogue _ _ = stuck

    execute : Flow → Choice Frame → Work
    execute (send op k) (hit f) with apply f op
    ... | miss = stuck
    ... | hit (advance b g) = execute (k b) (hit g)
    ... | hit (call q d g) = ask q λ x → execute (k true) (write (clear g) d x)
    ... | hit (finish w) = epilogue (k true) w
    execute _ _ = stuck

module Machine (p : Image) where
  body : Value → List Value → Work
  body (closure i env) args with at (functions p) i
  ... | hit f = Service.execute (constants p) env args (decode f)
      (hit (frame (slots f) [] []))
  ... | miss = stuck
  body _ _ = stuck

  start = ask (invoke-value (closure 0 []) []) (λ main → ask (invoke-value main []) done)

  resolve : Demand → Work
  resolve (invoke-value f xs) = body f xs
  resolve (global i) = body (closure i []) []

  -- p ▷ k executes a requested body and feeds its result to the
  -- continuation. Nest the left operand for a non-leaf callee.
  infixr 4 _▷_
  data Runs : Work → Value → Set where
    result : ∀ {v} → Runs (done v) v
    _▷_ : ∀ {q k x y} → Runs (resolve q) x → Runs (k x) y → Runs (ask q k) y

  Calls : Value → List Value → Value → Set
  Calls f args v = Runs (body f args) v

  deterministic : ∀ {w x y} → Runs w x → Runs w y → x ≡ y
  deterministic result result = refl
  deterministic (p₁ ▷ p₂) (q₁ ▷ q₂) with deterministic p₁ q₁
  ... | refl = deterministic p₂ q₂
