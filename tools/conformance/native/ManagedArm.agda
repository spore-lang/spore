{-# OPTIONS --safe --without-K #-}

module ManagedArm where

open import ManagedImage
open import ManagedApi using (service-count)

-- Symbolic execution of the AArch64 subset emitted by managed/emit.rs.
-- Registers carry provenance. No loads from an unproven table pointer, no
-- invented values across BLR and no arbitrary memory or indirect control.
record Request : Set where
  constructor request
  field
    api x y z : ℕ

data Flow : Set where
  fault exit : Flow
  send : Request → (Bool → Flow) → Flow

private
  data Word : Set where
    unknown frame table : Word
    saved pointer literal : ℕ → Word
    status : Bool → Word

  Bank = List (ℕ × Word)

  Stack = List (Word × Word)

  -- The FP/LR pair is handled by the exact prologue and epilogue.
  -- x18 is reserved on Apple platforms. The body can address neither
  -- it nor FP/LR. Keep volatile registers out of the preserved bank.
  record Registers : Set where
    constructor banks
    field scratch kept : Bank

  callee : ℕ → Bool
  callee n = (18 < n) and (n < 29)

  ordinary : ℕ → Bool
  ordinary n = if n < 18 then true else callee n

  initial : Registers
  initial = banks ((0 , frame) ∷ (1 , table) ∷ []) []

  resume : Registers → Bool → Registers
  resume (banks _ k) b = banks ((0 , status b) ∷ []) k

  read : Registers → ℕ → Word
  read (banks s k) n with latest n (if n < 18 then s else k)
  ... | hit v = v
  ... | miss = if n < 18 then unknown else saved n

  preserved : Registers → ℕ → Bool
  preserved r zero = true
  preserved r (suc n) with read r (19 + n)
  ... | saved j = (j == (19 + n)) and preserved r n
  ... | _ = false

  put : Registers → ℕ → Word → Registers
  put (banks s k) d v =
    if d < 18 then banks ((d , v) ∷ s) k else banks s ((d , v) ∷ k)

  record CPU : Set where
    constructor cpu
    field
      regs : Registers
      stack : Stack
      nonnegative : Bool

  data Action : Set where
    next : CPU → Action
    jump : ℕ → Action
    dispatch : Request → Action
    stop invalid : Action

  write : CPU → ℕ → Word → Action
  write (cpu r s c) d v =
    if ordinary d then next (cpu (put r d v) s c) else invalid

  load : CPU → ℕ → ℕ → Word → Action
  load m d i table = if i < service-count then write m d (pointer i) else invalid
  load _ _ _ _ = invalid

  invoke : Word → Word → Word → Word → Word → Action
  invoke (pointer i) frame (literal x) (literal y) (literal z) = dispatch (request i x y z)
  invoke _ _ _ _ _ = invalid

  push : CPU → ℕ → ℕ → Action
  push (cpu r s c) d e =
    if callee d and callee e then next (cpu r ((read r d , read r e) ∷ s) c)
    else invalid

  pop : CPU → ℕ → ℕ → Action
  pop (cpu r ((x , y) ∷ s) c) d e =
    if d == e then invalid else
    if callee d and callee e then next (cpu (put (put r d x) e y) s c)
    else invalid
  pop _ _ _ = invalid

  pop-one : CPU → ℕ → Action
  pop-one (cpu r ((x , _) ∷ s) c) d =
    if callee d then next (cpu (put r d x) s c) else invalid
  pop-one _ _ = invalid

  compare-zero : CPU → Word → Action
  compare-zero (cpu r s _) (status _) = next (cpu r s true)
  compare-zero _ _ = invalid

  branch : CPU → Word → Bool → ℕ → Action
  branch m (status true) nz n = if nz then jump n else next m
  branch m (status false) nz n = if nz then next m else jump n
  branch _ _ _ _ = invalid

  ret : CPU → Action
  ret (cpu r [] _) = if preserved r 10 then stop else invalid
  ret _ = invalid

  -- Exact fixed bits, scaled unsigned LDR offset and word-relative PC
  -- displacements. Restrict to forward control flow within this function.
  step : ℕ → CPU → Action
  step w m@(cpu regs s c) =
    let r = read regs
        d = w mod 32
        a = (w div 32) mod 32
        b = (w div 1024) mod 32
        h = (w div 65536) mod 32
        imm = (w div 32) mod 65536
        index = (w div 1024) mod 4096
        delta = (w div 32) mod 262144
        far = w mod 33554432
    in
    if w == 0xa8c17bfd then ret m else
    if w == 0x7100001f then compare-zero m (r 0) else
    if w == delta * 32 + 0x5400000b then (if c then next m else invalid) else
    if w == delta * 32 + 0x34000000 then branch m (r 0) false delta else
    if w == delta * 32 + 0x35000000 then branch m (r 0) true delta else
    if w == far + 0x14000000 then jump far else
    if (w == a * 32 + 0xd63f0000) and ordinary a then invoke (r a) (r 0) (r 1) (r 2) (r 3) else
    if w == imm * 32 + d + 0x52800000 then write m d (literal imm) else
    if (w == h * 65536 + d + 0xaa0003e0) and ordinary h then write m d (r h) else
    if (w == index * 1024 + a * 32 + d + 0xf9400000) and ordinary a then load m d index (r a) else
    if w == b * 1024 + d + 0xa9bf03e0 then push m d b else
    if w == b * 1024 + d + 0xa8c103e0 then pop m d b else
    if (w == d + 0xf81f0fe0) and callee d then next (cpu regs ((r d , unknown) ∷ s) c) else
    if w == d + 0xf84107e0 then pop-one m d else invalid

  skip : ℕ → List ℕ → List ℕ
  skip zero ws = ws
  skip (suc n) (_ ∷ ws) = skip n ws
  skip _ [] = []

  finish : List ℕ → Flow
  finish (w ∷ _) = if w == 0xd65f03c0 then exit else fault
  finish [] = fault

  run : ℕ → List ℕ → CPU → Flow
  run zero _ _ = fault
  run _ [] _ = fault
  run (suc k) (w ∷ ws) m with step w m
  ... | invalid = fault
  ... | stop = finish ws
  ... | next m′ = run k ws m′
  ... | jump zero = fault
  ... | jump (suc n) = run k (skip n ws) m
  ... | dispatch q = send q λ b → run k ws (cpu (resume (CPU.regs m) b) (CPU.stack m) false)

decode : Function → Flow
decode f with words f
... | stp ∷ mov ∷ ws =
  if (stp == 0xa9bf7bfd) and (mov == 0x910003fd)
  then run (length ws) ws (cpu initial [] false) else fault
... | _ = fault

-- Small decoder controls, independent of compiler register allocation.
private
  wrapped : List ℕ → Flow
  wrapped ws = decode (function 0 (0xa9bf7bfd ∷ 0x910003fd ∷ ws ++ 0xa8c17bfd ∷ 0xd65f03c0 ∷ []))

  -- BLR through table[0], then CBNZ W0, +8 over an invalid instruction.
  after : Flow → Bool → Flow
  after (send (request 0 0 0 0) k) = k
  after _ = λ _ → fault

  branch-test = after (wrapped
    (0xf940002c ∷ 0x52800001 ∷ 0x52800002 ∷ 0x52800003 ∷ 0xd63f0180 ∷ 0x35000040 ∷ 0 ∷ []))

  taken : branch-test true ≡ exit
  taken = refl

  fall-through : branch-test false ≡ fault
  fall-through = refl

  clobber : wrapped (0x52800013 ∷ []) ≡ fault
  clobber = refl

  outside-table : load (cpu initial [] false) 12 service-count table ≡ invalid
  outside-table = refl

  unbalanced : wrapped (0xa9bf53f3 ∷ []) ≡ fault
  unbalanced = refl
