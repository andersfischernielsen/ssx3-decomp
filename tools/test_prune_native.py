import unittest

from prune_native import erase, functions, mask_rust, plan, prune_test_references, table_entries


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

    def test_const_helpers_follow_production_reachability(self):
        source = """
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x10, old, "Old")];
pub fn old() { old_layout(); }
pub(crate) const fn old_layout() -> u32 { 4 }
pub const fn kept_layout() -> u32 { 8 }
"""
        result, _, removed, _ = plan({0x10}, {"unit": source}, "kept_layout();")
        self.assertEqual(removed, {("unit", "old"), ("unit", "old_layout")})
        self.assertNotIn("fn old_layout", result["unit"])
        self.assertIn("fn kept_layout", result["unit"])

    def test_retained_test_keeps_its_fixture_helper(self):
        source = """
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x10, kept, "Kept")];
pub fn kept() {}
#[cfg(test)]
fn fixture() {}
#[cfg(test)]
mod tests {
    #[test]
    fn retained_boundary() { fixture(); check(kept); }
}
"""
        result, _, removed, retained = plan({0x10}, {"unit": source}, "kept();")
        self.assertEqual(removed, set())
        self.assertEqual(retained, {("unit", "kept")})
        self.assertIn("fn fixture", result["unit"])
        self.assertIn("fn retained_boundary", result["unit"])

    def test_macro_generated_old_tests_and_imports_are_removed(self):
        source = """
#[cfg(test)]
mod tests {
    use crate::old::deleted;
    macro_rules! driven { ($test:ident, $old:ident) => { fn $test() { $old(); } }; }
    driven!(deleted_driven, deleted);
    driven!(kept_driven, kept);
    #[test]
    fn deleted_events() { check(deleted_driven); }
    #[test]
    fn kept_events() { check(kept_driven); }
}
"""
        result = prune_test_references(source, {"deleted"})
        self.assertNotIn("use crate::old::deleted", result)
        self.assertNotIn("driven!(deleted_driven", result)
        self.assertNotIn("fn deleted_events", result)
        self.assertIn("driven!(kept_driven", result)
        self.assertIn("fn kept_events", result)

    def test_macro_tests_of_deleted_production_helpers_are_removed(self):
        source = """
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x10, old, "Old")];
pub fn old() { helper(); }
fn helper() {}
#[cfg(test)]
mod tests {
    use crate::unit::helper;
    macro_rules! driven { ($test:ident, $old:ident) => { fn $test() { $old(); } }; }
    driven!(helper_driven, helper);
    #[test]
    fn helper_events() { check(helper_driven); }
}
"""
        result, _, removed, _ = plan({0x10}, {"unit": source}, "")
        self.assertEqual(removed, {("unit", "old"), ("unit", "helper")})
        self.assertNotIn("fn helper()", result["unit"])
        self.assertNotIn("use crate::unit::helper", result["unit"])
        self.assertNotIn("driven!(helper_driven", result["unit"])
        self.assertNotIn("fn helper_events", result["unit"])

    def test_multiline_attributes_are_removed_with_their_function(self):
        source = """
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x10, old, "Old")];
/// Old register-level body.
#[allow(
    unused_mut,
    unused_labels,
)]
#[doc = "[not an attribute delimiter]"]

pub fn old() {}
#[cfg(test)]
mod tests {}
"""
        result, _, _, _ = plan({0x10}, {"unit": source}, "")
        self.assertNotIn("Old register-level", result["unit"])
        self.assertNotIn("#[allow", result["unit"])
        self.assertNotIn("#[doc", result["unit"])
        self.assertIn("#[cfg(test)]", result["unit"])


if __name__ == "__main__":
    unittest.main()
