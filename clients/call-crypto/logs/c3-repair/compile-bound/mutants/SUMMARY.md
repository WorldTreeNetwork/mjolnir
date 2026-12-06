# compile-bound mutants (exact diff + raw rc)

| id | mutation | result |
|---|---|---|
| B1 | Bound.page/0 reloads the dir at runtime (falls back to bound) | killed after the substitution test became consistent (first run SURVIVED against an invalid-manifest test; test strengthened) |
| B2 | require_page!/0 never enabled | killed |
| B3 | present-but-invalid dir compiles to nil | killed |
