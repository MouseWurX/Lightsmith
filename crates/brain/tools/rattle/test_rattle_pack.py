"""Checks rattle_pack.py on small made-up files: python3 -I test_rattle_pack.py"""

import os
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rattle_pack as r  # noqa: E402

LONG = "    let x = step(x);\n" * 60


class Cuts(unittest.TestCase):
    def parts(self, text, kind):
        long = []
        out = r.cut_code(text, kind, long.append)
        self.assertEqual("".join(t for _, t in out), text)
        return out, long

    def test_a_function_is_never_cut_even_at_a_blank_line_or_a_brace_in_text(self):
        f = 'fn a() {\n    let s = "}";\n    let c = \'{\';\n\n' + LONG + "}\n"
        out, _ = self.parts(f"{f}\n{f.replace('fn a', 'fn b')}\n{f.replace('fn a', 'fn c')}", "code")
        self.assertEqual([t.count("fn ") for _, t in out], [1, 1, 1])

    def test_a_contract_stays_with_its_function(self):
        f = "#[total]\npub fn a(x: u8) -> u8\n    ensures { result ≡ x' }\n{\n" + LONG + LONG + "    x\n}\n"
        out, _ = self.parts(f + "\n" + f, "code")
        self.assertTrue(all("#[total]" in t and "ensures" in t for _, t in out))

    def test_a_long_impl_is_cut_between_methods_under_its_own_first_line(self):
        m = "    pub fn m() {\n" + LONG + "    }\n"
        out, long = self.parts("impl<T> Vec<T> {\n" + "\n".join([m] * 12) + "}\n", "code")
        self.assertGreater(len(out), 3)
        self.assertTrue(all(h == "impl<T> Vec<T> {\n" for h, _ in out[1:]))
        self.assertEqual(long, [])

    def test_a_proof_keeps_its_signature_and_all_its_clauses(self):
        p = "name : (n : ℕ) → n ≡ n\nunfolding f\nname zero = refl\n\nname (suc n) = refl\n" + "  -- a step\n" * 150
        out, _ = self.parts(p + "\n" + p.replace("name", "other"), "antt")
        self.assertEqual(len(out), 2)
        self.assertIn("name (suc n)", out[0][1])

    def test_a_proof_too_long_for_a_piece_is_kept_whole_and_told(self):
        out, long = self.parts("big : A\nbig = step\n" + "  step\n" * 3000, "antt")
        self.assertEqual((len(out), len(long)), (1, 1))

    def test_a_page_keeps_code_and_tables_whole(self):
        code = "```rattle\nfn a() {}\n\n# not a heading\n" + LONG + LONG + LONG + "```\n"
        table = "| a | b |\n|---|---|\n" + "| 1 | 2 |\n" * 300
        page = f"# Page\n\nSome words:\n\n{code}\n## Next\n\n{table}\nEnd.\n"
        out = r.cut_page(page, lambda n: None)
        self.assertEqual("".join(t for _, _, t in out), page)
        self.assertTrue(any(code in t for _, _, t in out))
        self.assertTrue(any(table in t for _, _, t in out))

    def test_what_the_readme_says_of_a_program(self):
        got = r.rows_about("| `counter`, `dekker` | Starting threads | 200, 0 | Dekker's lock |\n")
        self.assertEqual(got["dekker"], "What it shows: Starting threads. Exits with: 200, 0. Must not prove: Dekker's lock")


if __name__ == "__main__":
    unittest.main()
