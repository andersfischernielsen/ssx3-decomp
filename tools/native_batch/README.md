# Native batch tools (the FE successor stack, n15 onwards)

Orchestrator helpers for a batch of writer modules (`docs/porting/native-brief.md`, AGENTS.md "The native loop").
All take a cluster name (`n15`, ...) and work on `target/gate/native/<cluster>/` (not in git).

1. `prepare_fe.py CLUSTER PREFIX DATA_BASE MAGIC_BASE OLD_UNIT...`: cut eight family-balanced writer lists.
2. `normalize_candidates.py CLUSTER TESTLIST`: make the writers' candidates.json collect-clean.
3. `close_clean.py CLUSTER [--write]`: close entries with no dropped-argument pair (fixture stand-in `0x200ac0` pairs count).
4. `verify_decisions.py CLUSTER [--write]`: reconcile reviewer decisions with the latest audit (accepted decisions in
   `docs/porting/native-accepted-decisions.tsv`, locale-format decisions in `<cluster>/locale-format-decisions.tsv`).
5. `promote_open.py CLUSTER [--write]`: promote OPEN entries whose pairs are all decided and that carry no other hold.
6. `register_qualified.py CLUSTER [--write]`: fill each module's `TYPED` from the closed, passing entries (the dry run records
   `installed-before.json` from the live tables; `--write` must follow its own dry run, before any other install).
7. `delete_manual_macros.py CLEANUP_JSON [--write]`: delete the dead test-macro rows the warning cleanup cannot parse.
8. `make_ledgers.py CLUSTER NAME [--write]`: `docs/porting/fe-NAME-args.tsv` and the held rows of `fe-held.tsv`.

After the prune (`CLUSTER/prune.py`, templated from the previous cluster's): the dead-code cleanup, per build target.
`cargo check --profile game -p ssx3-game --tests > LOG` then `cleanup_warnings.py LOG --write` (and
`delete_manual_macros.py LOG-cleanup.json --write` for the macro rows it lists); repeat until clean. Then
`cargo check ... --lib > LIBLOG` and `gate_lib_only.py LIBLOG --write` (items only the tests use get `#[cfg(test)]`).
Finally `cargo check ... --lib --tests` must be warning-free.
