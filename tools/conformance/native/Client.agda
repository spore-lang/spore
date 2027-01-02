{-# OPTIONS --safe --without-K #-}

-- The closed caller grammar. Its integer and list parameters are shared
-- by the printed program, the source proof and the native entry theorem.
module Client where

open import ManagedImage
open import ManagedRuntime using (ℤ; pos; neg)
open import ManagedFold using (Form; direct; guarded)
open import Agda.Builtin.String using (primShowNat)
open import Callback public using (_<>_)
import Callback as CB

show : ℤ → String
show (pos n) = primShowNat n
show (neg n) = "-" <> primShowNat (suc n)

module Example where
  xs = pos 8 ∷ pos 13 ∷ []
  n = pos 5
  a = pos 2

private
  gap-declaration : String
  gap-declaration =
    "\ntype Gap[b: Int, y: Int] {\n" <>
    "    pub field value: Int;\n" <>
    "    pub erased field ok: value ~= (b - y);\n}\n\n"

  elements : List ℤ → String
  elements [] = ""
  elements (x ∷ []) = show x
  elements (x ∷ xs) = show x <> ", " <> elements xs

  begin guard end : Form → String
  begin direct = ""
  begin (guarded _) = "match "
  guard direct = ""
  guard (guarded true) = "true, "
  guard (guarded false) = "false, "
  end direct = ""
  end (guarded _) =
    " {\n        Option[Int].None {} => 0,\n        Option[Int].Some { value: let x } => x,\n    }"

render : Form → List ℤ → ℤ → ℤ → String
render h xs n a =
  let f = CB.Print.siblings "i"
      difference = f 1 ("b" ∷ "y" ∷ [])
  in gap-declaration <>
  "fn main() -> Int {\n    " <> begin h <>
  "fold[i => Int, i => Int, (i, b, y) => Gap[b, y]](\n" <>
  "        [" <> elements xs <> "], " <> guard h <> show n <> ", " <> show a <> ",\n" <>
  "        (i, a, x) => " <> f 0 ("a" ∷ "x" ∷ []) <> ",\n" <>
  "        (i, b, y) => Gap[b, y] { value: " <> difference <> ", ok: refl(" <> difference <> ") },\n" <>
  "        (i, b, y, d) => " <> f 2 ("b" ∷ "y" ∷ "d.value" ∷ []) <> ",\n" <>
  "        (i, a) => " <> f 3 ("a" ∷ []) <> ",\n" <>
  "        (i, a) => " <> f 4 ("a" ∷ []) <> ",\n" <>
  "    )" <> end h <> "\n}\n"

readout : Choice ℤ → ℤ
readout miss = pos 0
readout (hit x) = x

-- The indexed client returns the payload but the typing proof retains
-- the anchor and the erased equality behind it.
render-indexed : List ℤ → ℤ → ℤ → String
render-indexed xs n a =
  let f = CB.Print.indexed "i"
      changed = f 0 ("a" ∷ [])
      difference = f 1 ("a" ∷ "y.value" ∷ [])
      index = CB.Print.indexed (show n) 0 (show a ∷ [])
      make = λ i v → "Indexed[" <> i <> "] { anchor: " <> i <> ", same: refl(" <> i <> "), value: " <> v <> " }"
  in "\ntype Indexed[a: Int] {\n" <>
  "    pub field anchor: Int;\n" <>
  "    pub erased field same: anchor ~= a;\n" <>
  "    pub field value: Int;\n}\n" <>
  gap-declaration <>
  "fn main() -> Int {\n" <>
  "    match visit[i => Int, (i, a) => Indexed[a], (i, a, y) => Gap[a, y.value]](\n" <>
  "        [" <> elements xs <> "], " <> show n <> ", " <> show a <> ",\n" <>
  "        (i, a) => " <> changed <> ",\n" <>
  "        (i, a, y) => Gap[a, y.value] { value: " <> difference <> ", ok: refl(" <> difference <> ") },\n" <>
  "        (i, a) => " <> make "a" (f 2 ("a" ∷ [])) <> ",\n" <>
  "        (i, a, y, w) => " <> make changed (f 3 ("a" ∷ "y.value" ∷ "w.value" ∷ [])) <> ",\n" <>
  "        (i, a, l, r) => " <> make "a" (f 4 ("a" ∷ "l.value" ∷ "r.value" ∷ [])) <> ",\n" <>
  "        (i, a) => " <> make changed (f 5 ("a" ∷ [])) <> ",\n" <>
  "    ) {\n" <>
  "        Option[Indexed[" <> index <> "]].Some { value: let x } => x.value,\n" <>
  "        Option[Indexed[" <> index <> "]].None {} => 0,\n" <>
  "    }\n}\n"
