#!/usr/bin/env python3
"""mutate-page.py SPEC...: the fifth repair's runner (../../2026-12-27-repair-5/mutations/mutate.py,
used the same way) with page/app.test.mjs added to the suites, for changes in the page's wiring."""
import os
here = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(here, "../../2026-12-27-repair-5/mutations/mutate.py")).read()
last = "'page/ports.test.ts']"
assert src.count(last) == 1
exec(compile(src.replace(last, "'page/ports.test.ts','page/app.test.mjs']"), "mutate-page.py", "exec"))
