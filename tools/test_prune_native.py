import unittest

from prune_native import erase, functions, mask_rust, plan, table_entries


class PruneNativeTests(unittest.TestCase):
    def test_comments_literals_and_lifetimes(self):
        source = """/* { /* } */ } */ fn foo<'a>() {
    let a = r###"} // {"###;
    let b = "{\\\"}";
    let c = '}';
}"""
        self.assertEqual(len(mask_rust(source)), len(source))
        self.assertEqual([fn.name for fn in functions(source)], ["foo"])

    def test_direct_caller_keeps_transitive_helpers(self):
        source = """
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x10, kept, "Kept"), (0x20, deleted, "Deleted"),
];
pub fn kept() { helper(); }
fn helper() {}
/// Old body.
pub fn deleted() {}
#[cfg(test)]
mod tests {
    #[test]
    fn old_deleted() { check(deleted); }
    #[test]
    fn old_kept() { check(kept); }
}
"""
        result, replaced, removed, retained = plan({0x10, 0x20}, {"unit": source}, "kept();")
        self.assertEqual(replaced, {("unit", "kept"), ("unit", "deleted")})
        self.assertEqual(removed, {("unit", "deleted")})
        self.assertEqual(retained, {("unit", "kept")})
        self.assertIn("fn helper", result["unit"])
        self.assertIn("fn old_kept", result["unit"])
        self.assertNotIn("fn deleted", result["unit"])
        self.assertNotIn("Old body", result["unit"])
        self.assertNotIn("old_deleted", result["unit"])
        self.assertEqual(table_entries(result["unit"], "OVERRIDES"), [])

    def test_remaining_override_and_callback_are_roots(self):
        source = """
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x20, active, "Active")];
const CALLBACK: GuestFn = callback;
pub fn active() { helper(); }
fn helper() {}
fn callback() {}
fn dead() {}
"""
        result, _, removed, _ = plan(set(), {"unit": source}, "")
        self.assertEqual(removed, {("unit", "dead")})
        self.assertIn("fn callback", result["unit"])

    def test_table_parser_does_not_include_fake_targets(self):
        source = """
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x10, native, "Native")];
const FAKES: &[(u32, GuestFn, &str)] = &[(0x20, fake, "Fake")];
"""
        self.assertEqual([row[0] for row in table_entries(source, "TYPED")], [0x10])

    def test_nested_helpers_are_removed_with_their_owner(self):
        source = "fn outer() {\n    fn inner() {}\n}\nfn next() {}"
        self.assertEqual([fn.name for fn in functions(source)], ["outer", "next"])
        self.assertEqual(erase("abcdef", [(1, 4), (2, 3), (3, 5)]), "af")


if __name__ == "__main__":
    unittest.main()
